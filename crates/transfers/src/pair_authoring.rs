//! Pair authoring is reviewed custody, never an ownership inference.
use super::*;
use super::{component_store as store, pair_spec as spec, review_operations::MAX_EXACT_PAIRS};
use kassiber_custody::{codec, components::review};
use kassiber_envelope::{set, truthy};
use kassiber_pydecimal::{Context, Rounding};
use kassiber_store::rusqlite::params;
use sql::{atomic, error};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const KINDS: &[&str] = &[
    "manual",
    "coinjoin",
    "whirlpool",
    "chain-swap",
    "peg-in",
    "peg-out",
    "reverse-submarine-swap",
    "submarine-swap",
    "swap-refund",
];
pub(crate) const POLICIES: &[&str] = &["carrying-value", "taxable"];
/// What a pair review may book a same-asset pair's principal shortfall as,
/// instead of a reviewed suspense: network fees the owner attests (a channel
/// close or sweep the source row does not state).
pub const RESIDUALS: &[&str] = &["network_fee"];
const PUBLIC: &[&str] = &[
    "id",
    "component_id",
    "workspace_id",
    "profile_id",
    "out_transaction_id",
    "in_transaction_id",
    "kind",
    "policy",
    "notes",
    "swap_fee_msat",
    "swap_fee_kind",
    "confidence_at_pair",
    "pair_source",
    "out_amount",
    "deleted_at",
    "created_at",
];
fn present<'a>(args: &'a Value, key: &str) -> Option<&'a Value> {
    get(args, key).filter(|v| !matches!(v, Value::Null))
}
fn validate_choice(v: &Value, field: &str, choices: &[&str]) -> Result<()> {
    if !choices.iter().any(|s| v == &kassiber_envelope::s(*s)) {
        return Err(AppError::new(
            "validation",
            format!(
                "Unsupported {field} '{}'. Supported: {}",
                py_str(v),
                choices.join(", ")
            ),
        ));
    }
    Ok(())
}
pub(super) fn resolve(
    c: &Connection,
    scope: &Scope<'_>,
    reference: &Value,
    direction: &str,
) -> Result<Value> {
    let found = kassiber_transactions::lookup::resolve_transaction(
        c,
        scope.profile_id,
        reference,
        Some(direction),
    )?;
    tx(c, &text(&found, "id"))
}
fn tx(c: &Connection, id: &str) -> Result<Value> {
    rows(c,"SELECT t.*,w.kind AS wallet_kind,w.config_json FROM transactions t JOIN wallets w ON w.id=t.wallet_id WHERE t.id=?",[id])?.into_iter().next().ok_or_else(||AppError::new("not_found","Custody review boundary was not found"))
}
pub(super) fn boundary(c: &Connection, base: &Value) -> Result<Value> {
    let mut row = base.clone();
    for side in ["out", "in"] {
        if matches!(value(base, &format!("{side}_transaction_id")), Value::Null) {
            continue;
        }
        let t = tx(c, &text(base, &format!("{side}_transaction_id")))?;
        for (dest, src) in [
            ("asset", "asset"),
            ("tx_amount", "amount"),
            ("fee", "fee"),
            ("amount_includes_fee", "amount_includes_fee"),
            ("direction", "direction"),
            ("occurred_at", "occurred_at"),
            ("raw_json", "raw_json"),
            ("wallet_id", "wallet_id"),
            ("wallet_kind", "wallet_kind"),
            ("wallet_config_json", "config_json"),
        ] {
            set(&mut row, &format!("{side}_{dest}"), value(&t, src));
        }
        if side == "out" {
            set(&mut row, "out_external_id", value(&t, "external_id"));
        }
    }
    Ok(row)
}
fn network(out: &Value, inbound: &Value, policy: &str) -> Result<()> {
    if policy != "carrying-value" {
        return Ok(());
    }
    let (od, ov) = review::network_domain_evidence(&codec::to_json(out));
    let (id, iv) = review::network_domain_evidence(&codec::to_json(inbound));
    if !ov || !iv {
        return Err(AppError::new("transfer_network_mismatch","A carrying-value pair has contradictory Bitcoin network metadata.").with_hint("Correct the wallet/transaction chain and network metadata before pairing; conflicting observations cannot carry basis.").with_details(dict([("out_transaction_id",value(out,"id")),("in_transaction_id",value(inbound,"id")),("out_network_valid",Value::Bool(ov)),("in_network_valid",Value::Bool(iv))])));
    }
    if let (Some(od), Some(id)) = (od, id) {
        if od != id {
            return Err(AppError::new("transfer_network_mismatch",format!("A carrying-value pair cannot cross Bitcoin network boundaries ({od} -> {id}).")).with_hint("Correct the wallet/transaction network metadata or leave these transactions unpaired; mainnet, testnet, signet, and regtest are distinct physical value domains.").with_details(dict([("out_transaction_id",value(out,"id")),("in_transaction_id",value(inbound,"id")),("out_network_domain",s(od)),("in_network_domain",s(id))])));
        }
    }
    Ok(())
}
fn policy(c: &Connection, scope: &Scope<'_>, out: &str, inbound: &str, policy: &str) -> Result<()> {
    let same = kassiber_pytext::upper(out) == kassiber_pytext::upper(inbound);
    if same && policy == "taxable" {
        return Err(AppError::new("validation",format!("Same-asset taxable pairs are not supported yet (asset={out}). Leave the legs unpaired to keep normal SELL + BUY treatment, or use --policy carrying-value for a self-transfer.")).with_hint("Re-run with --policy carrying-value, or omit the pair entirely to preserve taxable SELL + BUY behavior."));
    }
    if !same && policy == "carrying-value" {
        let profile = rows(c, "SELECT * FROM profiles WHERE id=?", [scope.profile_id])?.remove(0);
        let country =
            kassiber_pytext::lower(kassiber_pytext::strip(&text(&profile, "tax_country")));
        let rail = |asset: &str| kassiber_pytext::upper(kassiber_pytext::strip(asset));
        let pair = BTreeSet::from([rail(out), rail(inbound)]);
        if !kassiber_tax_countries::cross_asset_carry(&country)
            && pair != BTreeSet::from(["BTC".into(), "LBTC".into()])
        {
            return Err(AppError::new("validation",format!("Cross-asset carrying-value pairs are only supported for Austrian profiles or BTC/LBTC rail swaps right now (out={out}, in={inbound}). Use --policy taxable for other cross-asset swaps.")).with_hint("Re-run with --policy taxable, or pair only BTC/LBTC rail changes as carrying-value outside Austrian profiles."));
        }
    }
    Ok(())
}
/// Which ways a pair of these two transactions may be recorded, from the
/// checks `create` runs before it writes: the desktop asks before it offers
/// an answer the book would refuse. A read; it decides and stores nothing,
/// and a pair is still planned and validated in full when it is made.
pub(super) fn options(c: &Connection, scope: &Scope<'_>, args: &Value) -> Result<Value> {
    let out = resolve(c, scope, &value(args, "tx_out"), "outbound")?;
    let inbound = resolve(c, scope, &value(args, "tx_in"), "inbound")?;
    let same = kassiber_pytext::upper(&text(&out, "asset"))
        == kassiber_pytext::upper(&text(&inbound, "asset"));
    let mut policies = Vec::new();
    for name in POLICIES {
        // Why a policy is refused, as a stable word next to the core's own text.
        let refusal = match network(&out, &inbound, name) {
            Err(error) => Some(("network_mismatch", error.message)),
            Ok(()) => policy(
                c,
                scope,
                &text(&out, "asset"),
                &text(&inbound, "asset"),
                name,
            )
            .err()
            .map(|error| {
                (
                    if same { "same_asset" } else { "cross_asset" },
                    error.message,
                )
            }),
        };
        policies.push(dict([
            ("policy", s(*name)),
            ("allowed", Value::Bool(refusal.is_none())),
            (
                "reason",
                refusal
                    .as_ref()
                    .map_or(Value::Null, |(reason, _)| s(*reason)),
            ),
            (
                "message",
                refusal.map_or(Value::Null, |(_, message)| s(message)),
            ),
        ]));
    }
    // What `residual` `network_fee` would attest for this pair on its own:
    // the debit's principal beyond the whole receipt, when there is one.
    let shortfall = spec::row_principal(&out)? - spec::row_principal(&inbound)?;
    let attestable = if same && shortfall > 0 {
        spec::num(shortfall)
    } else {
        Value::Null
    };
    Ok(dict([
        ("out_transaction_id", value(&out, "id")),
        ("in_transaction_id", value(&inbound, "id")),
        ("policies", Value::List(policies)),
        ("asset", value(&out, "asset")),
        ("attestable_network_fee_msat", attestable),
    ]))
}
pub(super) fn active_refs(c: &Connection, scope: &Scope<'_>) -> Result<Vec<Value>> {
    let mut refs=rows(c,"SELECT term.legacy_source_id AS id,term.component_id,term.term_kind,COALESCE(source.anchor_transaction_id,source.transaction_id) AS out_transaction_id,CASE WHEN term.term_kind='transaction_pair' THEN COALESCE(target.anchor_transaction_id,target.transaction_id) ELSE NULL END AS in_transaction_id,term.review_kind AS kind,term.tax_policy AS policy,term.review_source AS pair_source FROM custody_component_economic_terms term JOIN custody_component_legs source ON source.id=term.source_leg_id JOIN custody_component_legs target ON target.id=term.target_leg_id WHERE term.profile_id=? AND term.component_id IN (SELECT DISTINCT component_id FROM custody_component_transaction_memberships WHERE profile_id=?) ORDER BY term.created_at,term.component_id,term.ordinal",[scope.profile_id,scope.profile_id])?;
    let claimed: BTreeSet<_> = refs
        .iter()
        .flat_map(|r| [text(r, "out_transaction_id"), text(r, "in_transaction_id")])
        .collect();
    for leg in rows(c,"SELECT component_id,role,COALESCE(transaction_id,anchor_transaction_id) AS transaction_id FROM custody_component_legs WHERE profile_id=? AND component_id IN (SELECT DISTINCT component_id FROM custody_component_transaction_memberships WHERE profile_id=?) AND COALESCE(transaction_id,anchor_transaction_id) IS NOT NULL ORDER BY component_id,ordinal,id",[scope.profile_id,scope.profile_id])? {
        if !claimed.contains(&text(&leg,"transaction_id")) {
            let outbound=text(&leg,"role")=="source";
            refs.push(dict([("id",value(&leg,"component_id")),("component_id",value(&leg,"component_id")),("out_transaction_id",if outbound{value(&leg,"transaction_id")}else{Value::Null}),("in_transaction_id",if outbound{Value::Null}else{value(&leg,"transaction_id")}),("kind",s("custody-component")),("policy",Value::Null),("term_kind",s("custody_component"))]));
        }
    }
    let anchors = format!(
        "SELECT id,asset FROM transactions WHERE id IN ({})",
        store::ANCHORS
    );
    let assets: BTreeMap<_, _> = rows(c, &anchors, [scope.profile_id])?
        .iter()
        .map(|t| (text(t, "id"), value(t, "asset")))
        .collect();
    for r in &mut refs {
        for side in ["out", "in"] {
            let asset = assets.get(&text(r, &format!("{side}_transaction_id")));
            set(
                r,
                &format!("{side}_asset"),
                asset.cloned().unwrap_or(Value::Null),
            );
        }
    }
    Ok(refs)
}
/// Whether a pair lets its transactions take further pairs: only a same-asset
/// manual, coinjoin or whirlpool link at carrying value does.
pub(super) fn reusable(r: &Value) -> bool {
    kassiber_pytext::upper(&text(r, "out_asset")) == kassiber_pytext::upper(&text(r, "in_asset"))
        && text(r, "policy") == "carrying-value"
        && ["manual", "coinjoin", "whirlpool"].contains(&text(r, "kind").as_str())
        // A channel close takes both of its rows whole, with or without a fee.
        && text(r, "pair_source") != CLOSE_SOURCE
}

/// The `pair_source` of a pair the `channel_close` intent authored.
pub(super) const CLOSE_SOURCE: &str = "channel_close";
fn reuse(refs: &[Value], row: &Value, exclude: Option<&str>) -> Result<()> {
    for r in refs {
        if text(r, "term_kind") != "transaction_pair"
            || exclude.is_some_and(|id| text(r, "id") == id)
            || (value(r, "out_transaction_id") != value(row, "out_transaction_id")
                && value(r, "in_transaction_id") != value(row, "in_transaction_id"))
        {
            continue;
        }
        if !(reusable(r) && reusable(row)) {
            let leg = if value(r, "out_transaction_id") == value(row, "out_transaction_id") {
                "--tx-out"
            } else {
                "--tx-in"
            };
            let id = text(r, "id");
            return Err(AppError::new("conflict",format!("{leg} already belongs to active pair id={id}. Only same-asset manual, coinjoin, or whirlpool carrying-value links may reuse a transaction leg; cross-asset and layer-transition pairs must remain one-to-one.")).with_hint(format!("Unpair `{id}` first, or use a same-asset privacy/manual pair kind.")));
        }
    }
    Ok(())
}
fn fee(out: &Value, inbound: &Value, kind: &str, amount: &Value) -> (Value, Value) {
    if value(out, "asset") == value(inbound, "asset")
        && ["manual", "coinjoin", "whirlpool"].contains(&kind)
    {
        return (Value::Null, Value::Null);
    }
    let split = !matches!(amount, Value::Null);
    let total_out = if split {
        spec::n(amount)
    } else {
        kassiber_pydecimal::RowAmounts::from_row(
            "outbound",
            spec::n(&value(out, "amount")),
            spec::n(&value(out, "fee")).max(0),
            truthy(&value(out, "amount_includes_fee")),
        )
        .wallet_movement
    };
    (
        spec::num(total_out - spec::n(&value(inbound, "amount"))),
        s("combined"),
    )
}
pub(super) fn amount(v: &Value) -> Result<Value> {
    let decimal = kassiber_pydecimal::finite_price(&py_str(v))
        .map_err(|e| AppError::new("validation", e.message("--out-amount")))?;
    if decimal.signum() != std::cmp::Ordering::Greater {
        return Err(AppError::new("validation", "--out-amount must be positive"));
    }
    let scaled = decimal
        .mul(
            &"100000000000".parse().unwrap(),
            &Context::new(32, Rounding::HalfEven),
        )
        .map_err(|_| AppError::new("internal_error", "[<class 'decimal.Overflow'>]"))?;
    let rounded = scaled
        .to_fixed_places(0, Rounding::HalfUp)
        .map_err(|_| AppError::new("internal_error", "decimal conversion failed"))?;
    Ok(Value::Int(rounded.parse().map_err(|_| {
        AppError::new("internal_error", "decimal conversion failed")
    })?))
}
pub(super) fn finish_residual(c: &Connection, row: &Value, plan: &mut Value) -> Result<()> {
    let reviewed = spec::n(&value(&store::list(plan, "legs")[0], "amount_msat"));
    if !spec::native_residual(c, plan, row, reviewed)? {
        spec::append_residual(plan, row, reviewed, None)?;
    }
    Ok(())
}

pub(super) fn execute(
    c: &Connection,
    scope: &Scope<'_>,
    operation: &str,
    args: &Value,
    sources: &dyn Sources,
) -> Result<Value> {
    atomic(c, || match operation {
        "transfers.pair" => create(c, scope, args, sources, false, false),
        "transfers.update" => update(c, scope, args, sources),
        _ => delete(c, scope, args, sources),
    })
}
/// Authors the pair an import found for a swap its provider reported as one
/// trade: `pair_source` `provider`, which no caller of `transfers.pair` may
/// set.
pub(super) fn create_provider_swap(
    c: &Connection,
    scope: &Scope<'_>,
    args: &Value,
    sources: &dyn Sources,
) -> Result<Value> {
    atomic(c, || create(c, scope, args, sources, true, false))
}

/// Authors the pair of a `channel_close` intent (`pair_source`
/// `channel_close`, which no caller of `transfers.pair` may set): a pair that
/// shares no leg with another, ever.
pub(super) fn create_channel_close(
    c: &Connection,
    scope: &Scope<'_>,
    args: &Value,
    sources: &dyn Sources,
) -> Result<Value> {
    atomic(c, || create(c, scope, args, sources, false, true))
}

/// Links pairs that share no transaction in one step.
pub(super) fn create_batch(
    c: &Connection,
    scope: &Scope<'_>,
    batch: &[Value],
    sources: &dyn Sources,
) -> Result<Vec<Value>> {
    atomic(c, || {
        let composed = batch
            .iter()
            .map(|args| compose(c, scope, args, sources, false, false))
            .collect::<Result<Vec<_>>>()?;
        let (pairs, drafts) = composed.into_iter().unzip();
        store::confirm(c, scope, drafts)?;
        Ok(pairs)
    })
}

fn create(
    c: &Connection,
    scope: &Scope<'_>,
    args: &Value,
    sources: &dyn Sources,
    provider_swap: bool,
    channel_close: bool,
) -> Result<Value> {
    let (pair, draft) = compose(c, scope, args, sources, provider_swap, channel_close)?;
    store::confirm(c, scope, vec![draft])?;
    store::invalidate(c, scope.profile_id)?;
    Ok(pair)
}

/// A checked pair with its component, drafted but not active yet.
fn compose(
    c: &Connection,
    scope: &Scope<'_>,
    args: &Value,
    sources: &dyn Sources,
    provider_swap: bool,
    channel_close: bool,
) -> Result<(Value, store::Draft)> {
    let out = resolve(c, scope, &value(args, "tx_out"), "outbound")?;
    let inbound = resolve(c, scope, &value(args, "tx_in"), "inbound")?;
    let kind = present(args, "kind")
        .cloned()
        .unwrap_or_else(|| s("manual"));
    validate_choice(&kind, "pair kind", KINDS)?;
    let mut chosen = value(args, "policy");
    if !matches!(chosen, Value::Null) {
        validate_choice(&chosen, "pair policy", POLICIES)?;
    }
    let residual = residual_choice(args)?;
    expected_needs_residual(args, residual.as_deref())?;
    let source = present(args, "pair_source")
        .cloned()
        .unwrap_or_else(|| s("manual"));
    // `provider` is set only by an import pairing the two legs of a swap the
    // provider reported as one trade (docs/plan/24-crypto-assets.md), through
    // `pair_provider_swap`; it is not a user choice.
    if !(provider_swap && source == s("provider")) && !(channel_close && source == s(CLOSE_SOURCE))
    {
        validate_choice(
            &source,
            "pair_source",
            &["manual", "bulk_exact", "bulk_selected", "rule_auto"],
        )?;
    }
    if value(&out, "id") == value(&inbound, "id") {
        return Err(AppError::new(
            "validation",
            "--tx-out and --tx-in must reference different transactions",
        ));
    }
    if matches!(chosen, Value::Null) {
        chosen = s(super::rules::recommended_policy(
            c,
            scope,
            &dict([
                ("out_asset", value(&out, "asset")),
                ("in_asset", value(&inbound, "asset")),
            ]),
        )?);
    }
    let policy_text = py_str(&chosen);
    if residual.is_some() {
        residual_owner_only(args, provider_swap)?;
        residual_policy(
            &policy_text,
            [&value(&out, "asset"), &value(&inbound, "asset")],
            value(&out, "id"),
            value(&inbound, "id"),
        )?;
    }
    network(&out, &inbound, &policy_text)?;
    policy(
        c,
        scope,
        &text(&out, "asset"),
        &text(&inbound, "asset"),
        &policy_text,
    )?;
    let mut portion = Value::Null;
    if let Some(raw) = present(args, "out_amount") {
        if value(&out, "asset") == value(&inbound, "asset") {
            return Err(AppError::new("validation","--out-amount only applies to cross-asset swap pairs: it is the portion of the outbound that was swapped, with the remainder treated as a same-asset self-transfer."));
        }
        portion = amount(raw)?;
        let full = spec::principal(&out);
        if let Value::Int(p) = &portion {
            if p > &full.into() {
                if p.to_string().len() > 4300 {
                    return Err(AppError::new("internal_error","Exceeds the limit (4300 digits) for integer string conversion; use sys.set_int_max_str_digits() to increase the limit"));
                }
                return Err(AppError::new(
                    "validation",
                    format!("--out-amount exceeds the outbound amount ({p} > {full} msat)."),
                ));
            }
        }
    }
    let refs = active_refs(c, scope)?;
    if let Some(old) = refs.iter().find(|r| {
        text(r, "term_kind") == "transaction_pair"
            && value(r, "out_transaction_id") == value(&out, "id")
            && value(r, "in_transaction_id") == value(&inbound, "id")
    }) {
        let id = text(old, "id");
        return Err(AppError::new("conflict",format!("Those transactions are already paired (pair id={id}). Run `kassiber transfers unpair --pair-id {id}` first.")));
    }
    if let Some(old) = refs.iter().find(|r| {
        text(r, "term_kind") != "transaction_pair"
            && [
                value(r, "out_transaction_id"),
                value(r, "in_transaction_id"),
            ]
            .iter()
            .any(|id| id == &value(&out, "id") || id == &value(&inbound, "id"))
    }) {
        if text(old, "term_kind") == "direct_swap_payout" {
            let id = text(old, "id");
            return Err(AppError::new("conflict",format!("One of the transactions already has an active direct swap payout (id={id}). Delete that payout review before pairing.")).with_hint(format!("Run `kassiber transfers payouts delete --payout-id {id}` first.")));
        }
        return Err(AppError::new(
            "conflict",
            format!(
                "One of the transactions belongs to active custody component {}.",
                text(old, "component_id")
            ),
        )
        .with_hint("Reopen or supersede that custody review before creating a pair.")
        .with_details(dict([("component_id", value(old, "component_id"))])));
    }
    let mut row = dict([
        ("out_transaction_id", value(&out, "id")),
        ("in_transaction_id", value(&inbound, "id")),
        ("kind", kind.clone()),
        ("policy", chosen),
        ("out_asset", value(&out, "asset")),
        ("in_asset", value(&inbound, "asset")),
    ]);
    reuse(&refs, &row, None)?;
    let (fee, fee_kind) = fee(&out, &inbound, &py_str(&kind), &portion);
    for (key, v) in [
        ("id", s(sources.uuid(c)?)),
        ("workspace_id", s(scope.workspace_id)),
        ("profile_id", s(scope.profile_id)),
        ("notes", value(args, "notes")),
        ("swap_fee_msat", fee),
        ("swap_fee_kind", fee_kind),
        ("confidence_at_pair", value(args, "confidence_at_pair")),
        ("pair_source", source),
        ("out_amount", portion),
        ("deleted_at", Value::Null),
        ("created_at", s(sources.now(c)?)),
    ] {
        set(&mut row, key, v);
    }
    let mut row = boundary(c, &row)?;
    let related: Vec<_> = records::pair_records(c, scope, false)?
        .into_iter()
        .filter(|r| {
            value(r, "out_transaction_id") == value(&row, "out_transaction_id")
                || value(r, "in_transaction_id") == value(&row, "in_transaction_id")
        })
        .collect();
    if let Some(fixed) = related.iter().find(|r| spec::fixed_fee(r)) {
        return Err(fixed_fee_error(fixed));
    }
    if residual.is_some() {
        if let Some(other) = related.first() {
            return Err(residual_grouped(&text(other, "id")));
        }
        attest_residual(&mut row, present(args, "expected_network_fee_msat"))?;
    }
    let mut plan = if related.is_empty() {
        let mut plan = spec::group(std::slice::from_ref(&row), false)?;
        finish_residual(c, &row, &mut plan)?;
        check_attested(&row, &plan)?;
        plan
    } else {
        let ids: BTreeSet<_> = related.iter().map(|r| text(r, "component_id")).collect();
        if ids.len() != 1 || ids.contains("") {
            return Err(AppError::new(
                "custody_component_membership_conflict",
                "Connected reviewed pair terms do not have one active component",
            ));
        }
        let active = rows(
            c,
            "SELECT lineage_id FROM custody_components WHERE id=?",
            [ids.first().unwrap()],
        )?
        .remove(0);
        let mut group = related
            .iter()
            .map(|r| boundary(c, r))
            .collect::<Result<Vec<_>>>()?;
        group.push(row.clone());
        let mut plan = spec::group(&group, true)?;
        set(&mut plan, "lineage_id", value(&active, "lineage_id"));
        plan
    };
    let draft = store::draft(c, scope, &row, &mut plan, &text_source(args), None)?;
    let mut out = project(&row, PUBLIC);
    set(&mut out, "component_id", s(&draft.id));
    Ok((out, draft))
}
fn text_source(args: &Value) -> String {
    present(args, "authored_source")
        .map(py_str)
        .unwrap_or_else(|| "cli".into())
}
fn update(c: &Connection, scope: &Scope<'_>, args: &Value, sources: &dyn Sources) -> Result<Value> {
    let id = text(args, "pair_id");
    let current = records::pair_records(c, scope, false)?;
    let old = current
        .iter()
        .find(|r| text(r, "id") == id)
        .ok_or_else(|| AppError::new("not_found", format!("Pair '{id}' not found")))?;
    let residual = residual_choice(args)?;
    expected_needs_residual(args, residual.as_deref())?;
    if residual.is_some()
        && kassiber_pytext::strip(&present(args, "notes").map(py_str).unwrap_or_default())
            .is_empty()
    {
        return Err(reason_required());
    }
    let mut revised = old.clone();
    for key in ["kind", "policy"] {
        if let Some(v) = present(args, key) {
            set(&mut revised, key, v.clone());
        }
    }
    validate_choice(&value(&revised, "kind"), "pair kind", KINDS)?;
    validate_choice(&value(&revised, "policy"), "pair policy", POLICIES)?;
    if residual.is_some() {
        residual_owner_only(args, false)?;
        residual_policy(
            &text(&revised, "policy"),
            [&value(old, "out_asset"), &value(old, "in_asset")],
            value(old, "out_transaction_id"),
            value(old, "in_transaction_id"),
        )?;
    }
    policy(
        c,
        scope,
        &text(old, "out_asset"),
        &text(old, "in_asset"),
        &text(&revised, "policy"),
    )?;
    let out = tx(c, &text(old, "out_transaction_id"))?;
    let inbound = tx(c, &text(old, "in_transaction_id"))?;
    network(&out, &inbound, &text(&revised, "policy"))?;
    reuse(&active_refs(c, scope)?, &revised, Some(&id))?;
    if let Some(notes) = get(args, "notes") {
        set(&mut revised, "notes", notes.clone());
    }
    if residual.is_none()
        && ["kind", "policy", "notes"]
            .iter()
            .all(|k| value(old, k) == value(&revised, k))
    {
        return Ok(project(old, PUBLIC));
    }
    if spec::fixed_fee(old) {
        return Err(fixed_fee_error(old));
    }
    if value(old, "kind") != value(&revised, "kind") {
        let portion = if value(old, "out_asset") != value(old, "in_asset") {
            value(old, "out_amount")
        } else {
            Value::Null
        };
        let (fee, kind) = fee(&out, &inbound, &text(&revised, "kind"), &portion);
        set(&mut revised, "swap_fee_msat", fee);
        set(&mut revised, "swap_fee_kind", kind);
    }
    set(&mut revised, "created_at", s(sources.now(c)?));
    let mut row = boundary(c, &revised)?;
    if residual.is_some() {
        if let Some(other) = current
            .iter()
            .find(|r| value(r, "component_id") == value(old, "component_id") && text(r, "id") != id)
        {
            return Err(residual_grouped(&text(other, "id")));
        }
        attest_residual(&mut row, present(args, "expected_network_fee_msat"))?;
    }
    let group = current
        .iter()
        .filter(|r| value(r, "component_id") == value(old, "component_id"))
        .map(|r| {
            if text(r, "id") == id {
                Ok(row.clone())
            } else {
                boundary(c, r)
            }
        })
        .collect::<Result<Vec<_>>>()?;
    let mut plan = spec::group(&group, group.len() > 1)?;
    if group.len() == 1 {
        finish_residual(c, &row, &mut plan)?;
        check_attested(&row, &plan)?;
    }
    let active = rows(
        c,
        "SELECT lineage_id FROM custody_components WHERE id=?",
        [text(old, "component_id")],
    )?
    .remove(0);
    set(&mut plan, "lineage_id", value(&active, "lineage_id"));
    let component = store::activate(c, scope, &row, &mut plan, &text_source(args), None)?;
    let mut result = project(&row, PUBLIC);
    set(&mut result, "component_id", s(component));
    store::invalidate(c, scope.profile_id)?;
    Ok(result)
}
fn incomplete_pair(component: &str) -> AppError {
    AppError::new("conflict", "This transfer cannot be unpaired while its custody component is incomplete.")
        .with_details(dict([("component_id",s(component))]))
        .with_hint("Review the whole component with transfers components plan before deciding whether to supersede it.")
}

fn delete(c: &Connection, scope: &Scope<'_>, args: &Value, sources: &dyn Sources) -> Result<Value> {
    // A linked batch is undone in one step, and the memberships settle once.
    let batch = get(args, "pair_ids").map(|ids| match ids {
        Value::List(ids) => ids.as_slice(),
        _ => &[],
    });
    if batch.is_some_and(|ids| !(1..=MAX_EXACT_PAIRS).contains(&ids.len())) {
        return Err(AppError::new(
            "validation",
            format!("pair_ids names 1 to {MAX_EXACT_PAIRS} pairs"),
        ));
    }
    let ids = batch.map_or_else(
        || vec![text(args, "pair_id")],
        |ids| ids.iter().map(py_str).collect(),
    );
    let mut result = Value::Null;
    let mut unsettled = None;
    for id in &ids {
        let retired;
        (result, retired) = unlink(c, scope, id, args, sources)?;
        unsettled = retired.or(unsettled);
    }
    if let Some(now) = unsettled {
        settle_memberships(c, scope, &now)?;
    }
    Ok(batch.map_or(result, |ids| dict([("deleted", Value::List(ids.to_vec()))])))
}

/// Retires one pair. Names the time when the profile's component memberships
/// still have to follow ([`settle_memberships`]).
fn unlink(
    c: &Connection,
    scope: &Scope<'_>,
    id: &str,
    args: &Value,
    sources: &dyn Sources,
) -> Result<(Value, Option<String>)> {
    let result = dict([("deleted", s(id))]);
    let records = records::pair_records(c, scope, true)?;
    let Some(row) = records.iter().find(|r| text(r, "id") == id) else {
        // A term from an earlier revision can already be unlinked.
        if !rows(c,"SELECT 1 FROM custody_component_economic_terms WHERE profile_id=? AND legacy_source_id=? AND term_kind='transaction_pair' LIMIT 1",[scope.profile_id,id])?.is_empty(){return Ok((result, None));}
        return Err(AppError::new("not_found", format!("Pair '{id}' not found")));
    };
    if truthy(&value(row, "deleted_at")) {
        return Ok((result, None));
    }
    let active = rows(
        c,
        "SELECT id,lineage_id FROM custody_components WHERE id=?",
        [text(row, "component_id")],
    )?
    .remove(0);
    // A replacement must retain every other pair, including ones whose
    // last live membership disappeared in a subsequent rollback.
    let remaining = records
        .iter()
        .filter(|r| value(r, "component_id") == value(row, "component_id") && text(r, "id") != id)
        .map(|r| {
            boundary(c, r).map_err(|e| {
                if e.code == "not_found" {
                    incomplete_pair(&text(row, "component_id"))
                } else {
                    e
                }
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let now = sources.now(c)?;
    let mut unsettled = None;
    if !remaining.is_empty() {
        let mut plan = spec::group(&remaining, false)?;
        set(&mut plan, "lineage_id", value(&active, "lineage_id"));
        let mut activation = remaining[0].clone();
        set(&mut activation, "created_at", s(&now));
        store::activate(
            c,
            scope,
            &activation,
            &mut plan,
            &text_source(args),
            Some(format!("transaction_pair review {id} deleted")),
        )?;
    } else {
        c.execute("UPDATE custody_components SET state='superseded',superseded_at=?,change_reason=COALESCE(?,change_reason) WHERE id=? AND state!='superseded'",params![now,format!("transaction_pair review deleted by {}",text_source(args)),text(&active,"id")]).map_err(error)?;
        store::invalidate(c, scope.profile_id)?;
        unsettled = Some(now);
    }
    store::invalidate(c, scope.profile_id)?;
    // The removed pair's legs and terms, so it can be paired again.
    let mut pair = project(row, PUBLIC);
    for key in ["swap_fee_msat", "out_amount"] {
        let amount = value(&pair, key);
        if !matches!(amount, Value::Null) {
            set(&mut pair, key, Value::Int(integer(&amount)?));
        }
    }
    let mut result = result;
    set(&mut result, "pair", pair);
    Ok((result, unsettled))
}

/// Memberships of every component still active, after one was retired.
fn settle_memberships(c: &Connection, scope: &Scope<'_>, now: &str) -> Result<()> {
    let snapshot = store::snapshot(c, scope)?;
    let computed = kassiber_custody::components::compute(&snapshot)
        .map_err(|e| AppError::new("internal_error", e.message))?;
    c.execute(
        "DELETE FROM custody_component_transaction_memberships WHERE profile_id=?",
        [scope.profile_id],
    )
    .map_err(error)?;
    for component in computed["components"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["effective_state"] == "active")
    {
        let ids: BTreeSet<_> = component["legs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|l| l["transaction_id"].as_str())
            .collect();
        for tx in ids {
            c.execute("INSERT INTO custody_component_transaction_memberships(component_id,profile_id,transaction_id,created_at) VALUES(?,?,?,?)",params![component["id"].as_str().unwrap(),scope.profile_id,tx,now]).map_err(error)?;
        }
    }
    Ok(())
}

fn s(v: impl AsRef<str>) -> Value {
    kassiber_envelope::s(v.as_ref())
}

/// A pair whose own term fixes its fee (stated by the provider or attested
/// by the owner) keeps exactly that shape.
fn fixed_fee_error(row: &Value) -> AppError {
    let id = text(row, "id");
    if spec::attested_fee(row).is_none() {
        return stated_fee_fixed(&id);
    }
    AppError::new(
        "validation",
        format!("Pair '{id}' books a network fee its owner attested and cannot be revised or grouped"),
    )
    .with_hint(format!("Unpair it first (kassiber transfers unpair --pair-id {id}), then pair the transactions as you need."))
}

fn residual_choice(args: &Value) -> Result<Option<String>> {
    let Some(choice) = present(args, "residual") else {
        return Ok(None);
    };
    validate_choice(choice, "pair residual", RESIDUALS)?;
    Ok(Some(py_str(choice)))
}

/// An attested fee is the owner's statement: an import never makes one.
fn residual_owner_only(args: &Value, provider_swap: bool) -> Result<()> {
    // Compared as storage keeps it (trimmed): an import or a migration never
    // stands for the owner.
    let source = kassiber_pytext::lower(kassiber_pytext::strip(&text_source(args)));
    if provider_swap || ["import", "migration"].contains(&source.as_str()) {
        return Err(AppError::new(
            "pair_residual_owner_only",
            "Only the owner can attest a pair's shortfall as a network fee; an import cannot",
        )
        .with_hint(
            "Pair the imported legs without residual and let the owner review the shortfall.",
        ));
    }
    Ok(())
}

/// The documented refusal for a pair that cannot carry an attested fee,
/// before the generic policy checks answer with their own code.
fn residual_policy(chosen: &str, assets: [&Value; 2], out: Value, inbound: Value) -> Result<()> {
    if chosen != "carrying-value" || spec::asset(assets[0]) != spec::asset(assets[1]) {
        return Err(AppError::new(
            "pair_residual_unsupported",
            "Only a same-asset carrying-value transfer pair can book its shortfall as a network fee",
        )
        .with_hint("A taxable pair books a disposal and a conversion its own fee; pair one asset at carrying value or leave the shortfall in suspense.")
        .with_details(dict([
            ("out_transaction_id", out),
            ("in_transaction_id", inbound),
        ])));
    }
    Ok(())
}

/// `expected_network_fee_msat` binds a restored attestation; alone it means
/// nothing and is refused.
fn expected_needs_residual(args: &Value, residual: Option<&str>) -> Result<()> {
    if present(args, "expected_network_fee_msat").is_some() && residual.is_none() {
        return Err(AppError::new(
            "validation",
            "expected_network_fee_msat applies only with residual network_fee",
        ));
    }
    Ok(())
}

fn reason_required() -> AppError {
    AppError::new(
        "pair_residual_reason_required",
        "Booking a pair's shortfall as a network fee needs a reason",
    )
    .with_hint("Say what the fee paid for, for example --note \"Channel close and sweep fees\".")
}

fn residual_grouped(other: &str) -> AppError {
    AppError::new(
        "pair_residual_grouped",
        "Only a pair whose legs belong to no other pair can book its shortfall as a network fee",
    )
    .with_hint(format!(
        "Pair {other} shares a leg with it; review the movement as a custody component instead."
    ))
    .with_details(dict([("other_pair_id", s(other))]))
}

/// Records that the owner attests a single same-asset pair's principal
/// shortfall (the source debit beyond the receipt and the observed fee) as
/// network fees: its term carries exactly that amount, so the residual is
/// allocated as a fee of the source's own asset and rail instead of a
/// suspense. Never more than the shortfall, and only with a reason.
fn attest_residual(row: &mut Value, expected: Option<&Value>) -> Result<()> {
    let ids = || {
        vec![
            ("out_transaction_id", value(row, "out_transaction_id")),
            ("in_transaction_id", value(row, "in_transaction_id")),
        ]
    };
    if spec::asset(&value(row, "out_asset")) != spec::asset(&value(row, "in_asset"))
        || text(row, "policy") != "carrying-value"
        || !["manual", "coinjoin", "whirlpool"].contains(&text(row, "kind").as_str())
    {
        return Err(AppError::new(
            "pair_residual_unsupported",
            "Only a same-asset carrying-value transfer pair (kind manual, coinjoin or whirlpool) can book its shortfall as a network fee",
        )
        .with_hint("A swap or conversion books its own fee; pair it with its kind and policy.")
        .with_details(dict(ids())));
    }
    if !truthy(&value(row, "notes")) || kassiber_pytext::strip(&text(row, "notes")).is_empty() {
        return Err(reason_required());
    }
    let plan = spec::group(std::slice::from_ref(row), false)?;
    let reviewed = spec::n(&value(&store::list(&plan, "legs")[0], "amount_msat"));
    // Only a receipt the pair carries in full proves what the debit lost: a
    // pair that carries part of its receipt (left by another pair on the same
    // leg) would turn principal that went elsewhere into a fee.
    let received = spec::principal_msat(row, "in")?;
    if reviewed != received {
        let mut details = ids();
        details.push(("reviewed_msat", spec::num(reviewed)));
        details.push(("received_msat", spec::num(received)));
        return Err(AppError::new(
            "pair_residual_partial_receipt",
            "Only a pair that carries its whole receipt can book its shortfall as a network fee",
        )
        .with_hint("Unpair it and pair the transactions again, or review the movement as a custody component.")
        .with_details(dict(details)));
    }
    let shortfall = spec::principal_shortfall(row, reviewed)?;
    if shortfall <= 0 {
        let mut details = ids();
        details.push(("reviewed_msat", spec::num(reviewed)));
        return Err(AppError::new(
            "pair_residual_missing",
            "The pair leaves no shortfall to book as a network fee: the receipt and the observed fee already cover the source debit",
        )
        .with_hint("Pair the transactions without --residual.")
        .with_details(dict(details)));
    }
    // A restore (Undo) names the fee the owner attested before: a corrected
    // observation since then makes it another fee, which needs a new review.
    if let Some(expected) = expected {
        if expected != &spec::num(shortfall) {
            let mut details = ids();
            details.push(("expected_network_fee_msat", expected.clone()));
            details.push(("network_fee_msat", spec::num(shortfall)));
            return Err(AppError::new(
                "pair_residual_changed",
                "The shortfall is no longer the network fee the owner attested",
            )
            .with_hint("Review the transactions again and attest the fee anew, or pair them without residual.")
            .with_details(dict(details)));
        }
    }
    set(row, "swap_fee_msat", spec::num(shortfall));
    set(row, "swap_fee_kind", s(spec::ATTESTED_FEE));
    Ok(())
}

/// The plan of a pair with an attested fee books exactly that amount as one
/// fee leg of the source's asset and rail, never suspense.
fn check_attested(row: &Value, plan: &Value) -> Result<()> {
    let Some(attested) = spec::attested_fee(row) else {
        return Ok(());
    };
    let legs = store::list(plan, "legs");
    let source = &legs[0];
    let fees: Vec<_> = legs
        .iter()
        .filter(|l| text(l, "notes") == "reviewed_residual:network_fee")
        .collect();
    let matches = fees.len() == 1
        && spec::n(&value(fees[0], "amount_msat")) == attested
        && text(fees[0], "role") == "fee"
        && ["asset", "rail", "chain", "network"]
            .iter()
            .all(|k| value(fees[0], k) == value(source, k))
        && !legs.iter().any(|l| text(l, "role") == "suspense");
    if !matches {
        return Err(AppError::new(
            "pair_residual_plan_mismatch",
            "The attested network fee is not exactly the pair's shortfall",
        )
        .with_hint("Read the pair's legs again and pair them without --residual."));
    }
    Ok(())
}

/// A pair whose provider stated its miner fee keeps exactly that shape.
fn stated_fee_fixed(id: &str) -> AppError {
    AppError::new(
        "validation",
        format!("Pair '{id}' books the miner fee its provider stated and cannot be revised or grouped"),
    )
    .with_hint(format!("Unpair it first (kassiber transfers unpair --pair-id {id}), then pair the transactions as you need."))
}

/// What [`create_evidenced`] did.
#[derive(Debug)]
pub enum Evidenced {
    /// The pair it authored (`id`, `component_id`, ...).
    Created(Value),
    /// The owner already decided about this edge or one of its legs.
    Declined(&'static str),
}

/// A same-asset transfer pair an importer proves: the provider's own export
/// names the outbound transaction's txid and states how much of its observed
/// debit paid miner fees (`declared_fee_msat`). The fee becomes an explicit
/// network-fee allocation, never suspense. Legs of two assets, a negative
/// fee, or a debit that is not exactly the whole inbound amount plus that fee
/// are refused. The owner's decisions win: an edge the
/// owner unpaired or dismissed, or a leg another review already covers, is
/// declined rather than paired again. The pair records `pair_source
/// provider_txid` and `authored_source import`; `notes` names the evidence.
pub fn create_evidenced(
    c: &Connection,
    scope: &Scope<'_>,
    out_id: &str,
    in_id: &str,
    declared_fee_msat: i128,
    notes: &str,
    sources: &dyn Sources,
) -> Result<Evidenced> {
    if declared_fee_msat < 0 {
        return Err(AppError::new(
            "validation",
            format!("A provider-stated miner fee cannot be negative ({declared_fee_msat} msat)"),
        ));
    }
    atomic(c, || {
        let now = sources.now(c)?;
        if crate::pairing::service::declined_edge(c, scope, out_id, in_id, &now)? {
            return Ok(Evidenced::Declined("declined_by_owner"));
        }
        let out = resolve(c, scope, &s(out_id), "outbound")?;
        let inbound = resolve(c, scope, &s(in_id), "inbound")?;
        let refs = active_refs(c, scope)?;
        let legs = [value(&out, "id"), value(&inbound, "id")];
        if refs.iter().any(|r| {
            legs.contains(&value(r, "out_transaction_id"))
                || legs.contains(&value(r, "in_transaction_id"))
        }) {
            return Ok(Evidenced::Declined("already_reviewed"));
        }
        // An active review whose evidence no longer holds keeps its legs too.
        if !rows(
            c,
            "SELECT 1 FROM custody_component_legs l JOIN custody_components k ON k.id=l.component_id WHERE k.profile_id=? AND k.state='active' AND COALESCE(l.transaction_id,l.anchor_transaction_id) IN (?,?) LIMIT 1",
            [scope.profile_id, out_id, in_id],
        )?
        .is_empty()
        {
            return Ok(Evidenced::Declined("already_reviewed"));
        }
        // Evidence of one transfer, never a conversion between assets.
        let (out_asset, in_asset) = (
            spec::asset(&value(&out, "asset")),
            spec::asset(&value(&inbound, "asset")),
        );
        if out_asset != in_asset {
            return Err(AppError::new(
                "validation",
                format!(
                    "An evidenced transfer pair moves one asset, not {out_asset} to {in_asset}"
                ),
            ));
        }
        let carrying = s("carrying-value");
        network(&out, &inbound, "carrying-value")?;
        policy(
            c,
            scope,
            &text(&out, "asset"),
            &text(&inbound, "asset"),
            "carrying-value",
        )?;
        let mut row = dict([
            ("out_transaction_id", value(&out, "id")),
            ("in_transaction_id", value(&inbound, "id")),
            ("kind", s("manual")),
            ("policy", carrying),
            ("out_asset", value(&out, "asset")),
            ("in_asset", value(&inbound, "asset")),
        ]);
        for (key, v) in [
            ("id", s(sources.uuid(c)?)),
            ("workspace_id", s(scope.workspace_id)),
            ("profile_id", s(scope.profile_id)),
            ("notes", s(notes)),
            // The provider's fee statement is the pair's own economic fact. A
            // pair carrying one is never revised or grouped (`update` and
            // `create` refuse); unpair it first.
            (
                "swap_fee_msat",
                if declared_fee_msat > 0 {
                    spec::num(declared_fee_msat)
                } else {
                    Value::Null
                },
            ),
            (
                "swap_fee_kind",
                if declared_fee_msat > 0 {
                    s(spec::STATED_FEE)
                } else {
                    Value::Null
                },
            ),
            ("confidence_at_pair", s("exact")),
            ("pair_source", s("provider_txid")),
            ("out_amount", Value::Null),
            ("deleted_at", Value::Null),
            ("created_at", s(now)),
        ] {
            set(&mut row, key, v);
        }
        let row = boundary(c, &row)?;
        let mut plan = spec::group(std::slice::from_ref(&row), false)?;
        spec::check_stated_fee(&plan, &row)?;
        finish_residual(c, &row, &mut plan)?;
        let id = store::activate(c, scope, &row, &mut plan, "import", None)?;
        let mut created = project(&row, PUBLIC);
        set(&mut created, "component_id", s(id));
        store::invalidate(c, scope.profile_id)?;
        Ok(Evidenced::Created(created))
    })
}
