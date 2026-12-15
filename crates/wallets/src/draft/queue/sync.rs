//! Exchange validated intents and partial approvals only. Both previews and
//! commits run the same reservation and signature checks under a write lock.
use super::*;
use bitcoin::base64::{engine::general_purpose::STANDARD, Engine};
use kassiber_net::peer::MAX_QUEUE_BYTES;

const HEADER: &[u8] = b"KBQ1\n";
const MAX_ITEMS: usize = 256;
const MAX_ITEM: usize = 1024 * 1024;

fn large() -> AppError {
    AppError::new("queue_too_large", "This queue exceeds the exchange limits.")
}

pub(in crate::draft) fn scope(
    conn: &Connection,
    profile: &str,
    workspace: &str,
) -> Result<[u8; 32]> {
    let identity: String = conn
        .query_row(
            "SELECT value FROM settings WHERE key='database_instance_id'",
            [],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    if !kassiber_store::valid_hex(&identity, 32) {
        return Err(stale());
    }
    let network = network::binding(conn, profile)?.ok_or_else(unsupported)?;
    Ok(Sha256::digest(
        json!(["kassiber-queue-v1", identity, workspace, profile, network]).to_string(),
    )
    .into())
}

fn live(conn: &Connection, profile: &str, id: &str, e: &Entry) -> Result<()> {
    let v = observed(conn, profile, id, e)?;
    if v["observed"] == true || v["conflict"] == true {
        return Err(stale());
    }
    Ok(())
}

fn export(conn: &Connection, profile: &str, id: &str, e: &Entry) -> Result<(Value, Value)> {
    live(conn, profile, id, e)?;
    let mut args = load_saved(conn, profile, id, e)?;
    let (view, complete) = signatures::checked(conn, &args, false)?;
    if complete.is_some() || view["proposal_txid"] != e.progress["proposal_txid"] {
        return Err(stale());
    }
    // Never send a local review (signer names, backend, chain state), or
    // untrusted PSBT metadata. Serialize only the locally rebuilt partial.
    args["proposal"]
        .as_object_mut()
        .ok_or_else(stale)?
        .remove("review_id");
    args["policy"] = view["signer_policy"].clone();
    args["txid"] = view["proposal_txid"].clone();
    if !args["previous"].is_null() {
        args["previous"] = json!(STANDARD.encode(signatures::wire_bytes(&view["psbt"])?))
    }
    let summary = json!({"wallet":id,"txid":view["proposal_txid"],"amount_sat":view["amount_sat"],"signed":view["signed_by"].as_array().ok_or_else(stale)?.len(),"required":view["required"]});
    Ok((args, summary))
}

pub(in crate::draft) fn offer(
    conn: &Connection,
    profile: &str,
    workspace: &str,
) -> Result<(Vec<u8>, Value)> {
    kassiber_setup::networks::read_snapshot(conn, || {
        let mut ids = BTreeSet::new();
        for (group, table) in [
            (BITCOIN_PROPOSALS, "bitcoin_proposals"),
            (BITCOIN_WORKSPACE, "bitcoin_pending"),
        ] {
            if optional::present(conn, group).map_err(|e| AppError::new(e.code, e.message))? {
                let mut stmt=conn.prepare(&format!("SELECT DISTINCT q.wallet_id FROM {table} q JOIN wallets w ON w.id=q.wallet_id AND w.profile_id=q.profile_id WHERE w.workspace_id=? AND q.profile_id=? LIMIT 257")).map_err(database_error)?;
                for id in stmt
                    .query_map(params![workspace, profile], |row| row.get::<_, String>(0))
                    .map_err(database_error)?
                {
                    ids.insert(id.map_err(database_error)?);
                }
            }
        }
        let mut bytes = HEADER.to_vec();
        let mut skipped = 0;
        let mut items = Vec::new();
        for id in ids {
            for e in entries(conn, profile, &id)? {
                if items.len() + skipped >= MAX_ITEMS {
                    return Err(large());
                }
                let Ok((item, summary)) = export(conn, profile, &id, &e) else {
                    skipped += 1;
                    continue;
                };
                let line = item.to_string();
                if line.len() > MAX_ITEM || bytes.len() + line.len() + 1 > MAX_QUEUE_BYTES {
                    return Err(large());
                }
                bytes.extend(line.as_bytes());
                bytes.push(b'\n');
                items.push(summary);
            }
        }
        let token = STANDARD.encode(Sha256::digest(&bytes));
        Ok((
            bytes,
            json!({"items":items,"skipped":skipped,"token":token}),
        ))
    })
}

#[derive(Default)]
pub(in crate::draft) struct Completions(std::collections::BTreeMap<String, Value>);
impl Completions {
    pub(in crate::draft) fn revisions(&self) -> Value {
        json!(self.0.keys().collect::<Vec<_>>())
    }
    pub(in crate::draft) fn extend(&mut self, other: Self) {
        while self.0.len() + other.0.len() > MAX_ITEMS {
            self.0.pop_first();
        }
        self.0.extend(other.0);
    }
    pub(in crate::draft) fn resume(&self, conn: &Connection, args: &Value) -> Result<Value> {
        let mut review = signers::dispatch(conn, args)?;
        if let Some(partial) = self.0.get(review["revision"].as_str().ok_or_else(stale)?) {
            // The desktop takes this through the existing import flow after review.
            review["sync_partial"] = json!(signatures::wire_bytes(partial)?);
        }
        Ok(review)
    }
}

struct Candidate {
    args: Value,
    review: Value,
    state: &'static str,
}

fn candidate(conn: &Connection, profile: &str, item: &Value) -> Result<Candidate> {
    let id = item["proposal"]["wallet"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or_else(stale)?;
    let txid = item["txid"]
        .as_str()
        .filter(|v| kassiber_store::valid_hex(v, 64))
        .ok_or_else(stale)?;
    if item
        .as_object()
        .is_none_or(|m| m.len() != 4 || !m.contains_key("previous"))
        || item["proposal"].get("review_id").is_some()
        || item["proposal"].get("selection").is_some()
        || item["proposal"].get("candidates").is_some()
        || !(item["previous"].is_null() || item["previous"].is_string())
    {
        return Err(stale());
    }
    let rows = entries(conn, profile, id)?;
    let old = rows.iter().find(|r| r.progress["proposal_txid"] == txid);
    let mut args = if let Some(row) = old {
        live(conn, profile, id, row)?;
        let mut local = load_saved(conn, profile, id, row)?;
        local["revision"] = json!(row.revision);
        local
    } else {
        if rows.len() >= LIMIT {
            return Err(conflict());
        }
        let mut proposal = item["proposal"].clone();
        let view = build(conn, &proposal, false)?;
        proposal["review_id"] = view["review_id"].clone();
        json!({"proposal":proposal})
    };
    // Match existing proposals by the exact unsigned transaction. Rebuild
    // using the receiving book's policy, labels, tip and reservation state.
    let mut remote = json!({"proposal":args["proposal"],"previous":item["previous"]});
    let (incoming, full) = signatures::checked(conn, &remote, false)?;
    if full.is_some()
        || incoming["proposal_txid"] != txid
        || incoming["signer_policy"] != item["policy"]
    {
        return Err(stale());
    }
    if old.is_none() {
        let p = json!({"proposal_txid":txid,"inputs":incoming["outpoints"],"fee_bump":incoming["fee_bump"]});
        if seen(conn, profile, id, txid)? || competing(conn, profile, id, &p)? {
            return Err(stale());
        }
        return Ok(Candidate {
            args: remote,
            review: incoming,
            state: "new",
        });
    }
    let (local, full) = signatures::checked(conn, &args, false)?;
    if full.is_some() {
        return Err(stale());
    }
    let known = local["signed_by"].as_array().ok_or_else(stale)?;
    if incoming["signed_by"]
        .as_array()
        .ok_or_else(stale)?
        .iter()
        .all(|fp| known.contains(fp))
    {
        return Ok(Candidate {
            args,
            review: local,
            state: "same",
        });
    }
    args["signed"] = remote["previous"].take();
    let (review, complete) = signatures::checked(conn, &args, false)?;
    args["previous"] = json!(STANDARD.encode(signatures::wire_bytes(&incoming["psbt"])?));
    args.as_object_mut().ok_or_else(stale)?.remove("signed");
    Ok(Candidate {
        args,
        review,
        state: if complete.is_some() {
            "complete"
        } else {
            "merge"
        },
    })
}

impl Completions {
    pub(in crate::draft) fn reconcile(
        &self,
        conn: &Connection,
        profile: &str,
        bytes: &[u8],
        expected: Option<&str>,
    ) -> Result<(Value, Completions)> {
        if bytes.len() > MAX_QUEUE_BYTES || !bytes.ends_with(b"\n") {
            return Err(large());
        }
        let data = bytes.strip_prefix(HEADER).ok_or_else(stale)?;
        let tx = kassiber_store::write_transaction(conn).map_err(database_error)?;
        let mut items = Vec::new();
        let mut seen = BTreeSet::new();
        let mut changes = 0;
        let mut complete = Completions::default();
        let mut commitment = Sha256::new();
        commitment.update(bytes);
        for line in data.split_inclusive(|b| *b == b'\n') {
            if items.len() >= MAX_ITEMS || line.len() > MAX_ITEM + 1 {
                return Err(large());
            }
            let item: Value = serde_json::from_slice(line).map_err(|_| stale())?;
            if !seen.insert((
                item["proposal"]["wallet"]
                    .as_str()
                    .ok_or_else(stale)?
                    .to_owned(),
                item["txid"].as_str().ok_or_else(stale)?.to_owned(),
            )) {
                return Err(stale());
            }
            let Ok(Candidate {
                args,
                review,
                state,
            }) = candidate(&tx, profile, &item)
            else {
                let txid = item["txid"]
                    .as_str()
                    .filter(|v| kassiber_store::valid_hex(v, 64));
                items.push(json!({"state":"skip","txid":txid}));
                continue;
            };
            let id = review["wallet"].as_str().ok_or_else(stale)?;
            let txid = review["proposal_txid"].as_str().ok_or_else(stale)?;
            let signed = review["signed_by"].as_array().ok_or_else(stale)?.len();
            // Keep a previously accepted quorum intact until its local revision
            // changes. Another exchange cannot replace that volatile approval.
            let state = if let Some(partial) = args["revision"].as_str().and_then(|r| self.0.get(r))
            {
                if state == "same" || (state == "complete" && *partial == args["previous"]) {
                    "same"
                } else {
                    items.push(json!({"state":"skip","txid":txid}));
                    continue;
                }
            } else {
                state
            };
            commitment.update(
                json!([args["revision"], review["review_id"], review["signed_by"]]).to_string(),
            );
            items.push(json!({"state":state,"wallet":id,"txid":txid,"amount_sat":review["amount_sat"],"required":review["required"],"signed":signed}));
            if state == "same" {
                continue;
            }
            changes += 1;
            if state == "complete" {
                // Never put enough signatures to spend into the persistent queue.
                complete.0.insert(
                    args["revision"].as_str().ok_or_else(stale)?.into(),
                    args["previous"].clone(),
                );
            } else {
                dispatch(&tx, profile, id, "queue", &args)?;
            }
            if signed > 0 {
                signers::record_locked(&tx, &review, txid)?;
            }
        }
        commitment.update(json!(items).to_string());
        let token = STANDARD.encode(commitment.finalize());
        let result = json!({"items":items,"changes":changes,"token":token,"ready":complete.0.keys().collect::<Vec<_>>()});
        if let Some(expected) = expected {
            if token != expected || changes == 0 {
                return Err(stale());
            }
            tx.commit().map_err(database_error)?;
        } else {
            tx.rollback().map_err(database_error)?;
        }
        Ok((result, complete))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draft::{
        fixture,
        observed_tests::{empty, external, simulated},
    };

    fn reconcile(
        conn: &Connection,
        profile: &str,
        bytes: &[u8],
        expected: Option<&str>,
    ) -> Result<(Value, Completions)> {
        Completions::default().reconcile(conn, profile, bytes, expected)
    }

    fn book() -> (Connection, Value) {
        let temp = empty();
        fixture::seed(&temp, true, Some("signet"));
        let keys = (1..=3).map(|n| simulated(n, true).1).collect::<Vec<_>>();
        let setup = setup::preview(
            &temp,
            &json!({"network":"signet","required":2,"signers":keys}),
        )
        .unwrap();
        let (r, c) = setup["material"]
            .as_str()
            .unwrap()
            .split_once('\n')
            .unwrap();
        let conn = empty();
        let mut p = fixture::populate(&conn, Some("signet"), r.into(), c.into());
        p["review_id"] = prepare(&conn, &p).unwrap()["review_id"].clone();
        (conn, p)
    }
    fn save(c: &Connection, p: &Value, signer: Option<u8>) -> Value {
        let psbt = signatures::decode(&prepare(c, p).unwrap()["psbt"]).unwrap();
        let previous = signer.map(|n| external(&psbt, simulated(n, true).0).serialize());
        signers::dispatch(
            c,
            &json!({"action":"queue","wallet":"w","proposal":p,"previous":previous}),
        )
        .unwrap()["queued"]["revision"]
            .clone()
    }
    fn apply(c: &Connection, data: &[u8], state: &str) -> Completions {
        let v = reconcile(c, "p", data, None).unwrap().0;
        assert_eq!(v["items"][0]["state"], state);
        assert!(reconcile(c, "p", data, Some("stale")).is_err());
        reconcile(c, "p", data, v["token"].as_str()).unwrap().1
    }
    #[test]
    fn new_then_merge_is_local_idempotent_and_never_uses_sender_progress() {
        let (a, p) = book();
        save(&a, &p, None);
        let (b, _) = book();
        b.execute(
            "UPDATE chain_observer_instances SET state_epoch=state_epoch+1",
            [],
        )
        .unwrap();
        let (data, summary) = offer(&a, "p", "ws").unwrap();
        assert_eq!(summary["skipped"], 0);
        let raw = std::str::from_utf8(&data).unwrap();
        for field in [
            "review_id",
            "names",
            "backend",
            "revision",
            "tpub",
            "signed_count",
        ] {
            assert!(!raw.contains(field))
        }
        let plan = reconcile(&b, "p", &data, None).unwrap().0;
        assert_eq!(plan["items"][0]["state"], "new");
        assert!(entries(&b, "p", "w").unwrap().is_empty());
        apply(&b, &data, "new");
        let before = entries(&b, "p", "w").unwrap().remove(0);
        assert_ne!(before.review, p["review_id"].as_str().unwrap());
        assert!(reconcile(&b, "p", &data, plan["token"].as_str()).is_err());
        let (c, p) = book();
        save(&c, &p, Some(1));
        let signed = offer(&c, "p", "ws").unwrap().0;
        apply(&b, &signed, "merge");
        let row = entries(&b, "p", "w").unwrap().remove(0);
        assert_ne!(before.revision, row.revision);
        assert_eq!(row.progress["signed_count"], 1);
        for bytes in [&data, &signed] {
            let same = reconcile(&b, "p", bytes, None).unwrap().0;
            assert_eq!(same["changes"], 0);
            assert_eq!(same["items"][0]["state"], "same");
        }
        assert_eq!(entries(&b, "p", "w").unwrap()[0].revision, row.revision);
        assert_eq!(
            signers::dispatch(&b, &json!({"action":"list","wallet":"w"})).unwrap()["events"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
    #[test]
    fn complementary_multisig_approvals_are_volatile_and_revalidated_on_resume() {
        let (a, p) = book();
        let rev = save(&a, &p, Some(1));
        let (b, p) = book();
        save(&b, &p, Some(2));
        let incoming = offer(&b, "p", "ws").unwrap().0;
        let ready = apply(&a, &incoming, "complete");
        assert_eq!(
            ready.reconcile(&a, "p", &incoming, None).unwrap().0["changes"],
            0
        );
        let args = json!({"action":"resume","wallet":"w","revision":rev});
        let local = signers::dispatch(&a, &args).unwrap();
        assert_eq!(local["signed_by"].as_array().unwrap().len(), 1);
        let view = ready.resume(&a, &args).unwrap();
        let merged = json!({"proposal":p,"previous":view["psbt"],"signed":view["sync_partial"]});
        assert!(signatures::checked(&a, &merged, false).unwrap().1.is_some());
        assert_eq!(
            entries(&a, "p", "w").unwrap()[0].progress["signed_count"],
            1
        );
        a.execute(
            "UPDATE chain_observer_instances SET state_epoch=state_epoch+1",
            [],
        )
        .unwrap();
        assert!(ready.resume(&a, &args).is_err());
        assert_eq!(offer(&a, "p", "ws").unwrap().1["skipped"], 1);
    }
    #[test]
    fn both_storage_slots_transfer_atomically_and_observed_entries_stay_local() {
        let (a, p) = book();
        save(&a, &p, Some(1));
        let mut second = p.clone();
        second.as_object_mut().unwrap().remove("review_id");
        second["outpoint"] = json!(p["outpoint"].as_str().unwrap().replace(":0", ":1"));
        second["amount_sat"] = json!("30000");
        second["review_id"] = prepare(&a, &second).unwrap()["review_id"].clone();
        save(&a, &second, None);
        let (bytes, offer_view) = offer(&a, "p", "ws").unwrap();
        assert_eq!(offer_view["items"].as_array().unwrap().len(), 2);
        let (b, _) = book();
        let preview = reconcile(&b, "p", &bytes, None).unwrap().0;
        assert_eq!(preview["changes"], 2);
        assert!(entries(&b, "p", "w").unwrap().is_empty());
        assert!(reconcile(&b, "p", &bytes, Some("incorrect")).is_err());
        assert!(entries(&b, "p", "w").unwrap().is_empty());
        reconcile(&b, "p", &bytes, preview["token"].as_str()).unwrap();
        let rows = entries(&b, "p", "w").unwrap();
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0].progress["reserve"], rows[1].progress["reserve"]);
        assert_eq!(reconcile(&b, "p", &bytes, None).unwrap().0["changes"], 0);
        b.execute("UPDATE wallet_utxos SET spent_by='other' WHERE vout=1", [])
            .unwrap();
        assert_eq!(offer(&b, "p", "ws").unwrap().1["skipped"], 1);
        assert_eq!(
            reconcile(&b, "p", &bytes, None).unwrap().0["items"][1]["state"],
            "skip"
        );
    }

    #[test]
    fn bad_approvals_wrong_transactions_and_overlapping_reservations_cannot_write() {
        let (a, p) = book();
        save(&a, &p, Some(1));
        let (data, _) = offer(&a, "p", "ws").unwrap();
        let (b, mut other) = book();
        for k in ["previous", "policy", "txid"] {
            let mut item: Value = serde_json::from_slice(&data[HEADER.len()..]).unwrap();
            item[k] = json!("0".repeat(64));
            let bad = format!("KBQ1\n{item}\n");
            let plan = reconcile(&b, "p", bad.as_bytes(), None).unwrap().0;
            assert_eq!(plan["items"][0]["state"], "skip");
            assert!(reconcile(&b, "p", bad.as_bytes(), plan["token"].as_str()).is_err());
        }
        assert!(entries(&b, "p", "w").unwrap().is_empty());
        let plan = reconcile(&b, "p", &data, None).unwrap().0;
        other.as_object_mut().unwrap().remove("review_id");
        other["amount_sat"] = json!("120000");
        other["review_id"] = prepare(&b, &other).unwrap()["review_id"].clone();
        let rev = save(&b, &other, None);
        assert!(reconcile(&b, "p", &data, plan["token"].as_str()).is_err());
        assert_eq!(
            reconcile(&b, "p", &data, None).unwrap().0["items"][0]["state"],
            "skip"
        );
        assert_eq!(rev, entries(&b, "p", "w").unwrap()[0].revision);
        assert!(reconcile(&b, "p", &[&data[..], &data[HEADER.len()..]].concat(), None).is_err());
    }
}
