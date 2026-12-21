//! Replay an explicit, caller-held review. Only confirmed assertions keyed to a
//! physical subject are effective. Never infer answers from a template or venue.
use super::{invalid, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Verification {
    Full,
    ThirdParty,
    None,
    Unknown,
}

#[derive(Clone, Copy)]
pub(super) enum Decision {
    Claim {
        verification: Verification,
        other_exposure: bool,
    },
    Continuation,
    Rejected,
    Disputed,
}

#[derive(Clone, Copy)]
pub(super) struct ProvenanceClaim {
    pub revision: usize,
    pub decision: Decision,
}

impl ProvenanceClaim {
    // A reference back into the owner's private history, never its free text.
    pub fn projection(self) -> Value {
        let state = match self.decision {
            Decision::Claim { .. } => "confirmed",
            Decision::Continuation => "reviewed_continuation",
            Decision::Disputed => "disputed",
            Decision::Rejected => "rejected",
        };
        json!({"revision":self.revision,"state":state})
    }
}

pub(super) type Claims = BTreeMap<String, ProvenanceClaim>;
type Inverse = Vec<(String, Option<ProvenanceClaim>)>;

pub(super) fn fields(value: &Value, allowed: &[&str]) -> Result<()> {
    if !value.is_object()
        || value
            .as_object()
            .unwrap()
            .keys()
            .any(|k| !allowed.contains(&k.as_str()))
    {
        return Err(invalid());
    }
    Ok(())
}

fn reference(v: &Value) -> Result<()> {
    if v.as_str().is_some_and(|s| {
        !s.is_empty()
            && s.len() <= 96
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_:.".contains(&b))
    }) {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn decision(change: &Value, existing: bool, service: bool) -> Result<Decision> {
    let action = change["action"].as_str().ok_or_else(invalid)?;
    if matches!(action, "reject" | "dispute" | "continue") {
        fields(change, &["subject", "action", "evidence_ref"])?;
        if let Some(v) = change.get("evidence_ref") {
            reference(v)?;
        }
        return match action {
            "reject" => Ok(Decision::Rejected),
            "dispute" => Ok(Decision::Disputed),
            "continue" if !service => Ok(Decision::Continuation),
            _ => Err(invalid()),
        };
    }
    fields(
        change,
        &[
            "subject",
            "action",
            "verification",
            "method",
            "payment",
            "other_exposure",
            "source_ref",
            "payment_ref",
            "account_ref",
            "counterparty_ref",
            "evidence_ref",
            "effective_at",
        ],
    )?;
    if !matches!((action, existing), ("confirm", false) | ("revise", true)) {
        return Err(invalid());
    }
    for key in [
        "source_ref",
        "payment_ref",
        "account_ref",
        "counterparty_ref",
        "evidence_ref",
    ] {
        if let Some(v) = change.get(key) {
            reference(v)?;
        }
    }
    if let Some(at) = change.get("effective_at") {
        crate::time::timestamp(at.as_str().ok_or_else(invalid)?).map_err(|_| invalid())?;
    }
    let verification = match change["verification"].as_str() {
        Some("full") => Verification::Full,
        Some("third_party") => Verification::ThirdParty,
        Some("none") => Verification::None,
        Some("unknown") => Verification::Unknown,
        _ => return Err(invalid()),
    };
    if !matches!(
        change["method"].as_str(),
        Some("exchange" | "p2p" | "gift" | "income" | "other" | "unknown" | "service")
    ) || (change["method"] == "service") != service
        || !matches!(
            change["payment"].as_str(),
            Some("bank" | "cash" | "card" | "crypto" | "other" | "unknown")
        )
    {
        return Err(invalid());
    }
    let other_exposure = change["other_exposure"].as_bool().ok_or_else(invalid)?;
    Ok(Decision::Claim {
        verification,
        other_exposure,
    })
}

pub(super) fn replay(batches: &[Value], subjects: &BTreeSet<String>) -> Result<Claims> {
    let mut claims = Claims::new();
    // Keep only touched subjects. Copying all prior decisions per revision
    // lets a short stream of single edits multiply memory use.
    let mut history: Vec<(usize, Inverse)> = Vec::new();
    for (index, batch) in batches.iter().enumerate() {
        let revision = index + 1;
        fields(batch, &["revision", "author_ref", "changes", "undo"])?;
        reference(&batch["author_ref"])?;
        if batch["revision"] != revision || revision > 512 {
            return Err(invalid());
        }
        if let Some(undo) = batch.get("undo") {
            let Some((prior, saved)) = history.pop() else {
                return Err(invalid());
            };
            if batch.get("changes").is_some() || *undo != prior {
                return Err(invalid());
            }
            for (subject, old) in saved {
                if let Some(claim) = old {
                    claims.insert(subject, claim);
                } else {
                    claims.remove(&subject);
                }
            }
            continue;
        }
        let changes = batch["changes"]
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or_else(invalid)?;
        let mut touched = BTreeSet::new();
        let mut inverse = Vec::new();
        for change in changes {
            let subject = change["subject"].as_str().ok_or_else(invalid)?;
            if !subjects.contains(subject) || !touched.insert(subject) {
                return Err(invalid());
            }
            let decision = decision(
                change,
                claims.contains_key(subject),
                subject.starts_with("spend:"),
            )?;
            let old = claims.insert(subject.to_owned(), ProvenanceClaim { revision, decision });
            inverse.push((subject.to_owned(), old));
        }
        history.push((revision, inverse));
    }
    Ok(claims)
}
