//! `reports key-exposure` / `ui.reports.key_exposure`: address reuse and
//! public-key exposure of the book's own Bitcoin addresses. The assessment
//! lives in `kassiber_wallets::key_exposure`; this adapter resolves the book
//! and wallet scope and shapes the table output.
use super::*;
use std::collections::BTreeMap;

fn py(value: &serde_json::Value) -> Result<Value> {
    kassiber_pytext::loads(&value.to_string())
        .map_err(|_| AppError::new("internal_error", "Invalid key-exposure report"))
}

fn wallet_scope(conn: &Connection, profile: &str, wanted: &Value) -> Result<Option<Value>> {
    if !truthy(wanted) {
        return Ok(None);
    }
    let wanted = kassiber_pytext::strip(&py_str(wanted)).to_owned();
    if wanted.is_empty() {
        return Ok(None);
    }
    rows(
        conn,
        "SELECT id, label, kind FROM wallets WHERE profile_id = ? AND (id = ? OR label = ?)
         ORDER BY CASE WHEN id = ? THEN 0 ELSE 1 END, label ASC LIMIT 1",
        [profile, &wanted, &wanted, &wanted],
    )?
    .into_iter()
    .next()
    .map(Some)
    .ok_or_else(|| {
        AppError::new("not_found", "Wallet not found for key-exposure report")
            .with_details(dict([("wallet", s(wanted.as_str()))]))
    })
}

pub(super) fn execute(conn: &Connection, profile: &Value, args: &Value) -> Result<Value> {
    let profile_id = text(profile, "id");
    let wallet = wallet_scope(conn, &profile_id, value(args, "wallet"))?;
    let labels: BTreeMap<String, String> = rows(
        conn,
        "SELECT id, label FROM wallets WHERE profile_id = ?",
        [&profile_id],
    )?
    .iter()
    .map(|row| (text(row, "id"), text(row, "label")))
    .collect();
    let wallet_id = wallet.as_ref().map(|w| text(w, "id"));
    // `--taproot-hidden` (CLI) / `taproot_hidden` (daemon): Keyhole's "Count Taproot keys as
    // exposed" switched off.
    let options = kassiber_wallets::key_exposure::Options {
        taproot_exposed: !truthy(value(args, "taproot_hidden")),
    };
    let report = kassiber_wallets::key_exposure::report(
        conn,
        &profile_id,
        wallet_id.as_deref(),
        &labels,
        options,
    )?;
    let mut payload = py(&report)?;
    kassiber_envelope::set(
        &mut payload,
        "profile",
        dict([
            ("id", value(profile, "id").clone()),
            ("label", value(profile, "label").clone()),
        ]),
    );
    kassiber_envelope::set(
        &mut payload,
        "scope",
        dict([(
            "wallet",
            wallet.map_or(Value::Null, |w| {
                dict([
                    ("id", value(&w, "id").clone()),
                    ("label", value(&w, "label").clone()),
                ])
            }),
        )]),
    );
    Ok(
        if truthy(value(args, "text")) || truthy(value(args, "csv")) {
            table(&payload)
        } else {
            payload
        },
    )
}

/// One row per address for `--format table|csv`.
pub fn table(payload: &Value) -> Value {
    let Value::List(addresses) = value(payload, "addresses") else {
        return Value::List(vec![]);
    };
    Value::List(
        addresses
            .iter()
            .map(|a| {
                let wallets = match value(a, "wallets") {
                    Value::List(items) => items
                        .iter()
                        .map(|w| text(w, "label"))
                        .collect::<Vec<_>>()
                        .join(", "),
                    _ => String::new(),
                };
                let address = value(a, "address");
                dict([
                    ("status", value(a, "status").clone()),
                    (
                        "address",
                        if truthy(address) {
                            address.clone()
                        } else {
                            value(a, "script_pubkey").clone()
                        },
                    ),
                    ("type", value(a, "script_type").clone()),
                    ("exposure", value(a, "exposure").clone()),
                    ("received", value(a, "receive_count").clone()),
                    ("spent", value(a, "spend_count").clone()),
                    ("funded_msat", value(a, "funded_msat").clone()),
                    ("wallets", s(wallets.as_str())),
                    ("public_key", value(a, "public_key").clone()),
                ])
            })
            .collect(),
    )
}
