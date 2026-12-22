//! `exchange_movement_unclassified`: a balance change the exchange reports
//! without saying what it was (Kraken's bare `transfer`, a Futures move). The
//! importer stores it as [`KIND`] so the rest of the history syncs, and
//! journals hold it, blocking reports, until the owner records what it was
//! (`kind_override`), a custody review covers it, or it is excluded. The sign
//! alone never decides: booking a move between own accounts as a disposal
//! and an income would invent a gain.
use super::*;

/// The stored kind. It is none of custody's movement kinds, so no rule links
/// such a row by amount and time before the owner classified it. Neither it
/// nor [`REASON`] says "transfer": the desktop reads that word as a settled
/// move and would offer no classification.
pub use kassiber_store::semantics::UNCLASSIFIED_MOVEMENT_KIND as KIND;
/// The quarantine reason journals store.
pub const REASON: &str = "exchange_movement_unclassified";

/// A provider subtype safe to show: a short lowercase word.
fn shown(raw: &str) -> Option<String> {
    let raw: Json = serde_json::from_str(raw).ok()?;
    let subtype = raw["subtype"].as_str()?.trim();
    ((1..=40).contains(&subtype.len())
        && subtype
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
    .then(|| subtype.to_owned())
}

/// One quarantine per active unclassified row of `profile`.
pub fn quarantines(conn: &Connection, profile: &str) -> Result<Vec<Py>, AppError> {
    let mut statement = conn
        .prepare(
            "SELECT t.id,t.workspace_id,coalesce(w.kind,''),coalesce(t.raw_json,'')
             FROM transactions t LEFT JOIN wallets w ON w.id=t.wallet_id
             WHERE t.profile_id=?1 AND t.excluded=0 AND t.kind=?2
               AND trim(coalesce(t.kind_override,''))=''
               AND NOT EXISTS(SELECT 1 FROM custody_component_transaction_memberships m
                 JOIN custody_components c ON c.id=m.component_id
                 WHERE m.profile_id=t.profile_id AND m.transaction_id=t.id AND c.state='active')
             ORDER BY t.occurred_at,t.id",
        )
        .map_err(database_error)?;
    let rows = statement
        .query_map([profile, KIND], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(database_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(database_error)?;
    let text = |v: &str| Py::Str(v.into());
    Ok(rows
        .into_iter()
        .map(|(id, workspace, provider, raw)| {
            let mut detail = vec![
                ("provider", text(&provider)),
                ("resolution", text("Record what this was with `metadata records kind set`, link it to its other side if it moved between your own accounts, or exclude it.")),
            ];
            if let Some(subtype) = shown(&raw) {
                detail.push(("subtype", text(&subtype)));
            }
            let detail = kassiber_pyjson::dumps(
                &dict(detail),
                &kassiber_pyjson::Options::new().sort_keys(true),
            )
            .expect("plain JSON");
            dict(vec![
                ("transaction_id", text(&id)),
                ("workspace_id", text(&workspace)),
                ("profile_id", text(profile)),
                ("reason", text(REASON)),
                ("detail_json", text(&detail)),
            ])
        })
        .collect())
}
