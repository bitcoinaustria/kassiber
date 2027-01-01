//! Parent half of the single-turn OI Kit protocol. The worker cannot provide
//! messages, credentials, tool definitions or arguments to the network or
//! executor. It can only request a pending original call, once and in order.
use super::ActiveChat;
use crate::transport::RequestContext;
use crate::{
    executor::parse_tool_call,
    pyval::{field, lossy, s},
};
use kassiber_envelope::{dict, get, AppError};
use kassiber_ipc::process::{Child, ChildCommand, Stdio};
use kassiber_pyjson::{dumps, Options, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::{Duration, Instant};

fn unavailable() -> AppError {
    AppError::new(
        "ai_worker",
        "The isolated assistant stopped or is unavailable.",
    )
}
#[cfg(not(kassiber_bundled_oi))]
const IMAGE_BYTES: &[u8] = include_bytes!(env!("KASSIBER_OI_IMAGE"));

fn spawn(compute: bool) -> std::io::Result<Guard> {
    #[cfg(target_os = "linux")]
    let program = {
        use std::{os::fd::AsRawFd, sync::Mutex};
        // Serialize first use so concurrent chats do not each allocate an image.
        static IMAGE: Mutex<Option<std::fs::File>> = Mutex::new(None);
        let mut image = IMAGE.lock().unwrap_or_else(|e| e.into_inner());
        if image.is_none() {
            *image = Some(kassiber_ipc::sandbox::worker_image(IMAGE_BYTES)?);
        }
        format!("/proc/self/fd/{}", image.as_ref().unwrap().as_raw_fd())
    };
    // Both macOS distributions carry the same sealed app. Never search
    // PATH or fall back to extracting unsigned code from a signed release.
    #[cfg(kassiber_bundled_oi)]
    let program = {
        let path = std::env::current_exe()?.with_file_name("kassiber-oi");
        if !path.symlink_metadata()?.is_file() {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        path
    };
    // Without memfd the OS loader needs a path. Stage just this embedded
    // executable in a fresh directory, held until after the child is reaped.
    #[cfg(not(any(target_os = "linux", kassiber_bundled_oi)))]
    let (program, directory) = {
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let directory = builder.prefix("kassiber-oi-").tempdir()?;
        let path = directory
            .path()
            .join(format!("worker{}", std::env::consts::EXE_SUFFIX));
        let mut file = std::fs::File::create_new(&path)?;
        file.write_all(IMAGE_BYTES)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o500))?;
        }
        (path, directory)
    };
    let mut command = ChildCommand::new(&program);
    if compute {
        command.arg("compute");
    }
    command
        .env_clear()
        .stdio_only()
        .stdin(Stdio::Pipe)
        .stdout(Stdio::Pipe)
        .stderr(Stdio::Null);
    #[cfg(unix)]
    command.current_dir("/");
    #[cfg(windows)]
    command
        .app_container()
        .current_dir(program.parent().ok_or(std::io::ErrorKind::InvalidInput)?);
    Ok(Guard {
        child: command.spawn()?,
        #[cfg(not(any(target_os = "linux", kassiber_bundled_oi)))]
        _directory: directory,
    })
}

struct Guard {
    child: Child,
    #[cfg(not(any(target_os = "linux", kassiber_bundled_oi)))]
    _directory: tempfile::TempDir,
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(super) struct Pipe {
    send: SyncSender<String>,
    receive: Receiver<String>,
    timeout: Duration,
    _guard: Guard,
}
impl Pipe {
    pub(super) fn new(compute: bool) -> Result<Self, AppError> {
        let mut guard = spawn(compute).map_err(|_| unavailable())?;
        let mut input = guard.child.stdin.take();
        let mut output = BufReader::new(guard.child.stdout.take().ok_or_else(unavailable)?);
        let (send, requests) = mpsc::sync_channel::<String>(1);
        let (replies, receive) = mpsc::sync_channel(1);
        // Include both writes and reads in the deadline. No polling task runs
        // while the host is waiting for consent or a streaming provider.
        std::thread::Builder::new()
            .spawn(move || {
                while let Ok(request) = requests.recv() {
                    if writeln!(input.as_mut().unwrap(), "{request}").is_err() {
                        break;
                    }
                    let mut reply = String::new();
                    if compute {
                        input.take();
                    }
                    let limit = if compute {
                        512 * 1024
                    } else {
                        16 * 1024 * 1024
                    };
                    if output.by_ref().take(limit).read_line(&mut reply).is_err()
                        || !reply.ends_with('\n')
                        || replies.send(reply).is_err()
                        || compute
                    {
                        return;
                    }
                }
            })
            .map_err(|_| unavailable())?;
        Ok(Self {
            send,
            receive,
            timeout: Duration::from_secs(if compute { 5 } else { 15 }),
            _guard: guard,
        })
    }
    pub(super) fn exchange(&self, value: Value, chat: &ActiveChat) -> Result<Value, AppError> {
        let request = dumps(&value, &Options::new()).map_err(|_| unavailable())?;
        if request.len() > 16 * 1024 * 1024 || chat.is_cancelled() {
            return Err(unavailable());
        }
        self.send.try_send(request).map_err(|_| unavailable())?;
        let deadline = Instant::now() + self.timeout;
        while Instant::now() < deadline && !chat.is_cancelled() {
            match self.receive.recv_timeout(Duration::from_millis(25)) {
                Ok(line) => return kassiber_pytext::loads(&line).map_err(|_| unavailable()),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        Err(unavailable())
    }
}

const REJECT: &str = "kassiber_rejected_call";

// OI dispatches by name. Schemas, provider settings, user and assistant
// text and the arguments bound to each reference stay in the host.
pub(super) fn tool_names(tools: &[Value]) -> Value {
    Value::List(tools.iter().map(|t| field(t, "name").clone()).collect())
}

pub(super) enum Event {
    Infer,
    Call(Dispatch),
    Done { exhausted: bool },
}

pub(super) struct Dispatch {
    pub round: i64,
    pub index: usize,
    pub call: crate::executor::ParsedCall,
    pub offered: bool,
    pub last: bool,
}

pub(super) struct Agent {
    pipe: Pipe,
    event: Value,
    round: i64,
    limit: i64,
    pub(super) context: RequestContext,
    pub(super) tools: Vec<Value>,
    system: Option<String>,
    terminal: bool,
    pending: std::collections::VecDeque<(usize, crate::executor::ParsedCall, Value)>,
    // Only the host can grant an omission. Positions refer to authorized
    // projections in the exact provider transcript, never to wire call IDs.
    eligible: Vec<(i64, usize)>,
    omitted: usize,
}

impl Agent {
    pub(super) fn start(
        chat: &ActiveChat,
        context: RequestContext,
        tools: Vec<Value>,
        limit: i64,
        budget: bool,
    ) -> Result<Self, AppError> {
        let pipe = Pipe::new(false)?;
        let event = pipe.exchange(
            dict([("tools", tool_names(&tools)), ("limit", Value::from(limit))]),
            chat,
        )?;
        Ok(Self {
            system: budget.then(|| context.instructions.clone().unwrap_or_default()),
            context,
            tools,
            pipe,
            event,
            round: 0,
            limit,
            terminal: false,
            pending: Default::default(),
            eligible: Vec::new(),
            omitted: 0,
        })
    }

    /// Consume exactly one callback. A compromised worker cannot skip a
    /// call, reorder calls, extend a turn or replace a provider argument.
    pub(super) fn next(&mut self) -> Result<Event, AppError> {
        let event = std::mem::replace(&mut self.event, Value::Null);
        if let Some((index, call, name)) = self.pending.pop_front() {
            if !matches!(&event, Value::Dict(fields) if fields.len() == 2)
                || get(&event, "id") != Some(&s(format!("{}-{index}", self.round)))
                || get(&event, "name") != Some(&name)
            {
                return Err(unavailable());
            }
            return Ok(Event::Call(Dispatch {
                round: self.round - 1,
                index,
                call,
                offered: name != s(REJECT),
                last: self.pending.is_empty(),
            }));
        }
        if self.terminal || self.round == self.limit {
            let exhausted = !self.terminal;
            if event != dict([("done", Value::Bool(exhausted))]) {
                return Err(unavailable());
            }
            return Ok(Event::Done { exhausted });
        }
        // Only accept the native notice for this round. No arbitrary
        // instructions from the worker enter the user's prompt.
        let notice = if self.round * 2 >= self.limit {
            format!(
                "<turn-budget>{}/{} used</turn-budget>",
                self.round, self.limit
            )
        } else {
            String::new()
        };
        let omit = crate::pyval::int(field(&event, "omit"))
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(unavailable)?;
        if !matches!(event, Value::Dict(ref fields) if fields.len() == 2)
            || get(&event, "infer") != Some(&s(&notice))
            || !(self.omitted..=self.eligible.len()).contains(&omit)
            || (omit > 0 && self.eligible[omit - 1].0 + 2 >= self.round)
        {
            return Err(unavailable());
        }
        for &(_, slot) in &self.eligible[self.omitted..omit] {
            kassiber_envelope::set(
                &mut self.context.input_items[slot],
                "output",
                s(
                    r#"{"earlier_read_omitted":true,"next_step":"Read again with narrower filters if still needed. Do not infer values."}"#,
                ),
            );
        }
        self.omitted = omit;
        if let Some(system) = &self.system {
            if !notice.is_empty() {
                self.context.instructions = Some(format!("{system}\n\n{notice}"));
            }
        }
        self.round += 1;
        Ok(Event::Infer)
    }

    pub(super) fn submit(&mut self, chat: &ActiveChat, raw: &[Value]) -> Result<(), AppError> {
        let mut calls = Vec::new();
        for (index, item) in raw.iter().enumerate() {
            if !matches!(item, Value::Dict(_)) {
                continue;
            }
            let call = parse_tool_call(item, index);
            let name = crate::catalog::get_tool_py(&call.name)
                .map(|e| s(e.provider_name()))
                .unwrap_or_else(|| s(lossy(&call.name)));
            // Keep arguments and original IDs here. Even invalid arguments
            // and integers beyond serde_json's range must replay unchanged.
            let id = s(format!("{}-{index}", self.round));
            let grant = if self.tools.iter().any(|t| field(t, "name") == &name) {
                name
            } else {
                s(REJECT)
            };
            calls.push(dict([("id", id), ("name", grant.clone())]));
            self.pending.push_back((index, call, grant));
        }
        self.terminal = calls.is_empty();
        self.event = self.pipe.exchange(Value::List(calls), chat)?;
        Ok(())
    }

    pub(super) fn pending(&self) -> impl ExactSizeIterator<Item = &crate::executor::ParsedCall> {
        self.pending.iter().map(|(_, call, _)| call)
    }

    pub(super) fn has_recipient(&self) -> bool {
        self.round < self.limit
    }

    /// Report real outcomes to OI Kit. Release definitions together at the
    /// batch boundary, after the last disclosure decision fixes the sizes.
    pub(super) fn resolve(
        &mut self,
        chat: &ActiveChat,
        ok: bool,
        catalog_changed: bool,
        slots: &[usize],
    ) -> Result<(), AppError> {
        let mut reads = Vec::new();
        if self.pending.is_empty() {
            for &slot in slots {
                if let Some(Value::Str(out)) = get(&self.context.input_items[slot], "output") {
                    if let Some(text) = out.as_str().filter(|v| v.len() > 1024) {
                        self.eligible.push((self.round - 1, slot));
                        reads.push(Value::from(text.len() as i64));
                    }
                }
            }
        }
        let tools = if catalog_changed {
            tool_names(&self.tools)
        } else {
            Value::Null
        };
        self.event = self.pipe.exchange(
            dict([
                ("ok", Value::Bool(ok)),
                ("tools", tools),
                ("reads", Value::List(reads)),
            ]),
            chat,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kassiber_envelope::set;

    fn start(chat: &ActiveChat) -> Agent {
        let tool = dict([("name", s("status")), ("parameters", dict::<&str>([]))]);
        Agent::start(chat, RequestContext::default(), vec![tool], 6, true).unwrap()
    }

    fn call() -> Value {
        dict([
            ("id", s("reused")),
            ("function", dict([("name", s("status"))])),
        ])
    }

    #[test]
    fn release_smoke_calculation_runs_in_the_sandbox() {
        let chat = crate::chat::ActiveChats::default().register(None, None);
        let job = kassiber_pytext::loads(include_str!("../../../oi-worker/smoke.json")).unwrap();
        assert_eq!(
            Pipe::new(true).unwrap().exchange(job, &chat).unwrap(),
            s("42")
        );
    }

    #[test]
    fn only_table_overflow_returns_a_batch_retry_signal() {
        let chat = crate::chat::ActiveChats::default().register(None, None);
        let run = |body: &str| {
            let job = dict([
                ("body", s(body)),
                ("mode", s("table")),
                ("reads", Value::List(vec![])),
            ]);
            Pipe::new(true).unwrap().exchange(job, &chat)
        };
        // This fits in UTF-16 code units but exceeds 256 KiB when flattened.
        assert_eq!(
            run("return Array(600).fill(['界'.repeat(160)])").unwrap(),
            dict([("output_too_large", Value::Bool(true))])
        );
        assert_eq!(
            run("throw new Error('private-marker')").unwrap(),
            dict([("script_failed", Value::Bool(true))])
        );
        assert_eq!(
            run("return {output_too_large:true}").unwrap(),
            dict([("invalid_result", Value::Bool(true))])
        );
        assert_eq!(
            run(r#"return [['{"output_too_large":true}']]"#).unwrap(),
            s(r#"{"output_too_large":true}"#)
        );
    }

    #[test]
    fn scheduler_receives_only_catalog_names_and_granted_references() {
        let chat = crate::chat::ActiveChats::default().register(None, None);
        // A lone surrogate is valid in the host's provider representation,
        // but the worker's JSON reader cannot deserialize it as a string.
        let private = kassiber_pytext::loads(r#""\ud800""#).unwrap();
        let tool = dict([("name", s("status")), ("description", private.clone())]);
        let mut agent =
            Agent::start(&chat, RequestContext::default(), vec![tool], 6, true).unwrap();
        agent.next().unwrap();
        let unknown = dict([
            ("id", private.clone()),
            (
                "function",
                dict([("name", s("unoffered")), ("arguments", private)]),
            ),
        ]);
        agent.submit(&chat, &[unknown]).unwrap();
        assert_eq!(get(&agent.event, "name"), Some(&s(REJECT)));
        assert_eq!(get(&agent.event, "id"), Some(&s("1-0")));
        assert!(matches!(agent.next(), Ok(Event::Call(c)) if !c.offered));
    }

    #[test]
    fn conflicting_events_and_modified_references_fail_closed() {
        let chat = crate::chat::ActiveChats::default().register(None, None);
        for (key, value) in [
            ("done", Value::Bool(true)),
            ("infer", s("hidden instruction")),
            ("omit", Value::from(1)),
        ] {
            let mut agent = start(&chat);
            set(&mut agent.event, key, value);
            assert!(agent.next().is_err());
        }
        for (key, value) in [
            ("done", Value::Bool(true)),
            ("id", s("1-1")),
            ("name", s("write")),
        ] {
            let mut agent = start(&chat);
            agent.next().unwrap();
            agent.submit(&chat, &[call(), call()]).unwrap();
            set(&mut agent.event, key, value);
            assert!(agent.next().is_err());
        }
        let mut agent = start(&chat);
        agent.next().unwrap();
        agent.submit(&chat, &[call()]).unwrap();
        agent.next().unwrap();
        agent
            .context
            .input_items
            .push(dict([("output", s("x".repeat(5000)))]));
        agent.resolve(&chat, true, false, &[0]).unwrap();
        set(&mut agent.event, "omit", Value::from(1));
        assert!(agent.next().is_err());
        assert_eq!(
            get(&agent.context.input_items[0], "output"),
            Some(&s("x".repeat(5000)))
        );
    }

    #[test]
    fn worker_cannot_repeat_inference_after_terminal_answer() {
        let chat = crate::chat::ActiveChats::default().register(None, None);
        let mut agent = start(&chat);
        let first = agent.event.clone();
        agent.next().unwrap();
        agent.submit(&chat, &[]).unwrap();
        agent.event = first;
        assert!(agent.next().is_err());
    }
}
