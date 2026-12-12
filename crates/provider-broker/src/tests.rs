//! The dispatcher (`main()` in `index.ts`) with fake adapters.

use super::*;
use crate::protocol::{provider_status, BrokerModel, ProviderState};
use serde_json::json;
use std::io::Write;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Behaves by the request's model (chat) or provider (status).
struct Fake;

static FAKE: Fake = Fake;

impl Adapter for Fake {
    fn status(&self, cwd: &Path) -> Result<ProviderStatus, BrokerFailure> {
        assert!(cwd.is_dir());
        assert_eq!(
            std::fs::read_dir(cwd).unwrap().count(),
            0,
            "a fresh directory"
        );
        let name = cwd.file_name().unwrap().to_str().unwrap();
        if name.starts_with("kassiber-ai-copilot-") {
            return Ok(provider_status(
                ProviderId::Copilot,
                "GitHub Copilot",
                ProviderState::Error,
                "Copilot broke.",
            ));
        }
        let provider = PROVIDER_IDS_BY_PREFIX
            .iter()
            .find(|(prefix, _)| name.starts_with(prefix))
            .map(|(_, id)| *id)
            .unwrap();
        Ok(
            provider_status(provider, "Fake", ProviderState::Ready, "Ready.").with_models(vec![
                BrokerModel {
                    id: format!("{provider}-model"),
                    ..BrokerModel::default()
                },
            ]),
        )
    }

    fn chat(
        &self,
        request: &ChatRequest,
        _cwd: &Path,
        bridge: Option<&ToolBridge>,
        events: &EventSink,
    ) -> Result<(), BrokerFailure> {
        match request.model.as_str() {
            "fail" => Err(BrokerFailure::new("login required at /home/someone")),
            "tool" => {
                let bridge = bridge.expect("tools advertised");
                let arguments =
                    serde_json::value::RawValue::from_string(r#"{"q": 1}"#.into()).unwrap();
                let output = bridge.request("status", &arguments, Some("call-1"))?;
                events.write(&Event::Delta {
                    content: Some(format!("tool said {}", output.as_str().unwrap())),
                    reasoning: None,
                });
                events.write(&Event::Done {
                    finish_reason: "stop".into(),
                    provider_session_id: Some("session-1".into()),
                });
                Ok(())
            }
            "pending" => {
                // Ends the turn with a call still waiting: closing the
                // bridge must answer it.
                let bridge = bridge.expect("tools advertised").socket_path().to_owned();
                let handle = std::thread::spawn(move || {
                    let mut stream = crate::bridge::connect(&bridge).unwrap();
                    stream
                        .write_all(b"{\"call_id\":\"p\",\"name\":\"status\",\"arguments\":{}}\n")
                        .unwrap();
                    crate::bridge::read_line_capped(&mut stream)
                });
                let deadline = Instant::now() + Duration::from_secs(10);
                while !PENDING_SEEN.lock().unwrap().is_some() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(5));
                }
                *PENDING_REPLY.lock().unwrap() = Some(handle);
                Err(BrokerFailure::new("provider stopped"))
            }
            _ => {
                assert!(bridge.is_none());
                events.write(&Event::Delta {
                    content: Some("hello".into()),
                    reasoning: None,
                });
                events.write(&Event::Done {
                    finish_reason: "stop".into(),
                    provider_session_id: None,
                });
                Ok(())
            }
        }
    }
}

type ReplyHandle = std::thread::JoinHandle<Option<Vec<u8>>>;
static PENDING_SEEN: Mutex<Option<()>> = Mutex::new(None);
static PENDING_REPLY: Mutex<Option<ReplyHandle>> = Mutex::new(None);

const PROVIDER_IDS_BY_PREFIX: [(&str, ProviderId); 4] = [
    ("kassiber-ai-codex-", ProviderId::Codex),
    ("kassiber-ai-claude-", ProviderId::Claude),
    ("kassiber-ai-opencode-", ProviderId::OpenCode),
    ("kassiber-ai-copilot-", ProviderId::Copilot),
];

fn fake(_: ProviderId) -> &'static dyn Adapter {
    &FAKE
}

#[test]
fn a_chat_with_tools_answers_calls_from_later_stdin_lines() {
    let (reader, mut writer) = std::io::pipe().unwrap();
    writer
        .write_all(
            b"{\"command\":\"chat\",\"provider\":\"claude\",\"model\":\"tool\",\"messages\":[],\"tools\":[{\"name\":\"status\",\"description\":\"Status\",\"parameters\":{\"type\":\"object\"}}]}\n",
        )
        .unwrap();
    let (events, captured) = EventSink::capture();
    let turn = std::thread::spawn(move || dispatch(input_reader(reader), &events, &fake));
    let deadline = Instant::now() + Duration::from_secs(10);
    while captured.events().is_empty() {
        assert!(Instant::now() < deadline, "no tool_call");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        captured.text(),
        "{\"type\":\"tool_call\",\"call_id\":\"call-1\",\"name\":\"status\",\"arguments\":{\"q\":1}}\n"
    );
    // Lines that are not tool results are skipped.
    writer
        .write_all(b"not json\n{\"command\":\"other\"}\n")
        .unwrap();
    writer
        .write_all(b"{\"command\": \"tool_results\", \"results\": [{\"call_id\": \"call-1\", \"output\": \"ok\"}]}\n")
        .unwrap();
    turn.join().unwrap().unwrap();
    let events = captured.events();
    assert_eq!(
        events[1],
        json!({"type": "delta", "content": "tool said ok"})
    );
    assert_eq!(
        events[2],
        json!({"type": "done", "finish_reason": "stop", "provider_session_id": "session-1"})
    );
}

#[test]
fn a_failed_turn_closes_the_bridge_and_answers_its_pending_calls() {
    let (reader, mut writer) = std::io::pipe().unwrap();
    writer
        .write_all(
            b"{\"command\":\"chat\",\"provider\":\"codex\",\"model\":\"pending\",\"messages\":[],\"tools\":[{\"name\":\"status\",\"parameters\":{}}]}\n",
        )
        .unwrap();
    let (events, captured) = EventSink::capture();
    let turn = std::thread::spawn(move || dispatch(input_reader(reader), &events, &fake));
    let deadline = Instant::now() + Duration::from_secs(10);
    while captured.events().is_empty() {
        assert!(Instant::now() < deadline, "no tool_call");
        std::thread::sleep(Duration::from_millis(5));
    }
    *PENDING_SEEN.lock().unwrap() = Some(());
    assert_eq!(
        turn.join().unwrap().unwrap_err().message(),
        "provider stopped"
    );
    let reply = PENDING_REPLY
        .lock()
        .unwrap()
        .take()
        .unwrap()
        .join()
        .unwrap()
        .unwrap();
    assert_eq!(
        String::from_utf8(reply).unwrap(),
        r#"{"error":"Error: Kassiber closed the tool bridge."}"#
    );
    drop(writer);
}
