//! Private report inputs for Jolt. Never persisted or included in a proof.
//! Reuse the engine's exact types, including decimal strings. The public JSON
//! schema omits some fields and distinguishes timestamp variants by their keys.
//! Postcard needs fixed positions and explicit variant tags for those types.
use super::{figures::Display, request::*};
use crate::{error::ErrorClass, model::Dec};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(remote = "FailedTs")]
struct Failed {
    raw: String,
    error: String,
    error_class: Option<ErrorClass>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Ts")]
enum Timestamp {
    Parsed(ParsedTs),
    Failed(#[serde(with = "Failed")] FailedTs),
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "CutoffInstant")]
enum Cutoff {
    Read(ReadInstant),
    Unread(UnreadInstant),
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Row")]
struct Fields {
    id: String,
    anchor: String,
    asset: String,
    wallet_id: String,
    direction: Direction,
    #[serde(with = "Timestamp")]
    ts: Ts,
    #[serde(with = "Cutoff")]
    cutoff_instant: CutoffInstant,
    amount_msat: u64,
    fee_msat: u64,
    rate: Option<DecimalText>,
    value: Option<DecimalText>,
    coarse: bool,
    kind: String,
    text: Option<String>,
    regime_override: Option<Regime>,
    category_override: Option<String>,
    taxability_off: bool,
    privacy_hop: bool,
    hold: Option<Hold>,
    chain_order: Option<ChainOrder>,
    market_value: Option<Dec>,
    returns: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct PrivateRow(#[serde(with = "Fields")] Row);

#[derive(Serialize, Deserialize)]
struct Ledger {
    // One small tagged policy per book. Retain the engine's strict JSON
    // reader for the variable fields of country-specific rules.
    policy: String,
    config: Config,
    holder: Option<String>,
    wallets: Vec<Wallet>,
    rows: Vec<PrivateRow>,
    intra_pairs: Vec<IntraPair>,
    cross_asset_pairs: Vec<CrossAssetPair>,
}

const INVALID: &str = "invalid private ledger";
const VERSION: u8 = 1;

/// Encode only a complete ledger request. The schema and operation are
/// constants, so the guest can restore them without trusting caller input.
pub fn encode(request: LedgerRequest, display: Option<&Display>) -> Result<Vec<u8>, &'static str> {
    let LedgerRequest {
        schema_version,
        operation,
        policy,
        config,
        holder,
        wallets,
        rows,
        intra_pairs,
        cross_asset_pairs,
    } = request;
    if schema_version != SCHEMA_VERSION || operation != Operation::Ledger {
        return Err(INVALID);
    }
    let ledger = Ledger {
        policy: serde_json::to_string(&policy).map_err(|_| INVALID)?,
        config,
        holder,
        wallets,
        rows: rows.into_iter().map(PrivateRow).collect(),
        intra_pairs,
        cross_asset_pairs,
    };
    postcard::to_allocvec(&(VERSION, ledger, display)).map_err(|_| INVALID)
}

/// Reject unknown input versions, partial fields and unconsumed data.
pub fn decode(bytes: &[u8]) -> Result<(LedgerRequest, Option<Display>), &'static str> {
    let input = bytes.strip_prefix(&[VERSION]).ok_or(INVALID)?;
    let ((ledger, display), rest) =
        postcard::take_from_bytes::<(Ledger, Option<Display>)>(input).map_err(|_| INVALID)?;
    if !rest.is_empty() {
        return Err(INVALID);
    }
    let request = LedgerRequest {
        schema_version: SCHEMA_VERSION,
        operation: Operation::Ledger,
        policy: serde_json::from_str(&ledger.policy).map_err(|_| INVALID)?,
        config: ledger.config,
        holder: ledger.holder,
        wallets: ledger.wallets,
        rows: ledger.rows.into_iter().map(|r| r.0).collect(),
        intra_pairs: ledger.intra_pairs,
        cross_asset_pairs: ledger.cross_asset_pairs,
    };
    Ok((request, display))
}
