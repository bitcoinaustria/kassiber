//! A delivery is a host operation. No module, guest bytes, or guest-supplied
//! document template participates, including during preview.
use super::*;
use kassiber_commerce::{
    invoice::{Invoice, Payment, Void},
    Receipt, Sale,
};
use serde_json::json;
use std::collections::HashSet;

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Terms {
    due_msat: String,
    payment_instructions: Option<String>,
}

pub struct Share<'a> {
    pub source: &'a Path,
    pub destination: &'a Path,
    pub key: &'a str,
    pub format: &'a str,
    pub approval: Option<&'a str>,
    /// Independently entered terms, outside the guest command.
    pub confirmation: Option<&'a Path>,
}

fn invoice(h: &Archive, key: &str) -> Result<(Invoice, Sale)> {
    let mut records = h.records.iter().filter(|r| r.key() == Ok(key));
    let root = records.next().filter(|r| r.action == "issue").ok_or(BAD)?;
    let invoice: Invoice = serde_json::from_value(root.data.clone()).map_err(|_| BAD)?;
    let mut sale = invoice.sale().map_err(|_| BAD)?;
    let mut refs = HashSet::new();
    for r in records {
        match r.action.as_str() {
            "receive" => {
                let payment: Payment = serde_json::from_value(r.data.clone()).map_err(|_| BAD)?;
                if !payment.reviewed || !refs.insert(payment.reference) {
                    return Err(BAD);
                }
                sale.receipts.push(Receipt {
                    date: payment.date,
                    msat: payment.msat,
                });
            }
            "void" if sale.voided.is_none() => {
                let cancel: Void = serde_json::from_value(r.data.clone()).map_err(|_| BAD)?;
                sale.voided = Some(cancel.date);
            }
            _ => return Err(BAD),
        }
    }
    sale.validate().map_err(|_| BAD)?;
    Ok((invoice, sale))
}

fn safe_text(s: &str) -> bool {
    // Every dynamic string goes in an escaped text node. Refuse common
    // external references as well, even in a pasted payment instruction.
    crate::plain(s, 1024)
        && !s.contains(['<', '>', '/', '\\', '@'])
        && s.split_whitespace().all(|word| {
            // A trailing colon can end a label. A colon within a token
            // could introduce a URI even without slashes.
            let word = word.strip_suffix(':').unwrap_or(word);
            if word.contains(':') {
                return false;
            }
            let word =
                word.trim_matches(|c: char| matches!(c, '.' | ',' | ';' | '(' | ')' | '!' | '?'));
            if !word.contains('.') {
                return true;
            }
            // A decimal amount or version is ordinary invoice text. Continue
            // to reject domain names and dotted network addresses.
            let mut count = 0;
            for part in word.split('.') {
                if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                    return false;
                }
                count += 1;
            }
            count <= 3
        })
}

#[test]
fn invoice_text_accepts_decimals_but_not_references() {
    assert!(safe_text("Consulting version 1.2, release (2.1.0)."));
    assert!(safe_text("Design: phase 1"));
    for text in [
        "example.org",
        "example.org:",
        "bitcoin:bc1qexample",
        "javascript:alert(1)",
        "https://example.org",
        "127.0.0.1",
        "<a>",
        "pay@example.org",
    ] {
        assert!(!safe_text(text));
    }
}

impl Share<'_> {
    pub fn execute(self, secret: &str) -> Result<Value> {
        let src = path(self.source)?;
        let dest = path(self.destination)?;
        if journal::current(&dest)?.is_some() {
            return Err("Choose a new export path");
        }
        let sealed = journal::current(&src)?.ok_or(READ)?;
        let h = Archive::unlock(&sealed, secret)?;
        let (bill, sale) = invoice(&h, self.key)?;
        let paid = sale.validate().map_err(|_| BAD)?;
        let due = if sale.voided.is_some() {
            0
        } else {
            sale.due_msat - paid
        };
        let (document, terms) = match self.format {
            "invoice" => {
                if ![&bill.seller, &bill.customer, &bill.payment_instructions]
                    .iter()
                    .all(|s| safe_text(s))
                    || bill.lines.iter().any(|line| !safe_text(&line.description))
                {
                    return Err("Unsafe document text");
                }
                let payment = (due > 0).then_some(bill.payment_instructions.clone());
                (
                    print::html(&bill, &sale).map_err(|_| BAD)?,
                    Some(Terms {
                        due_msat: due.to_string(),
                        payment_instructions: payment,
                    }),
                )
            }
            "sale" => (serde_json::to_string_pretty(&sale).map_err(|_| BAD)?, None),
            _ => return Err("Expected invoice or sale"),
        };
        let mut view = json!({
            "source": src, "history_id": h.history_id, "package": h.package,
            "destination": dest, "format": self.format, "key": self.key,
            "document": document, "terms": terms, "exported": false
        });
        let token = digest(&("share.v1", sha256(&sealed), &view))?;
        match self.approval {
            None if self.confirmation.is_none() => view["approval"] = token.into(),
            Some(value) if value == token => {
                match (terms, self.confirmation) {
                    (Some(expected), Some(file)) => {
                        let confirmed: Terms =
                            serde_json::from_slice(&crate::registry::read(file, 4096)?)
                                .map_err(|_| BAD)?;
                        if confirmed != expected {
                            return Err("Payment terms do not match");
                        }
                    }
                    (None, None) => {}
                    _ => return Err("Confirm invoice payment terms separately"),
                }
                let _lock = journal::lock_current(&src, &sealed)?;
                journal::save(&dest, None, document.as_bytes())?;
                view["exported"] = true.into();
            }
            _ => return Err(STALE),
        }
        Ok(view)
    }
}

/// Guest-free plaintext rescue to a fresh destination. The preview binds
/// the entire recovery JSON without passing large archives through JSONL.
pub fn export_recovery(
    source: &Path,
    destination: &Path,
    secret: &str,
    approval: Option<&str>,
) -> Result<Value> {
    let source = path(source)?;
    let destination = path(destination)?;
    if journal::current(&destination)?.is_some() {
        return Err("Choose a new recovery path");
    }
    let sealed = journal::current(&source)?.ok_or(READ)?;
    let archive = Archive::unlock(&sealed, secret)?;
    let bytes = Zeroizing::new(encode(&archive)?);
    let mut view = json!({"source":source,"history_id":archive.history_id,"package":archive.package,
        "destination":destination,"records":archive.records.len(),"erased_slots":archive.erased.len(),
        "schema":archive.schema,"plaintext_sha256":sha256(&bytes),"exported":false});
    let token = digest(&("recover.v1", sha256(&sealed), &view))?;
    match approval {
        None => view["approval"] = token.into(),
        Some(value) if value == token => {
            let _guard = journal::lock_current(&source, &sealed)?;
            journal::save(&destination, None, &bytes)?;
            view["exported"] = true.into();
        }
        _ => return Err(STALE),
    }
    Ok(view)
}
