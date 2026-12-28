//! Single-asset entries. Only signed wallet ledgers infer direction from a
//! sign. Other readers require the source's transaction type or file layout.
use super::*;

pub(super) fn transfer(kind: &str) -> &'static str {
    match kind {
        "deposit" | "userdeposit" | "receive" | "recv" | "inbound transfer"
        | "inbound_transfer" => "deposit",
        "withdraw" | "withdrawal" | "send" | "sent" | "outbound transfer" | "outbound_transfer" => {
            "withdrawal"
        }
        _ => "",
    }
}

pub(super) fn signed(value: &str) -> &'static str {
    if value.starts_with('-') {
        "withdrawal"
    } else {
        "deposit"
    }
}

/// Signed withdrawals and unsigned receipts share one quantity check.
pub(super) fn event(
    kind: &'static str,
    at: &str,
    raw: &str,
    code: &str,
    charge: Option<Leg>,
    id: &str,
) -> Checked<Event> {
    let (incoming, outgoing) = match kind {
        "withdrawal" | "spend" | "gift" | "lost" | "stolen" | "donation" => (None, leg(raw, code)?),
        "" => return Err(KIND),
        _ => (leg(unsigned(raw)?, code)?, None),
    };

    Event::new(kind, at, incoming, outgoing, charge).map(|e| e.reference(id))
}

pub(super) fn timestamp(
    stamp: &str,
    fallback: impl FnOnce(&str) -> Checked<String>,
) -> Checked<String> {
    if stamp.bytes().all(|c| c.is_ascii_digit()) {
        epoch(stamp)
    } else {
        fallback(stamp)
    }
}
