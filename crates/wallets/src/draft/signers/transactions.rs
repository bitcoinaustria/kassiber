//! The account history lists one payment per txid. The transaction inspector
//! follows an exact local observation, never a displayed wallet name or a
//! matching amount. Reads do not verify or add an event.
use super::*;

// Keep the receipt columns in the same order on the individual, grouped
// and status reads. The opaque evidence tuple never leaves the daemon.
pub(super) const RECEIPT: &str = "e.kind,e.txid,e.names_json,e.recorded_at,e.evidence";

// Both the transaction row and its opened detail must choose the same
// proof. Favor a locally checked witness, then the most complete PSBT.
// A later import of a partial PSBT cannot erase a complete quorum. Rank
// only the events of the requested txids, not all the wallet's approvals.
const BEST: &str = "(SELECT r.id FROM bitcoin_signer_events r
    WHERE r.profile_id=?1 AND r.wallet_id=?2 AND r.policy=?3 AND r.txid=p.txid
      AND r.kind IN ('witness','psbt')
    ORDER BY r.kind='witness' DESC, (SELECT COUNT(*) FROM json_each(r.names_json)) DESC, r.id DESC LIMIT 1)";

// A native SegWit txid does not commit to the witness. Compare the key
// identifiers, unique within this checked policy, across *all* pages. A
// partially signed proposal is consistent when its keys are a subset.
// Prefer a conflict between two witnesses over a proposal difference.
const OTHER_SIGNERS: &str = "CASE WHEN e.kind='witness' AND p.checks>1 THEN
    (SELECT other.kind FROM bitcoin_signer_events other
     WHERE other.profile_id=?1 AND other.wallet_id=?2 AND other.policy=?3 AND other.txid=p.txid
       AND other.kind IN ('witness','psbt') AND other.id!=e.id
       AND EXISTS (SELECT key FROM json_each(other.names_json) EXCEPT SELECT key FROM json_each(e.names_json))
     ORDER BY other.kind='witness' DESC LIMIT 1)
    END";

// Only link to a unique, active outgoing observation. A receipt can predate
// sync or outlive the row. Another account may see the same payment. Keep the
// lookup on the wallet/LOWER(external_id) index and on the visible page.
const OBSERVATION: &str = "(SELECT CASE WHEN COUNT(*)=1 THEN MIN(t.id) END
    FROM transactions t JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
      AND w.workspace_id=t.workspace_id
    WHERE t.wallet_id=?2 AND t.external_id IS NOT NULL AND lower(t.external_id)=p.txid
      AND t.direction='outbound' AND t.asset='BTC' AND t.profile_id=?1
      AND t.external_id_kind='txid' AND t.excluded=0)";

impl Roster {
    pub(super) fn read_receipt(&self, row: &kassiber_store::rusqlite::Row<'_>) -> Result<Value> {
        let source: String = row.get(0).map_err(database_error)?;
        let txid: String = row.get(1).map_err(database_error)?;
        let names: Names = serde_json::from_str(&row.get::<_, String>(2).map_err(database_error)?)
            .map_err(|_| stale())?;
        // Check the snapshot against the tuple written by receipt(). This
        // catches inconsistent records without reading the wallet or asserting
        // that local history is tamper-proof. A PSBT has no witness ID.
        let (payment, witness, keys): (String, Option<String>, Vec<String>) =
            serde_json::from_str(&row.get::<_, String>(4).map_err(database_error)?)
                .map_err(|_| stale())?;
        if names.is_empty()
            || names.len() > self.required
            || !matches!(source.as_str(), "psbt" | "witness")
            || (source == "witness" && names.len() != self.required)
            || (source == "witness") != witness.is_some()
            || payment != txid
            || txid.parse::<bitcoin::Txid>().is_err()
            || keys.iter().ne(names.keys())
            || names.keys().any(|k| !self.names.contains_key(k))
        {
            return Err(stale());
        }
        let mut event = json!({"source":source,"txid":txid,"names":names,
            "time":row.get::<_,String>(3).map_err(database_error)?});
        if let Some(witness) = witness {
            let id = witness.parse::<bitcoin::Wtxid>().map_err(|_| stale())?;
            event["wtxid"] = json!(id.to_string());
        }
        Ok(event)
    }

    pub(super) fn transactions(
        &self,
        conn: &Connection,
        through: i64,
        payment: Option<&str>,
        verified: Option<&str>,
    ) -> Result<Value> {
        let mut result = json!({"wallet":self.wallet,"policy":self.policy,"revision":self.revision,
            "required":self.required,"names":self.names,"events":[],"more":false,"next":null});
        if payment.is_none() {
            result["identity"] = self.identity();
            history::attach(
                conn,
                &self.wallet,
                &self.profile,
                &self.snapshot,
                &mut result,
                None,
            )?;
        }
        if !schema(conn)? {
            return Ok(result);
        }
        // Prefer a witness over a proposal, even when a PSBT is inspected
        // later. The cursor is the most recent receipt ID for each txid.
        let filter = if payment.is_some() {
            " AND txid=?5"
        } else {
            ""
        };
        // A recheck of an already saved witness preserves its original
        // timestamp. Return exactly that receipt, even if another version
        // with the same txid was first seen more recently.
        let selected = if verified.is_some() {
            "(SELECT r.id FROM bitcoin_signer_events r WHERE r.profile_id=?1 AND r.wallet_id=?2
              AND r.policy=?3 AND r.txid=p.txid AND r.kind='witness' AND r.evidence=?6)"
        } else {
            BEST
        };
        let mut stmt = conn
            .prepare_cached(&format!(
                "WITH payments AS MATERIALIZED (
              SELECT txid,MAX(id) AS latest,COUNT(*) AS checks
              FROM bitcoin_signer_events WHERE profile_id=?1 AND wallet_id=?2 AND policy=?3
                AND kind IN ('witness','psbt') AND txid IS NOT NULL{filter}
              GROUP BY txid HAVING MAX(id)<=?4 ORDER BY latest DESC LIMIT 11
             ) SELECT {RECEIPT},p.latest,p.checks,{OBSERVATION},{OTHER_SIGNERS}
               FROM payments p JOIN bitcoin_signer_events e ON e.id={selected} ORDER BY p.latest DESC"
            ))
            .map_err(database_error)?;
        let mut rows = match (payment, verified) {
            (Some(id), Some(check)) => stmt.query(params![
                self.profile,
                self.wallet,
                self.policy,
                through,
                id,
                check
            ]),
            (Some(id), None) => {
                stmt.query(params![self.profile, self.wallet, self.policy, through, id])
            }
            (None, None) => stmt.query(params![self.profile, self.wallet, self.policy, through]),
            (None, Some(_)) => return Err(invalid()),
        }
        .map_err(database_error)?;
        let mut events = vec![];
        while let Some(row) = rows.next().map_err(database_error)? {
            if events.len() == 10 {
                result["next"] = json!(row.get::<_, i64>(5).map_err(database_error)?);
                result["more"] = json!(true);
                break;
            }
            let mut receipt = self.read_receipt(row)?;
            receipt["checks"] = json!(row.get::<_, i64>(6).map_err(database_error)?);
            receipt["row"] = json!(row.get::<_, Option<String>>(7).map_err(database_error)?);
            if let Some(kind) = row.get::<_, Option<String>>(8).map_err(database_error)? {
                receipt["other_signers"] = json!(kind);
            }
            events.push(receipt);
        }
        result["events"] = json!(events);
        Ok(result)
    }

    pub(super) fn verify(&self, conn: &Connection, txid: bitcoin::Txid) -> Result<String> {
        let wallet = setup::synced(
            conn,
            &self.profile,
            &self.wallet,
            &self.network,
            self.instance.as_deref(),
        )
        .map_err(|e| {
            // The account and signer policy still match. A missing/stale
            // observer prevents this check, not reading saved evidence.
            if e.code == "draft_stale" {
                AppError::new(
                    "signature_sync_required",
                    "Sync this account before checking the local Bitcoin witness.",
                )
            } else {
                e
            }
        })?;
        let (witness, signed) = signatures::observed(&wallet, txid, self.required)?;
        self.receipt(conn, &txid.to_string(), Some(&witness), &signed)
    }
}

// One local read per transaction page, with no labels, key identifiers or
// PSBTs in the response. Resolve the real observation IDs in the active book.
pub(super) fn statuses(conn: &Connection, wallet: &str, args: &Value) -> Result<Value> {
    let ids = args["rows"]
        .as_array()
        .filter(|v| (1..=100).contains(&v.len()))
        .ok_or_else(invalid)?;
    let mut unique = BTreeSet::new();
    for id in ids {
        let s = id
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 256)
            .ok_or_else(invalid)?;
        if !unique.insert(s) {
            return Err(invalid());
        }
    }
    kassiber_setup::networks::read_snapshot(conn, || {
        let mut result = json!({"wallet":wallet,"rows":{}});
        if !schema(conn)? {
            return Ok(result);
        }
        let roster = Roster::load(conn, wallet)?;
        let mut stmt=conn.prepare_cached(&format!(
            "WITH selected AS MATERIALIZED (
               SELECT t.id, lower(t.external_id) AS txid FROM transactions t
               JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id AND w.workspace_id=t.workspace_id
               WHERE t.id IN (SELECT value FROM json_each(?4)) AND t.profile_id=?1 AND t.wallet_id=?2
                 AND t.asset='BTC' AND t.direction='outbound' AND t.external_id_kind='txid'
                 AND length(t.external_id)=64 AND length(CAST(t.external_id AS BLOB))=64
                 AND t.external_id NOT GLOB '*[^a-fA-F0-9]*'
             ) SELECT {RECEIPT},p.id FROM selected p JOIN bitcoin_signer_events e ON e.id={BEST}"
        )).map_err(database_error)?;
        let mut rows = stmt
            .query(params![
                roster.profile,
                wallet,
                roster.policy,
                args["rows"].to_string()
            ])
            .map_err(database_error)?;
        while let Some(row) = rows.next().map_err(database_error)? {
            let id: String = row.get(5).map_err(database_error)?;
            let receipt = roster.read_receipt(row)?;
            let count = receipt["names"].as_object().ok_or_else(stale)?.len();
            result["rows"][id] = json!({"txid":receipt["txid"],
                "source":receipt["source"],"verified":count,"required":roster.required});
        }
        Ok(result)
    })
}

fn details(conn: &Connection, args: &Value, verify: bool) -> Result<Value> {
    let row = args["row"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    let txid = args["txid"]
        .as_str()
        .and_then(|v| v.parse::<bitcoin::Txid>().ok())
        .ok_or_else(invalid)?;
    let context = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&context, "profile_id").ok_or_else(stale)?);
    let workspace = py_str(get(&context, "workspace_id").ok_or_else(stale)?);
    let account: Option<String>=conn.query_row(
        "SELECT t.wallet_id FROM transactions t JOIN wallets w ON w.id=t.wallet_id AND w.profile_id=t.profile_id
         AND w.workspace_id=t.workspace_id WHERE t.id=?1 AND t.profile_id=?2 AND t.workspace_id=?3
         AND t.asset='BTC' AND t.direction='outbound' AND t.external_id_kind='txid'
         AND lower(t.external_id)=?4 AND w.kind='descriptor'",
        params![row,profile,workspace,txid.to_string()],|r|r.get(0)
    ).optional().map_err(database_error)?;
    let unavailable = || {
        if verify {
            Err(stale())
        } else {
            Ok(json!({"supported":false}))
        }
    };
    let Some(wallet) = account else {
        return unavailable();
    };
    let roster = match Roster::load(conn, &wallet) {
        Ok(roster) => roster,
        Err(e)
            if matches!(
                e.code.as_str(),
                "draft_unsupported" | "draft_stale" | "book_network_mismatch"
            ) =>
        {
            return unavailable()
        }
        Err(e) => return Err(e),
    };
    let through = match args.get("through") {
        Some(n) => n.as_i64().filter(|n| *n > 0).ok_or_else(invalid)?,
        None => i64::MAX,
    };
    let verified = if verify {
        if args["policy"] != roster.policy || args["wallet"] != wallet {
            return Err(stale());
        }
        Some(roster.verify(conn, txid)?)
    } else {
        None
    };
    let txid = txid.to_string();
    let mut page = roster.page(conn, through, None, Some(&txid))?;
    // The strongest locally known proof can be older than a full page of
    // proposals. Do not lose that distinction when the history is collapsed.
    if page["events"]
        .as_array()
        .is_some_and(|events| !events.is_empty())
    {
        let summary = roster.transactions(conn, i64::MAX, Some(&txid), verified.as_deref())?;
        let representative = &summary["events"][0];
        if representative["txid"] != txid {
            return Err(stale());
        }
        page["checks"] = representative["checks"].clone();
        page["representative"] = representative.clone();
    }
    // Only receipt snapshots belong to the transaction. Current signer names
    // are for the wallet's separate roster editor.
    let map = page.as_object_mut().ok_or_else(stale)?;
    map.remove("names");
    map.remove("revision");
    // Keep the full quorum visible without disclosing any uninvolved keys.
    page["total"] = json!(roster.names.len());
    page["row"] = json!(row);
    page["txid"] = json!(txid.to_string());
    page["supported"] = json!(true);
    Ok(page)
}

pub(super) fn inspect(conn: &Connection, args: &Value, verify: bool) -> Result<Value> {
    if args.as_object().ok_or_else(invalid)?.keys().any(|k| {
        !matches!(k.as_str(), "action" | "row" | "txid")
            && !(verify && matches!(k.as_str(), "wallet" | "policy"))
            && !(!verify && k == "through")
    }) {
        return Err(invalid());
    }
    if verify {
        let tx = kassiber_store::write_transaction(conn).map_err(database_error)?;
        let result = details(&tx, args, true)?;
        tx.commit().map_err(database_error)?;
        Ok(result)
    } else {
        kassiber_setup::networks::read_snapshot(conn, || details(conn, args, false))
    }
}
