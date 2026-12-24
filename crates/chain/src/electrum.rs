use super::*;
use kassiber_net::{Connection, Gate};
use serde_json::json;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};

/// Bitcoin and Liquid use the same newline-delimited Electrum protocol. A batch
/// is multiple request lines, not a JSON array. Responses may be out of order.
pub struct ElectrumClient {
    backend: Backend,
    gate: Gate,
    consent: Option<Consent>,
    reader: BufReader<Connection>,
    next_id: u64,
    changed: bool,
    pub server_version: Value,
}
impl ElectrumClient {
    /// Dedicated one-shot Pro submit. The generic read allowlist stays closed.
    /// Never reconnect or retry a submission whose outcome may be unknown.
    #[cfg(feature = "pro")]
    pub fn submit_payment(mut self, raw: String, deadline: Instant) -> Result<Value> {
        self.gate
            .authorize(self.backend.request.clone(), self.consent.clone())
            .map_err(|e| e.app_error())?;
        self.batch_chunk(
            &[("blockchain.transaction.broadcast".into(), json!([raw]))],
            deadline,
        )
        .ok()
        .flatten()
        .and_then(|mut replies| replies.pop())
        .ok_or_else(|| {
            AppError::new(
                "broadcast_unknown",
                "Check the transaction ID before any further attempt.",
            )
        })
    }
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
            changed: false,
            server_version: Value::Null,
        };
        client.server_version = client.call(
            "server.version",
            Some(&json!(["Kassiber", "1.6"])),
            deadline,
        )?;
        Ok(client)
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
        match self.batch_chunk(requests, deadline)? {
            Some(values) => results.extend(values),
            None if requests.len() > 1 => {
                // A size refusal leaves unread replies on the socket.
                check()?;
                *self = Self::connect_checked(
                    self.backend.clone(),
                    &self.gate,
                    self.consent.clone(),
                    deadline,
                    check,
                )?;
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
        self.reader
            .get_mut()
            .write_all(&payload)
            .map_err(io_error)?;
        let mut results = vec![Value::Null; requests.len()];
        let mut consumed = 0;
        let mut line = Vec::with_capacity(4096);
        while !pending.is_empty() {
            remaining(deadline)?;
            line.clear();
            // Bounded even when the peer never sends a newline. Total bytes,
            // including notifications/duplicate IDs, share the request budget.
            let count = self
                .reader
                .by_ref()
                .take((RESPONSE_LIMIT - consumed + 1) as u64)
                .read_until(b'\n', &mut line)
                .map_err(io_error)?;
            consumed += count;
            if consumed > RESPONSE_LIMIT {
                return Ok(None);
            }
            if count == 0 {
                return Err(app(format!(
                    "Electrum backend '{}' closed the connection",
                    self.backend.name
                )));
            }
            let mut message =
                serde_json::from_slice::<Value>(&line).map_err(|_| self.format_error())?;
            if !message.is_object() {
                return Err(self.format_error());
            }
            let Some(id) = message.get("id").and_then(Value::as_u64) else {
                self.changed |= change_notice(&message);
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
    /// A subscription only lives on this socket. Reconnecting and splitting
    /// an oversized batch would silently lose previously subscribed scripts.
    pub fn subscribe_scripts(
        &mut self,
        hashes: &[String],
        deadline: Instant,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<()> {
        for chunk in hashes.chunks(self.backend.batch_size) {
            check()?;
            let calls = chunk
                .iter()
                .map(|hash| ("blockchain.scripthash.subscribe".to_owned(), json!([hash])))
                .collect::<Vec<_>>();
            let statuses = self
                .batch_chunk(&calls, deadline)?
                .ok_or_else(|| self.format_error())?;
            if !statuses.iter().all(|v| {
                v.is_null()
                    || v.as_str()
                        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            }) {
                return Err(self.format_error());
            }
        }
        Ok(())
    }

    /// A notification is only a wake-up hint. Never apply the message as
    /// wallet data. Partial lines on timeout fail closed to avoid desync.
    pub fn wait_for_change(&mut self, deadline: Instant) -> Result<bool> {
        if std::mem::take(&mut self.changed) {
            return Ok(true);
        }
        self.reader.get_mut().set_deadline(Some(deadline));
        let mut line = Vec::new();
        match self.reader.by_ref().take(4097).read_until(b'\n', &mut line) {
            Ok(1..=4096) if line.last() == Some(&b'\n') => {
                let v: Value = serde_json::from_slice(&line).map_err(|_| self.format_error())?;
                if !change_notice(&v) {
                    return Err(self.format_error());
                }
                Ok(true)
            }
            Err(e)
                if line.is_empty()
                    && (matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) || matches!(
                        e.get_ref()
                            .and_then(|e| e.downcast_ref::<kassiber_net::Error>()),
                        Some(kassiber_net::Error::InvalidTimeout)
                    )) =>
            {
                Ok(false)
            }
            _ => Err(self.format_error()),
        }
    }
    fn format_error(&self) -> AppError {
        app(format!("Backend '{}' did not respond with Electrum-format JSON",self.backend.name))
            .with_hint("Check that the backend URL points to an Electrum server and uses the correct tcp/ssl port.").retryable(true)
    }
}
fn change_notice(v: &Value) -> bool {
    v["id"].is_null()
        && match v["method"].as_str() {
            Some("blockchain.headers.subscribe") => v["params"][0]["height"].is_u64(),
            Some("blockchain.scripthash.subscribe") => v["params"][0]
                .as_str()
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())),
            _ => false,
        }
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
