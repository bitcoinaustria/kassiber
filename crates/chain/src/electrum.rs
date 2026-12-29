use super::*;
use kassiber_net::{Connection, Gate};
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};

/// A server that restarts is back within a few seconds.
const RECONNECT_PAUSES: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(2)];

/// Bitcoin and Liquid use the same newline-delimited Electrum protocol. A batch
/// is multiple request lines, not a JSON array. Responses may be out of order.
pub struct ElectrumClient {
    backend: Backend,
    gate: Gate,
    consent: Option<Consent>,
    reader: BufReader<Connection>,
    next_id: u64,
    /// Script hashes reported as changed, kept only by a live connection
    /// ([`ElectrumClient::subscribe_scripts`]); every other read drops them.
    notices: Option<Vec<String>>,
    /// The start of a message whose rest has not arrived yet.
    partial: Vec<u8>,
    /// Whether a lost connection comes back by itself ([`Self::reconnecting`]).
    reconnects: bool,
    /// The peer ended this connection. A mere timeout does not count: asking
    /// a silent server again only makes the user wait longer.
    lost: bool,
    pub server_version: Value,
}
impl ElectrumClient {
    /// Full-header anchor for compatibility history and timestamp caches.
    /// Height alone cannot distinguish a same-height reorg.
    pub fn tip_fingerprint(&mut self, deadline: Instant) -> Option<String> {
        self.tip_anchor(deadline).0
    }
    /// `_electrum_tip_fingerprint(client, anchor=...)`: the tip header's
    /// fingerprint and the tip height as a cache anchor (a block height a
    /// checkpoint can hold). Either is absent when the reply cannot prove it.
    pub fn tip_anchor(&mut self, deadline: Instant) -> (Option<String>, Option<u32>) {
        let Ok(tip) = self.call("blockchain.headers.subscribe", Some(&json!([])), deadline) else {
            return (None, None);
        };
        let height = match tip.get("height") {
            Some(Value::Number(n)) if n.to_string().bytes().all(|b| b.is_ascii_digit()) => n,
            _ => return (None, None),
        };
        let anchor = n_to_u32(height);
        (tip_fingerprint(&tip), anchor)
    }
    /// Refuse a server on the other side of the 2026 chain split (see
    /// [`split`]). Reads one header, and only from a mainnet server whose tip
    /// has reached the split.
    pub fn require_bitcoin(
        &mut self,
        chain: &str,
        network: &str,
        tip: u64,
        deadline: Instant,
    ) -> Result<()> {
        if !split::applies(chain, network) || !split::reached(tip) {
            return Ok(());
        }
        let header = self.call(
            "blockchain.block.header",
            Some(&json!([split::HEIGHT])),
            deadline,
        )?;
        let hash = header.as_str().and_then(genesis::bitcoin_header_hash);
        split::verify(hash.as_deref())
    }
    pub fn batch_size(&self) -> usize {
        self.backend.batch_size
    }
    /// Explicit connection includes Python's server.version negotiation.
    pub fn connect(
        backend: Backend,
        gate: &Gate,
        consent: Option<Consent>,
        deadline: Instant,
    ) -> Result<Self> {
        Self::connect_checked(backend, gate, consent, deadline, &|| Ok(()))
    }

    pub fn connect_checked(
        backend: Backend,
        gate: &Gate,
        consent: Option<Consent>,
        deadline: Instant,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Self> {
        check()?;
        let route = gate
            .authorize(backend.request.clone(), consent.clone())
            .map_err(|e| e.app_error())?;
        let mut connection = route
            .connect(backend.timeout.min(remaining(deadline)?))
            .map_err(|e| e.app_error())?;
        check()?;
        connection.set_deadline(Some(deadline));
        let mut client = Self {
            backend,
            gate: gate.clone(),
            consent,
            reader: BufReader::with_capacity(64 * 1024, connection),
            next_id: 0,
            notices: None,
            partial: Vec::new(),
            reconnects: false,
            lost: false,
            server_version: Value::Null,
        };
        client.server_version = client.call(
            "server.version",
            Some(&json!(["Kassiber", "1.6"])),
            deadline,
        )?;
        Ok(client)
    }
    /// For a wallet's own scan, which would otherwise start over. Lookups of
    /// optional details stay without: many of them in a row would each wait
    /// for a server that keeps hanging up.
    pub fn reconnecting(mut self, on: bool) -> Self {
        self.reconnects = on;
        self
    }
    pub fn call(
        &mut self,
        method: &str,
        params: Option<&Value>,
        deadline: Instant,
    ) -> Result<Value> {
        let mut results = self.batch_call(
            &[(method.to_owned(), params.cloned().unwrap_or(json!([])))],
            deadline,
        )?;
        Ok(results.remove(0))
    }
    pub fn batch_call(
        &mut self,
        requests: &[(String, Value)],
        deadline: Instant,
    ) -> Result<Vec<Value>> {
        self.batch_call_checked(requests, deadline, &|| Ok(()))
    }

    pub fn batch_call_checked(
        &mut self,
        requests: &[(String, Value)],
        deadline: Instant,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Vec<Value>> {
        // Validate the whole action before the first write, including later chunks.
        for (method, _) in requests {
            validate_method(method)?;
        }
        let mut results = Vec::with_capacity(requests.len());
        for chunk in requests.chunks(self.backend.batch_size) {
            self.batch_bounded(chunk, deadline, check, &mut results)?;
        }
        Ok(results)
    }

    fn batch_bounded(
        &mut self,
        requests: &[(String, Value)],
        deadline: Instant,
        check: &dyn Fn() -> Result<()>,
        results: &mut Vec<Value>,
    ) -> Result<()> {
        check()?;
        match self.chunk_reconnecting(requests, deadline, check)? {
            Some(values) => results.extend(values),
            None if requests.len() > 1 => {
                // A size refusal leaves unread replies on the socket.
                self.reconnect(deadline, check)?;
                let (left, right) = requests.split_at(requests.len() / 2);
                self.batch_bounded(left, deadline, check, results)?;
                self.batch_bounded(right, deadline, check, results)?;
            }
            None => {
                return Err(AppError::new(
                    "protocol_error",
                    "Electrum response exceeds size limit",
                ))
            }
        }
        Ok(())
    }
    fn reconnect(&mut self, deadline: Instant, check: &dyn Fn() -> Result<()>) -> Result<()> {
        check()?;
        let reconnects = self.reconnects;
        *self = Self::connect_checked(
            self.backend.clone(),
            &self.gate,
            self.consent.clone(),
            deadline,
            check,
        )?
        .reconnecting(reconnects);
        Ok(())
    }

    /// Every call is a read, so a connection lost midway asks the same again
    /// on a new one, twice at most. The scan before it stays.
    fn chunk_reconnecting(
        &mut self,
        requests: &[(String, Value)],
        deadline: Instant,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Option<Vec<Value>>> {
        let mut outcome = self.batch_chunk(requests, deadline);
        for pause in RECONNECT_PAUSES {
            if !(self.reconnects && self.lost && outcome.is_err()) {
                break;
            }
            http::wait_retry(pause, deadline, check)?;
            outcome = match self.reconnect(deadline, check) {
                Ok(()) => self.batch_chunk(requests, deadline),
                // Still away: `self` keeps the lost socket for the next try.
                Err(error) if error.code == "network_error" => Err(error),
                Err(error) => return Err(error),
            };
        }
        outcome
    }

    /// A reply over the response budget must be retried in smaller batches.
    fn batch_chunk(
        &mut self,
        requests: &[(String, Value)],
        deadline: Instant,
    ) -> Result<Option<Vec<Value>>> {
        remaining(deadline)?;
        self.reader.get_mut().set_deadline(Some(deadline));
        let mut pending = BTreeMap::new();
        let mut payload = Vec::with_capacity(requests.len().saturating_mul(128));
        for (index, (method, params)) in requests.iter().enumerate() {
            self.next_id = self
                .next_id
                .checked_add(1)
                .ok_or_else(|| app("Electrum request IDs exhausted"))?;
            pending.insert(self.next_id, (index, method));
            // Exact serde_json key order (`id`, `jsonrpc`, `method`, `params`)
            // without allocating an intermediate JSON object or cloning `params`.
            let _ = write!(
                payload,
                "{{\"id\":{},\"jsonrpc\":\"2.0\",\"method\":",
                self.next_id
            );
            serde_json::to_writer(&mut payload, method).expect("JSON method");
            payload.extend_from_slice(b",\"params\":");
            if truthy(params) {
                serde_json::to_writer(&mut payload, params).expect("JSON params");
            } else {
                payload.extend_from_slice(b"[]");
            }
            payload.extend_from_slice(b"}\n");
        }
        if payload.len() > RESPONSE_LIMIT {
            return Err(AppError::new(
                "protocol_error",
                "Electrum request exceeds size limit",
            ));
        }
        if let Err(error) = self.reader.get_mut().write_all(&payload) {
            return Err(self.io_error(error));
        }
        let mut results = vec![Value::Null; requests.len()];
        let mut consumed = 0;
        let mut line = Vec::with_capacity(4096);
        while !pending.is_empty() {
            remaining(deadline)?;
            line.clear();
            // Bounded even when the peer never sends a newline. Total bytes,
            // including notifications/duplicate IDs, share the request budget.
            let read = self
                .reader
                .by_ref()
                .take((RESPONSE_LIMIT - consumed + 1) as u64)
                .read_until(b'\n', &mut line);
            let count = match read {
                Ok(count) => count,
                Err(error) => return Err(self.io_error(error)),
            };
            consumed += count;
            if consumed > RESPONSE_LIMIT {
                return Ok(None);
            }
            if count == 0 {
                self.lost = true;
                return Err(self.closed_error());
            }
            let mut message =
                serde_json::from_slice::<Value>(&line).map_err(|_| self.format_error())?;
            if !message.is_object() {
                return Err(self.format_error());
            }
            let Some(id) = message.get("id").and_then(Value::as_u64) else {
                if let Some(notices) = &mut self.notices {
                    notices.extend(changed_script(&message));
                }
                continue;
            };
            let Some((index, method)) = pending.remove(&id) else {
                continue;
            };
            if let Some(error) = message.get("error").filter(|e| truthy(e)) {
                let detail = if let Some(obj) = error.as_object() {
                    format!(
                        "({}): {}",
                        obj.get("code")
                            .map(kassiber_value)
                            .unwrap_or_else(|| "unknown".into()),
                        obj.get("message")
                            .map(kassiber_value)
                            .unwrap_or_else(|| kassiber_value(error))
                    )
                } else {
                    kassiber_value(error)
                };
                // The server's text may repeat a backend credential.
                let detail =
                    kassiber_credentials::withhold(&detail, &self.backend.credential_forms(&[]));
                return Err(AppError::new(
                    "electrum_rpc_error",
                    format!("Electrum call {method} failed {}", redacted(&detail)),
                ));
            }
            results[index] = message
                .as_object_mut()
                .and_then(|obj| obj.remove("result"))
                .unwrap_or(Value::Null);
        }
        Ok(Some(results))
    }

    /// Subscribes on this connection and keeps its change notices from here
    /// on. A subscription lives only on its socket, so unlike `batch_call` this
    /// never reconnects to split an oversized batch.
    pub fn subscribe_scripts(
        &mut self,
        hashes: &[String],
        timeout: Duration,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Vec<Value>> {
        self.notices.get_or_insert_default();
        let mut statuses = Vec::with_capacity(hashes.len());
        for chunk in hashes.chunks(self.backend.batch_size.max(1)) {
            check()?;
            let calls = chunk
                .iter()
                .map(|hash| ("blockchain.scripthash.subscribe".to_owned(), json!([hash])))
                .collect::<Vec<_>>();
            statuses.extend(self.on_this_socket(&calls, timeout)?);
        }
        Ok(statuses)
    }

    /// Waits until `deadline` for the next script a subscription reports as
    /// changed. The notice is a hint to look: its status is not wallet data.
    pub fn next_change(&mut self, deadline: Instant) -> Result<Option<String>> {
        loop {
            if let Some(hash) = self.notices.as_mut().and_then(Vec::pop) {
                return Ok(Some(hash));
            }
            if !self.read_notice(deadline)? {
                return Ok(None);
            }
        }
    }

    /// Notices a dead connection while no script changes.
    pub fn ping(&mut self, timeout: Duration) -> Result<()> {
        self.on_this_socket(&[("server.ping".to_owned(), json!([]))], timeout)?;
        Ok(())
    }

    /// Reads one message sent without a request; `false` when it has not
    /// arrived completely by `deadline`. The next call reads the rest.
    fn read_notice(&mut self, deadline: Instant) -> Result<bool> {
        use std::io::ErrorKind::{TimedOut, WouldBlock};
        self.reader.get_mut().set_deadline(Some(deadline));
        let room = NOTICE_LIMIT.saturating_sub(self.partial.len()) as u64;
        match self
            .reader
            .by_ref()
            .take(room)
            .read_until(b'\n', &mut self.partial)
        {
            Ok(_) if self.partial.ends_with(b"\n") => {}
            Ok(0) if room > 0 => return Err(self.closed_error()),
            Ok(_) => return Err(self.format_error()),
            Err(error)
                if Instant::now() >= deadline || matches!(error.kind(), TimedOut | WouldBlock) =>
            {
                return Ok(false)
            }
            Err(error) => return Err(io_error(error)),
        }
        let line = std::mem::take(&mut self.partial);
        let message = serde_json::from_slice::<Value>(&line).map_err(|_| self.format_error())?;
        if let Some(notices) = &mut self.notices {
            notices.extend(changed_script(&message));
        }
        Ok(true)
    }

    fn on_this_socket(
        &mut self,
        calls: &[(String, Value)],
        timeout: Duration,
    ) -> Result<Vec<Value>> {
        let deadline = Instant::now() + timeout;
        // The rest of a message still on its way would be read as an answer.
        while !self.partial.is_empty() {
            if !self.read_notice(deadline)? {
                return Err(self.format_error());
            }
        }
        self.batch_chunk(calls, deadline)?
            .ok_or_else(|| self.format_error())
    }

    fn io_error(&mut self, error: std::io::Error) -> AppError {
        let error = kassiber_net::Error::from(error);
        self.lost = error.is_disconnect();
        error.app_error()
    }
    fn closed_error(&self) -> AppError {
        AppError::new(
            "network_error",
            format!(
                "Electrum backend '{}' closed the connection",
                self.backend.name
            ),
        )
        .retryable(true)
    }
    fn format_error(&self) -> AppError {
        app(format!("Backend '{}' did not respond with Electrum-format JSON",self.backend.name))
            .with_hint("Check that the backend URL points to an Electrum server and uses the correct tcp/ssl port.").retryable(true)
    }
}
/// Longer than any script or header notice.
const NOTICE_LIMIT: usize = 4096;

/// The script a `blockchain.scripthash.subscribe` notice names.
fn changed_script(message: &Value) -> Option<String> {
    (message["method"] == "blockchain.scripthash.subscribe")
        .then(|| message["params"][0].as_str())
        .flatten()
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_owned)
}
fn kassiber_value(value: &Value) -> String {
    kassiber_envelope::py_str(&details(value.clone()))
}
fn validate_method(method: &str) -> Result<()> {
    if [
        "server.version",
        "server.banner",
        "server.features",
        "blockchain.headers.subscribe",
        "blockchain.block.header",
        "blockchain.block.headers",
        "blockchain.scripthash.get_history",
        "blockchain.scripthash.get_balance",
        "blockchain.scripthash.listunspent",
        "blockchain.scripthash.subscribe",
        "blockchain.transaction.get",
        "blockchain.transaction.get_merkle",
        "blockchain.estimatefee",
        "mempool.get_fee_histogram",
    ]
    .contains(&method)
    {
        Ok(())
    } else {
        Err(AppError::new(
            "validation",
            "Unsupported watch-only Electrum method",
        ))
    }
}

fn n_to_u32(n: &serde_json::Number) -> Option<u32> {
    n.as_u64().and_then(|n| u32::try_from(n).ok())
}

fn tip_fingerprint(tip: &Value) -> Option<String> {
    match tip.get("height")? {
        Value::Number(n) if n.to_string().bytes().all(|b| b.is_ascii_digit()) => {}
        _ => return None,
    }
    header_fingerprint(tip.get("hex")?)
}

/// `_electrum_header_fingerprint`: SHA-256 of a hex header of at least 80
/// bytes. Cache anchors bind to the whole header, not its height.
pub fn header_fingerprint(header: &Value) -> Option<String> {
    use sha2::{Digest, Sha256};
    let text = header.as_str()?;
    // CPython bytes.fromhex permits ASCII whitespace between whole bytes.
    let mut raw = Vec::new();
    for pair in text.split([' ', '\t', '\n', '\r', '\x0b', '\x0c']) {
        if !pair.len().is_multiple_of(2) {
            return None;
        }
        for digits in pair.as_bytes().as_chunks::<2>().0 {
            let digits = std::str::from_utf8(digits).ok()?;
            raw.push(u8::from_str_radix(digits, 16).ok()?);
        }
    }
    (raw.len() >= 80).then(|| {
        Sha256::digest(raw)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    })
}

#[cfg(test)]
mod tip_tests {
    use super::*;
    #[test]
    fn compatibility_tip_fingerprint_binds_full_header_and_rejects_unknown_anchors() {
        let header = "00".repeat(80);
        let expected = "5b6fb58e61fa475939767d68a446f97f1bff02c0e5935a3ea8bb51e6515783d8";
        assert_eq!(
            tip_fingerprint(&json!({"height":5,"hex":header})).as_deref(),
            Some(expected)
        );
        assert_eq!(
            tip_fingerprint(&json!({"height":6,"hex":"00 ".repeat(80)})).as_deref(),
            Some(expected)
        );
        for changed in [format!("01{}", "00".repeat(79)), "00".repeat(81)] {
            assert_ne!(
                tip_fingerprint(&json!({"height":5,"hex":changed})).as_deref(),
                Some(expected)
            );
        }
        for unknown in [
            json!(null),
            json!({}),
            json!({"height":true,"hex":header}),
            json!({"height":5.0,"hex":header}),
            json!({"height":-1,"hex":header}),
            json!({"height":"5","hex":header}),
            json!({"height":5,"hex":"00".repeat(79)}),
            json!({"height":5,"hex":"0 0".repeat(80)}),
            json!({"height":5,"hex":"gg".repeat(80)}),
            json!({"height":5,"hex":false}),
        ] {
            assert_eq!(tip_fingerprint(&unknown), None, "{unknown}");
        }
    }
}
