//! Owned loopback HTTP fake for downstream service tests. Test builds only.
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Answer a single SOCKS5 greeting on loopback. Never forwards traffic.
pub fn socks_greeting(accept: bool) -> std::io::Result<(u16, JoinHandle<()>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    listener.set_nonblocking(true)?;
    let handle = thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let mut greeting = [0; 3];
                    stream.read_exact(&mut greeting).unwrap();
                    assert_eq!(greeting, [5, 1, 0]);
                    stream
                        .write_all(&[5, if accept { 0 } else { 255 }])
                        .unwrap();
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "missing SOCKS greeting"
                    );
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("{e}"),
            }
        }
    });
    Ok((port, handle))
}

pub struct FakeProvider {
    base: String,
    hits: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}
pub type HttpReply = (u16, Vec<(String, String)>, String);
impl FakeProvider {
    pub fn new(body: &str) -> std::io::Result<Self> {
        Self::replies(vec![(200, body.to_owned())])
    }
    /// Repeats the last reply for further requests, without external I/O.
    pub fn replies(replies: Vec<(u16, String)>) -> std::io::Result<Self> {
        Self::script(
            replies
                .into_iter()
                .map(|(status, body)| (status, Vec::new(), body))
                .collect(),
        )
    }
    /// Explicit headers permit deterministic Retry-After and redirect fixtures.
    pub fn script(replies: Vec<HttpReply>) -> std::io::Result<Self> {
        assert!(!replies.is_empty());
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let base = format!("http://{}", listener.local_addr()?);
        let hits = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let requests = hits.clone();
        let thread = thread::spawn(move || {
            let mut index = 0;
            while !stopped.load(Ordering::SeqCst) {
                let (mut stream, _) = match listener.accept() {
                    Ok(v) => v,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(_) => break,
                };
                // macOS hands out accepted sockets in the listener's
                // non-blocking mode; Linux does not.
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let mut bytes = Vec::new();
                let mut byte = [0; 1];
                while bytes.len() < 65536 {
                    if stream.read_exact(&mut byte).is_err() {
                        break;
                    }
                    bytes.push(byte[0]);
                    if bytes.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                let header = String::from_utf8_lossy(&bytes);
                let length = header
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0)
                    .min(16 * 1024 * 1024);
                let mut body = vec![0; length];
                if stream.read_exact(&mut body).is_err() {
                    continue;
                }
                bytes.extend(body);
                requests
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&bytes).into_owned());
                let (status, headers, body) = &replies[index.min(replies.len() - 1)];
                index += 1;
                let extra: String = headers
                    .iter()
                    .map(|(k, v)| format!("{k}: {v}\r\n"))
                    .collect();
                let _=write!(stream,"HTTP/1.1 {status} Test\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
            }
        });
        Ok(Self {
            base,
            hits,
            stop,
            thread: Some(thread),
        })
    }
    pub fn base(&self) -> &str {
        &self.base
    }
    pub fn requests(&self) -> Vec<String> {
        self.hits.lock().unwrap().clone()
    }
}
impl Drop for FakeProvider {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Owned raw sessions, accepted one after another. Each step reads a fixed
/// number of request lines before writing its fixture bytes, allowing
/// reordered and duplicate RPC IDs.
pub struct FakeElectrum {
    url: String,
    hits: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}
impl FakeElectrum {
    pub fn script(steps: Vec<(usize, String)>) -> std::io::Result<Self> {
        Self::sessions(vec![steps])
    }
    /// One script per connection, in accept order; requests of every
    /// connection are recorded in one list.
    pub fn sessions(sessions: Vec<Vec<(usize, String)>>) -> std::io::Result<Self> {
        use std::io::{BufRead, BufReader};
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let url = format!("tcp://{}", listener.local_addr()?);
        let hits = Arc::new(Mutex::new(Vec::new()));
        let requests = hits.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = thread::spawn(move || {
            for steps in sessions {
                let stream = loop {
                    if stopped.load(Ordering::SeqCst) {
                        return;
                    }
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2))
                        }
                        Err(_) => return,
                    }
                };
                // macOS hands out accepted sockets in the listener's
                // non-blocking mode; Linux does not.
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let mut reader = BufReader::new(stream);
                for (count, response) in steps {
                    for _ in 0..count {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        requests.lock().unwrap().push(line);
                    }
                    if reader.get_mut().write_all(response.as_bytes()).is_err() {
                        return;
                    }
                }
            }
        });
        Ok(Self {
            url,
            hits,
            stop,
            thread: Some(thread),
        })
    }
    pub fn url(&self) -> &str {
        &self.url
    }
    pub fn requests(&self) -> Vec<String> {
        self.hits.lock().unwrap().clone()
    }
}
impl Drop for FakeElectrum {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Owned newline-delimited JSON-RPC fake whose reply to each request line is
/// whatever `answer` returns for it, on every connection; for replays whose
/// client orders its requests differently from run to run. Binds `port`
/// (0 for any).
pub struct FakeJsonRpc {
    url: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}
impl FakeJsonRpc {
    pub fn start(
        port: u16,
        answer: impl Fn(&str) -> String + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        use std::io::{BufRead, BufReader};
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        listener.set_nonblocking(true)?;
        let url = format!("tcp://{}", listener.local_addr()?);
        let answer = Arc::new(answer);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = thread::spawn(move || {
            let mut sessions = Vec::new();
            while !stopped.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
                        let answer = answer.clone();
                        sessions.push(thread::spawn(move || {
                            let Ok(mut writer) = stream.try_clone() else {
                                return;
                            };
                            for line in BufReader::new(stream).lines() {
                                let Ok(line) = line else { return };
                                let reply = answer(&line) + "\n";
                                if writer.write_all(reply.as_bytes()).is_err() {
                                    return;
                                }
                            }
                        }));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(2)),
                }
            }
            drop(listener);
            for session in sessions {
                let _ = session.join();
            }
        });
        Ok(Self {
            url,
            stop,
            thread: Some(thread),
        })
    }
    pub fn url(&self) -> &str {
        &self.url
    }
}
impl Drop for FakeJsonRpc {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Shuts the read half of a local stream socket (an AF_UNIX pair, no
/// address): the peer's next write fails as a write to a closed pipe would,
/// even while a reader thread still holds a clone of this end. For tests
/// that hand a child one end of `kassiber_ipc::unix::UnixStream::pair()` as
/// its stdout and later stop reading under it. `Shutdown` lives in
/// `std::net`, which only this crate may name.
#[cfg(unix)]
pub fn shutdown_read(stream: &std::os::unix::net::UnixStream) -> std::io::Result<()> {
    stream.shutdown(std::net::Shutdown::Read)
}

/// One scripted answer of a [`ScriptedProvider`].
#[derive(Clone)]
pub struct Reply {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    /// Send the body as chunks of this many bytes, with chunked framing.
    pub chunk_size: Option<usize>,
    /// Keep the connection open after the body until the provider drops.
    pub hold: bool,
    /// Build the reply from the body of the request it answers, as the
    /// Python suites' `_Computed` replies did (a provider's next leg after a
    /// tool round, from what that round returned).
    pub computed: Option<Computed>,
    /// Further body pieces, each sent as a chunk as it arrives, until the
    /// sender is dropped (a server-sent event stream a test drives).
    pub feed: Option<Feed>,
}

/// A reply built from the request body it answers.
pub type Computed = Arc<dyn Fn(&[u8]) -> Reply + Send + Sync>;

/// The body pieces of a [`Reply::fed`] reply.
pub type Feed = Arc<Mutex<std::sync::mpsc::Receiver<Vec<u8>>>>;

impl Reply {
    pub fn json(status: u16, body: &str) -> Self {
        Self::raw(status, "application/json", body.as_bytes())
    }

    /// `data: <event>\n\n` per event, then `data: [DONE]` when `done`.
    pub fn sse(events: &[&str], done: bool) -> Self {
        let mut body = String::new();
        for event in events {
            body.push_str(&format!("data: {event}\n\n"));
        }
        if done {
            body.push_str("data: [DONE]\n\n");
        }
        Self::raw(200, "text/event-stream", body.as_bytes())
    }

    pub fn raw(status: u16, content_type: &str, body: &[u8]) -> Self {
        Self {
            status,
            content_type: content_type.into(),
            body: body.to_vec(),
            chunk_size: None,
            hold: false,
            computed: None,
            feed: None,
        }
    }

    /// A chunked reply whose body is whatever `pieces` receives, each piece
    /// written as it arrives, ending when its sender is dropped.
    pub fn fed(content_type: &str, pieces: std::sync::mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            chunk_size: Some(1),
            feed: Some(Arc::new(Mutex::new(pieces))),
            ..Self::raw(200, content_type, b"")
        }
    }

    /// A reply `build` makes from the request body it answers.
    pub fn computed(build: impl Fn(&[u8]) -> Reply + Send + Sync + 'static) -> Self {
        Self {
            computed: Some(Arc::new(build)),
            ..Self::raw(200, "text/event-stream", b"")
        }
    }

    pub fn chunked(mut self, size: usize) -> Self {
        self.chunk_size = Some(size.max(1));
        self
    }

    pub fn held(mut self) -> Self {
        self.hold = true;
        self
    }
}

/// A request a [`ScriptedProvider`] received.
#[derive(Clone, Debug)]
pub struct Received {
    pub method: String,
    pub path: String,
    pub body: Vec<u8>,
    pub authorization: Option<String>,
    pub accept: Option<String>,
}

#[derive(Default)]
struct Script {
    routes: Vec<((String, String), Vec<Reply>)>,
    requests: Vec<Received>,
}

/// The Rust twin of the Python suites' `ScriptedProvider`: answers each
/// (method, path) from its own queue, 404 `{"detail": "Not Found"}` when
/// nothing is queued, on loopback only. Test builds only.
pub struct ScriptedProvider {
    port: u16,
    script: Arc<Mutex<Script>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ScriptedProvider {
    pub fn new() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let script = Arc::new(Mutex::new(Script::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, stopped) = (script.clone(), stop.clone());
        let thread = thread::spawn(move || {
            let mut workers = Vec::new();
            while !stopped.load(Ordering::SeqCst) {
                let stream = match listener.accept() {
                    Ok((stream, _)) => stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(_) => break,
                };
                let (shared, stopped) = (shared.clone(), stopped.clone());
                workers.push(thread::spawn(move || serve(stream, &shared, &stopped)));
            }
            for worker in workers {
                let _ = worker.join();
            }
        });
        Ok(Self {
            port,
            script,
            stop,
            thread: Some(thread),
        })
    }

    /// `http://127.0.0.1:<port>/v1`.
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Queues replies for `method` and `/v1/<path>`.
    pub fn queue(&self, method: &str, path: &str, replies: Vec<Reply>) {
        let key = (method.to_owned(), format!("/v1/{path}"));
        let mut script = self.script.lock().unwrap();
        match script.routes.iter_mut().find(|(k, _)| *k == key) {
            Some((_, queue)) => queue.extend(replies),
            None => script.routes.push((key, replies)),
        }
    }

    pub fn requests(&self) -> Vec<Received> {
        self.script.lock().unwrap().requests.clone()
    }

    pub fn clear_requests(&self) {
        self.script.lock().unwrap().requests.clear();
    }

    /// The raw bodies sent to `/v1/<path>`.
    pub fn bodies(&self, path: &str) -> Vec<Vec<u8>> {
        let path = format!("/v1/{path}");
        self.requests()
            .into_iter()
            .filter(|r| r.path == path)
            .map(|r| r.body)
            .collect()
    }
}

fn serve(mut stream: std::net::TcpStream, script: &Mutex<Script>, stop: &AtomicBool) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut head = Vec::new();
    let mut byte = [0; 1];
    while head.len() < 65536 && !head.ends_with(b"\r\n\r\n") {
        if stream.read_exact(&mut byte).is_err() {
            return;
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let method = first.next().unwrap_or_default().to_owned();
    let path = first.next().unwrap_or_default().to_owned();
    let header = |name: &str| {
        text.split("\r\n").skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    let length = header("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0)
        .min(16 * 1024 * 1024);
    let mut body = vec![0; length];
    if stream.read_exact(&mut body).is_err() {
        return;
    }
    let reply = {
        let mut script = script.lock().unwrap();
        script.requests.push(Received {
            method: method.clone(),
            path: path.clone(),
            body: body.clone(),
            authorization: header("authorization"),
            accept: header("accept"),
        });
        script
            .routes
            .iter_mut()
            .find(|(key, _)| *key == (method.clone(), path.clone()))
            .and_then(|(_, queue)| (!queue.is_empty()).then(|| queue.remove(0)))
    }
    .unwrap_or_else(|| Reply::json(404, r#"{"detail": "Not Found"}"#));
    let reply = match &reply.computed {
        Some(build) => build(&body),
        None => reply,
    };
    write_reply(&mut stream, &reply, stop, false);
}

/// Writes `reply` with its framing, then keeps a held connection open until
/// `stop`; shared by the scripted and the handled fakes.
fn write_reply(stream: &mut std::net::TcpStream, reply: &Reply, stop: &AtomicBool, reuse: bool) {
    let framing = match reply.chunk_size {
        Some(_) => "transfer-encoding: chunked".to_owned(),
        None => format!("content-length: {}", reply.body.len()),
    };
    let connection = if reuse { "keep-alive" } else { "close" };
    let head = format!(
        "HTTP/1.1 {} Scripted\r\ncontent-type: {}\r\n{framing}\r\nconnection: {connection}\r\n\r\n",
        reply.status, reply.content_type
    );
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    match reply.chunk_size {
        Some(size) => {
            for piece in reply.body.chunks(size) {
                let mut chunk = format!("{:x}\r\n", piece.len()).into_bytes();
                chunk.extend_from_slice(piece);
                chunk.extend_from_slice(b"\r\n");
                if stream.write_all(&chunk).is_err() || stream.flush().is_err() {
                    return;
                }
            }
            if let Some(feed) = &reply.feed {
                let feed = feed.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    let piece = match feed.recv_timeout(Duration::from_millis(5)) {
                        Ok(piece) => piece,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            if stop.load(Ordering::SeqCst) {
                                return;
                            }
                            continue;
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                    if piece.is_empty() {
                        continue;
                    }
                    let mut chunk = format!("{:x}\r\n", piece.len()).into_bytes();
                    chunk.extend_from_slice(&piece);
                    chunk.extend_from_slice(b"\r\n");
                    if stream.write_all(&chunk).is_err() || stream.flush().is_err() {
                        return;
                    }
                }
            }
            if !reply.hold {
                let _ = stream.write_all(b"0\r\n\r\n");
            }
        }
        None => {
            let _ = stream.write_all(&reply.body);
        }
    }
    let _ = stream.flush();
    while reply.hold && !stop.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(5));
    }
}

impl Drop for ScriptedProvider {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// One request a [`HandledProvider`] or [`FakeService`] read: the request
/// line, headers in order and the `Content-Length` body.
#[derive(Clone, Debug)]
pub struct HandledRequest {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HandledRequest {
    /// The first header with this name, compared case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// A loopback HTTP fake whose handler answers each request with a status
/// and a JSON body, for providers that must check every request (a
/// signature, a nonce) before they reply. Stops when dropped.
pub struct HandledProvider {
    base: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl HandledProvider {
    pub fn start(
        handler: impl Fn(&HandledRequest) -> (u16, String) + Send + 'static,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let base = format!("http://{}", listener.local_addr()?);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = thread::spawn(move || {
            while !stopped.load(Ordering::SeqCst) {
                let mut stream = match listener.accept() {
                    Ok((stream, _)) => stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(_) => break,
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
                let Some(request) = read_request(&mut stream) else {
                    continue;
                };
                let (status, body) = handler(&request);
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Ok(Self {
            base,
            stop,
            thread: Some(thread),
        })
    }

    pub fn base(&self) -> &str {
        &self.base
    }
}

impl Drop for HandledProvider {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn read_request(stream: &mut std::net::TcpStream) -> Option<HandledRequest> {
    let mut head = Vec::new();
    let mut byte = [0; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= 65536 || stream.read_exact(&mut byte).is_err() {
            return None;
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut lines = head.split("\r\n");
    let mut line = lines.next()?.split_whitespace();
    let method = line.next().unwrap_or("").to_owned();
    let target = line.next().unwrap_or("").to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_owned(), value.trim().to_owned()))
        })
        .collect();
    let length = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0)
        .min(16 * 1024 * 1024);
    let mut body = vec![0; length];
    stream.read_exact(&mut body).ok()?;
    Some(HandledRequest {
        method,
        target,
        headers,
        body,
    })
}

/// What a [`FakeService`] answers each request with. State a fake needs
/// across requests lives in what the closure captures.
pub type ServiceHandler = Arc<dyn Fn(&HandledRequest) -> Reply + Send + Sync>;

/// A loopback HTTP service fake for provider tests that answer by behaviour
/// rather than from a queue: the handler sees each request's method, target,
/// headers and body and returns a full [`Reply`] (JSON, SSE, raw, chunked or
/// held), so one fake can route by path and answer in the format the path
/// speaks. Every request is kept, one thread per connection. `restart`
/// stops it and serves again on the same port, as a proxy that went down
/// and came back. Test builds only; loopback only.
pub struct FakeService {
    port: u16,
    keep_alive: bool,
    requests: Arc<Mutex<Vec<HandledRequest>>>,
    connections: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl FakeService {
    /// Serves `handler` on a free loopback port.
    pub fn start(
        handler: impl Fn(&HandledRequest) -> Reply + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        Self::serve(listener, Arc::new(handler), false)
    }

    /// Permit HTTP/1.1 connection reuse when the client leaves it open.
    pub fn start_keep_alive(
        handler: impl Fn(&HandledRequest) -> Reply + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        Self::serve(listener, Arc::new(handler), true)
    }

    fn serve(
        listener: TcpListener,
        handler: ServiceHandler,
        keep_alive: bool,
    ) -> std::io::Result<Self> {
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let connections = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (log, stopped) = (requests.clone(), stop.clone());
        let accepts = connections.clone();
        let thread = thread::spawn(move || {
            let mut workers = Vec::new();
            while !stopped.load(Ordering::SeqCst) {
                let mut stream = match listener.accept() {
                    Ok((stream, _)) => stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    Err(_) => break,
                };
                accepts.fetch_add(1, Ordering::SeqCst);
                let (log, stopped, handler) = (log.clone(), stopped.clone(), handler.clone());
                workers.push(thread::spawn(move || {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                    while let Some(request) = read_request(&mut stream) {
                        let reply = handler(&request);
                        let reuse = keep_alive
                            && !reply.hold
                            && request
                                .header("connection")
                                .is_none_or(|value| !value.eq_ignore_ascii_case("close"));
                        log.lock().unwrap().push(request);
                        write_reply(&mut stream, &reply, &stopped, reuse);
                        if !reuse || stopped.load(Ordering::SeqCst) {
                            break;
                        }
                    }
                }));
            }
            // The listener closes here, before the workers finish.
            drop(listener);
            for worker in workers {
                let _ = worker.join();
            }
        });
        Ok(Self {
            port,
            keep_alive,
            requests,
            connections,
            stop,
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// `http://127.0.0.1:<port>`.
    pub fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// `http://127.0.0.1:<port>/v1`, an OpenAI-compatible API root.
    pub fn base_url(&self) -> String {
        format!("{}/v1", self.origin())
    }

    /// Every request served since the last start, in arrival order.
    pub fn requests(&self) -> Vec<HandledRequest> {
        self.requests.lock().unwrap().clone()
    }

    pub fn connection_count(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    /// `METHOD target` of every request, for asserting what was contacted.
    pub fn paths(&self) -> Vec<String> {
        self.requests()
            .into_iter()
            .map(|request| format!("{} {}", request.method, request.target))
            .collect()
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// Stops serving and serves `handler` again on the same port, with a
    /// fresh request log: a service that went down and came back, at the
    /// address a saved configuration still names.
    pub fn restart(
        &mut self,
        handler: impl Fn(&HandledRequest) -> Reply + Send + Sync + 'static,
    ) -> std::io::Result<()> {
        self.shutdown();
        let mut attempts = 0;
        let listener = loop {
            match TcpListener::bind(("127.0.0.1", self.port)) {
                Ok(listener) => break listener,
                // The old listener may take a moment to let go of the port.
                Err(_) if attempts < 200 => {
                    attempts += 1;
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(error),
            }
        };
        *self = Self::serve(listener, Arc::new(handler), self.keep_alive)?;
        Ok(())
    }
}

impl Drop for FakeService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod fake_service_tests {
    use super::*;

    fn get(port: u16, target: &str, extra: &str) -> String {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(stream, "GET {target} HTTP/1.1\r\nHost: x\r\n{extra}\r\n").unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn answers_by_path_keeps_requests_and_restarts_on_its_port() {
        let calls = Arc::new(Mutex::new(0));
        let counted = calls.clone();
        let mut service = FakeService::start(move |request| {
            *counted.lock().unwrap() += 1;
            match request.target.as_str() {
                "/v1/models" => Reply::json(200, r#"{"data": []}"#),
                "/v1/stream" => Reply::sse(&[r#"{"n": 1}"#], true).chunked(3),
                _ => Reply::json(404, "{}"),
            }
        })
        .unwrap();
        let port = service.port();
        assert!(get(port, "/v1/models", "").ends_with(r#"{"data": []}"#));
        let streamed = get(port, "/v1/stream", "Authorization: Bearer k\r\n");
        assert!(
            streamed.contains("transfer-encoding: chunked"),
            "{streamed}"
        );
        assert!(get(port, "/nope", "").starts_with("HTTP/1.1 404"));
        assert_eq!(*calls.lock().unwrap(), 3);
        assert_eq!(
            service.paths(),
            ["GET /v1/models", "GET /v1/stream", "GET /nope"]
        );
        assert_eq!(
            service.requests()[1].header("authorization"),
            Some("Bearer k")
        );
        assert_eq!(service.base_url(), format!("http://127.0.0.1:{port}/v1"));
        // Down and back at the same address, with a fresh log.
        service
            .restart(|_| Reply::json(503, r#"{"error": "down"}"#))
            .unwrap();
        assert_eq!(service.port(), port);
        assert!(service.paths().is_empty());
        assert!(get(port, "/v1/models", "").starts_with("HTTP/1.1 503"));
        assert_eq!(service.paths(), ["GET /v1/models"]);
    }
}

/// Public synthetic TLS fixtures (see `tests/fixtures/README.md`): PEM
/// certificate and key pairs. Both self-signed ones name `localhost`.
pub mod fixtures {
    pub const SELF_SIGNED: (&[u8], &[u8]) = (
        include_bytes!("../tests/fixtures/lnd-ca.pem"),
        include_bytes!("../tests/fixtures/lnd-ca-key.pem"),
    );
    pub const OTHER_SELF_SIGNED: (&[u8], &[u8]) = (
        include_bytes!("../tests/fixtures/openssl-ca.pem"),
        include_bytes!("../tests/fixtures/openssl-ca-key.pem"),
    );
    /// An ordinary `localhost` server leaf `SELF_SIGNED`'s key issued.
    pub const LEAF_OF_SELF_SIGNED: (&[u8], &[u8]) = (
        include_bytes!("../tests/fixtures/lnd-leaf.pem"),
        include_bytes!("../tests/fixtures/lnd-leaf-key.pem"),
    );
    /// Self-signed for `localhost`, valid only during 2020.
    pub const EXPIRED: (&[u8], &[u8]) = (
        include_bytes!("../tests/fixtures/expired.pem"),
        include_bytes!("../tests/fixtures/expired-key.pem"),
    );
    /// Issued by `TEST_CA` for `localhost` and `hidden.onion`.
    pub const CA_SIGNED: (&[u8], &[u8]) = (
        include_bytes!("../tests/fixtures/server.pem"),
        include_bytes!("../tests/fixtures/server-key.pem"),
    );
    pub const TEST_CA: &[u8] = include_bytes!("../tests/fixtures/ca.pem");
}

/// Owned loopback TLS server. Every connection completes a handshake with
/// the current certificate (replace it to model a server whose certificate
/// changed), records the first application bytes, and answers with `reply`.
pub struct FakeTls {
    port: u16,
    identity: Arc<Mutex<(Vec<u8>, Vec<u8>)>>,
    connections: Arc<std::sync::atomic::AtomicUsize>,
    hits: Arc<Mutex<Vec<Vec<u8>>>>,
    accept_hook: AcceptHook,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

type AcceptHook = Arc<Mutex<Option<Box<dyn Fn(usize) + Send>>>>;

impl FakeTls {
    pub fn start(
        identity: (&[u8], &[u8]),
        reply: impl Fn(&[u8]) -> Vec<u8> + Send + 'static,
    ) -> std::io::Result<Self> {
        use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let identity = Arc::new(Mutex::new((identity.0.to_vec(), identity.1.to_vec())));
        let current = identity.clone();
        let connections = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let accepted = connections.clone();
        let hits = Arc::new(Mutex::new(Vec::new()));
        let requests = hits.clone();
        let accept_hook: AcceptHook = Arc::new(Mutex::new(None));
        let hook = accept_hook.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = thread::spawn(move || loop {
            if stopped.load(Ordering::SeqCst) {
                return;
            }
            let socket = match listener.accept() {
                Ok((socket, _)) => socket,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(2));
                    continue;
                }
                Err(_) => return,
            };
            let number = accepted.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some(hook) = hook.lock().unwrap().as_ref() {
                hook(number);
            }
            let _ = socket.set_nonblocking(false);
            let _ = socket.set_read_timeout(Some(Duration::from_secs(3)));
            let _ = socket.set_write_timeout(Some(Duration::from_secs(3)));
            let (cert, key) = current.lock().unwrap().clone();
            let config = rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from_pem_slice(&cert).unwrap()],
                PrivateKeyDer::from_pem_slice(&key).unwrap(),
            )
            .unwrap();
            let mut stream = rustls::StreamOwned::new(
                rustls::ServerConnection::new(Arc::new(config)).unwrap(),
                socket,
            );
            let mut buffer = [0; 8192];
            let Ok(count) = stream.read(&mut buffer) else {
                continue; // the client refused or aborted the handshake
            };
            if count == 0 {
                continue;
            }
            requests.lock().unwrap().push(buffer[..count].to_vec());
            let _ = stream.write_all(&reply(&buffer[..count]));
            let _ = stream.flush();
            stream.conn.send_close_notify();
            let _ = stream.flush();
        });
        Ok(Self {
            port,
            identity,
            connections,
            hits,
            accept_hook,
            stop,
            thread: Some(thread),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Run `hook` with each connection's number (from 1) once it is accepted
    /// and before its handshake: a test's "meanwhile" step.
    pub fn on_accept(&self, hook: impl Fn(usize) + Send + 'static) {
        *self.accept_hook.lock().unwrap() = Some(Box::new(hook));
    }

    /// Serve another certificate from the next connection on.
    pub fn set_identity(&self, identity: (&[u8], &[u8])) {
        *self.identity.lock().unwrap() = (identity.0.to_vec(), identity.1.to_vec());
    }

    /// Accepted TCP connections, whether or not their handshake completed.
    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    /// Application data each completed connection sent first.
    pub fn requests(&self) -> Vec<Vec<u8>> {
        self.hits.lock().unwrap().clone()
    }
}

impl Drop for FakeTls {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
