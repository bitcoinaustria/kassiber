//! An advisory local build while typing. The form remains editable. Only an
//! explicit review can advance to an export, signature or queue action.
use super::*;
use crate::txdetail::graph::Proposal;
use std::time::{Duration, Instant};

// Keep raw fields for an exact, allocation-free cache check while drawing
// or polling. A quote never authorizes spending. Rebuild the wire request
// independently on receipt and when the user enters review.
struct Snapshot {
    wallet: String,
    values: Vec<(String, String)>,
    selected: std::collections::BTreeMap<String, u64>,
    flags: [bool; 6],
    policy: (Option<&'static str>, Option<u64>),
    fees: [String; 3],
    bump: Option<Value>,
    missing: Option<&'static str>,
    subtotal: Option<u64>,
}
impl Snapshot {
    fn flags(f: &Form) -> [bool; 6] {
        let p = &f.payment;
        [
            p.btc,
            p.max,
            p.self_spend,
            p.absolute,
            p.no_rbf,
            f.fiat.is_some(),
        ]
    }
    fn capture(f: &Form, wallet: &str) -> Self {
        let p = &f.payment;
        Self {
            wallet: wallet.to_owned(),
            values: p
                .payees
                .iter()
                .map(|r| (r.address.text.clone(), r.amount.text.clone()))
                .collect(),
            selected: f.selected.clone(),
            flags: Self::flags(f),
            policy: (f.automatic, p.deduct),
            fees: [
                p.rate.text.clone(),
                p.fixed.text.clone(),
                p.height.text.clone(),
            ],
            bump: p.bump.as_ref().map(|b| b.source.clone()),
            missing: p.missing(),
            subtotal: p.subtotal(),
        }
    }
    fn matches(&self, f: &Form, wallet: &str) -> bool {
        let p = &f.payment;
        self.wallet == wallet
            && self.flags == Self::flags(f)
            && self.policy == (f.automatic, p.deduct)
            && self.fees[0] == p.rate.text
            && self.fees[1] == p.fixed.text
            && self.fees[2] == p.height.text
            && self.bump.as_ref() == p.bump.as_ref().map(|b| &b.source)
            && self.selected == f.selected
            && self.values.len() == p.payees.len()
            && self
                .values
                .iter()
                .zip(&p.payees)
                .all(|((addr, value), row)| *addr == row.address.text && *value == row.amount.text)
    }
}
#[derive(Default)]
pub(super) struct Quote {
    snapshot: Option<Snapshot>,
    request: Option<Value>,
    due: Option<Instant>,
    pending: Option<Ticket>,
    pub view: Option<(Value, Proposal)>,
    pub(super) comparison: Option<comparison::State>,
    pub error: Option<String>,
    selection: Option<(Ticket, Value)>,
}

pub(super) fn scene(f: &mut Form, wallet: &str) {
    f.quote.snapshot = Some(Snapshot::capture(f, wallet));
    f.quote.request = preview(f, wallet);
    f.quote.view = f.review.take().zip(f.graph.take());
}

pub(super) fn scene_preview(a: &mut App) {
    let mut tx = Tx::default();
    poll(a, &mut tx);
    if let Some(f) = &mut a.wallets.detail.draft
        && f.quote.due.is_some()
    {
        f.quote.due = Some(Instant::now());
        poll(a, &mut tx);
        crate::wallets::common::settle(a);
    }
}

fn preview(f: &Form, wallet: &str) -> Option<Value> {
    let mut args = f.payment.request(wallet, &f.selected)?;
    if f.payment.payees.len() > 1 {
        args["fee_preview"] = json!(true);
    }
    Some(args)
}

pub(super) fn large_fee(f: &Form, wallet: &str) -> Option<u64> {
    let (review, _) = current(f, wallet)?.view.as_ref()?;
    (f.payment.payees.len() > 1 && review["fee_preview"] == true)
        .then(|| review["fee_sat"].as_u64())
        .flatten()
        .filter(|n| (10_001..=10_000_000).contains(n))
}

pub(super) fn composing(a: &App) -> bool {
    payment_scope(a)
        && payment_active(a)
        && a.wallets.detail.draft.as_ref().is_some_and(|f| {
            !f.opening
                && f.scan.is_none()
                && f.usb.is_none()
                && !f.batch.importing()
                && f.review.is_none()
                && f.pending.is_none()
                && !f.receiving
        })
}

fn available_args(a: &App) -> Option<Value> {
    let d = &a.wallets.detail;
    let f = d.draft.as_ref()?;
    if f.fiat.is_some() || !composing(a) || !source_matches(f, &d.wallet) {
        return None;
    }
    let args = preview(f, &d.wallet)?;
    if !f.payment.editable() {
        return Some(args);
    }
    // No calls for a partial address, a URI or a field holding other material.
    for row in &f.payment.payees {
        if !row.valid_address() {
            return None;
        }
    }
    Some(args)
}

pub(super) fn valid_address(s: &str) -> bool {
    let s = s.trim();
    let raw = crate::ui::address::ungroup(s);
    let s = raw.as_deref().unwrap_or(s);
    s.len() <= 90
        && s.parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
            .is_ok()
}

pub(super) fn current<'a>(f: &'a Form, wallet: &str) -> Option<&'a Quote> {
    let q = &f.quote;
    (q.request.is_some() && q.snapshot.as_ref().is_some_and(|s| s.matches(f, wallet))).then_some(q)
}

pub(super) fn ready(f: &Form) -> bool {
    f.fiat.is_none() && missing(f).is_none()
}

pub(super) fn missing(f: &Form) -> Option<&'static str> {
    f.quote
        .snapshot
        .as_ref()
        .filter(|s| s.matches(f, &s.wallet))
        .map_or_else(|| f.payment.missing(), |s| s.missing)
}

pub(super) fn subtotal(f: &Form) -> Option<u64> {
    f.quote
        .snapshot
        .as_ref()
        .filter(|s| s.matches(f, &s.wallet))
        .map_or_else(|| f.payment.subtotal(), |s| s.subtotal)
}

pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if !composing(a) {
        return false;
    }
    let d = &mut a.wallets.detail;
    let Some(f) = &mut d.draft else {
        return false;
    };
    if !source_matches(f, &d.wallet) {
        return false;
    }
    if !f
        .quote
        .snapshot
        .as_ref()
        .is_some_and(|s| s.matches(f, &d.wallet))
    {
        if f.automatic.is_some() {
            f.show_auto_inputs = false;
            f.selected.clear();
        }
        let snapshot = Snapshot::capture(f, &d.wallet);
        let request = if !f.selected.is_empty() && f.fiat.is_none() && snapshot.missing.is_none() {
            preview(f, &d.wallet)
        } else {
            None
        };
        let due = (request.is_some()
            || (f.automatic.is_some() && snapshot.missing.is_none() && f.fiat.is_none()))
        .then(|| Instant::now() + Duration::from_millis(330));
        // Preserve a just-requested suggestion for this exact input set.
        // Selection replies also re-check every candidate before adoption.
        let selection = if f.automatic.is_none() {
            f.quote.selection.take()
        } else {
            None
        };
        if f.quote.snapshot.is_some() {
            f.error = None;
        }
        f.quote_serial += 1;
        f.slider = slider::State::default();
        f.quote = Quote {
            snapshot: Some(snapshot),
            selection,
            due,
            request,
            ..Default::default()
        };
        if due.is_some() {
            tx.wake_after(Duration::from_millis(340));
        }
        return true;
    }
    let Some(deadline) = f.quote.due else {
        return false;
    };
    if let Some(wait) = deadline.checked_duration_since(Instant::now()) {
        tx.wake_after(wait);
        return false;
    }
    f.quote.due = None;
    if let Some(mode) = f.automatic
        && f.selected.is_empty()
    {
        suggest(a, mode);
        return true;
    }
    if let Some(args) = f.quote.request.clone() {
        let ticket = a.send_ticket(KIND, args, TAG);
        if let Some(f) = &mut a.wallets.detail.draft {
            f.quote.pending = Some(ticket);
        }
        return true;
    }
    false
}

pub(super) fn pool<'a>(a: &'a App, f: &'a Form) -> Option<&'a Value> {
    f.source.as_ref().or_else(|| a.wallets.detail.utxos.ready())
}

fn selection_args(a: &App, mode: &str) -> Option<Value> {
    let d = &a.wallets.detail;
    let f = d.draft.as_ref()?;
    if f.fiat.is_some()
        || f.payment.bump.is_some()
        || !matches!(mode, "oldest" | "largest" | "privacy")
        || f.automatic.is_some_and(|m| m != mode)
        || !f.payment.payees.iter().all(intent::Payee::valid_address)
        || !composing(a)
        || f.payment.max
        || !f.selected.is_empty()
        || !source_matches(f, &d.wallet)
    {
        return None;
    }
    let mut args = f.payment.fields(&d.wallet)?;
    if f.payment.payees.len() > 1 {
        args["fee_preview"] = json!(true);
    }
    let choices = coins::eligible(a, pool(a, f)?)
        .map(|(op, _)| op)
        .collect::<Vec<_>>();
    if choices.is_empty() || choices.len() > 500 {
        return None;
    }
    args["candidates"] = json!(choices);
    args["selection"] = json!(mode);
    Some(args)
}

pub(super) fn suggest(a: &mut App, mode: &str) {
    if a.wallets.detail.draft.as_ref().is_some_and(selecting) {
        return;
    }
    let Some(args) = selection_args(a, mode) else {
        return;
    };
    let ticket = a.send_ticket(KIND, args.clone(), TAG);
    if let Some(f) = &mut a.wallets.detail.draft {
        f.error = None;
        f.quote.selection = Some((ticket, args));
    }
}

pub(super) fn selecting(f: &Form) -> bool {
    f.quote.selection.is_some()
}

fn valid_suggestion(
    a: &App,
    r: &Reply,
    args: &Value,
) -> Option<std::collections::BTreeMap<String, u64>> {
    let f = a.wallets.detail.draft.as_ref()?;
    if r.error.is_some()
        || r.kind != KIND
        || r.data["wallet"] != args["wallet"]
        || selection_args(a, args["selection"].as_str()?).as_ref() != Some(args)
    {
        return None;
    }
    let coins = pool(a, f)?;
    let points = r.data["outpoints"].as_array()?;
    let amounts = r.data["input_values_sat"].as_array()?;
    if points.len() != amounts.len() || !(1..=MAX_INPUTS).contains(&points.len()) {
        return None;
    }
    let mut selected = std::collections::BTreeMap::new();
    for (p, n) in points.iter().zip(amounts) {
        let pair = (p.as_str()?, n.as_u64()?);
        if !spendable(coins).any(|x| x == pair)
            || selected.insert(pair.0.to_owned(), pair.1).is_some()
        {
            return None;
        }
    }
    Some(selected)
}

pub(super) fn on_reply(a: &mut App, r: &Reply) -> bool {
    let Some(f) = &a.wallets.detail.draft else {
        return false;
    };
    if let Some((ticket, args)) = &f.quote.selection
        && ticket.answers(a)
    {
        let wallet = a.wallets.detail.wallet.clone();
        let chosen = valid_suggestion(a, r, args);
        let same = selection_args(a, args["selection"].as_str().unwrap_or_default()).as_ref()
            == Some(args);
        if let Some(f) = &mut a.wallets.detail.draft {
            f.quote.selection = None;
            if let Some(coins) = chosen {
                f.selected = coins;
                f.choosing = false;
                f.page = 0;
                f.error = None;
                if f.automatic.is_some() {
                    f.quote.snapshot = Some(Snapshot::capture(f, &wallet));
                    f.quote.request = preview(f, &wallet);
                    f.quote.due = Some(Instant::now());
                }
            } else if same {
                f.error = Some(t(error_key(r)));
            }
        }
        return true;
    }
    if !f
        .quote
        .pending
        .as_ref()
        .is_some_and(|ticket| ticket.answers(a))
    {
        return false;
    }
    let current = available_args(a);
    let wallet = &a.wallets.detail.wallet;
    if let Some(f) = &mut a.wallets.detail.draft {
        f.quote.pending = None;
        if current.is_none() || current != f.quote.request {
            f.quote = Quote::default();
            return true;
        }
        if r.kind == KIND
            && r.error.is_none()
            && r.data["wallet"] == *wallet
            && (if f.payment.payees.len() > 1 {
                r.data["fee_preview"] == true && r.data.get("review_id").is_none()
            } else {
                r.data["review_id"].is_string()
            })
            && r.data.get("psbt").is_none()
            && same_inputs(f, &r.data)
            && let Some(graph) = Proposal::from_review(&r.data)
        {
            f.quote.view = Some((r.data.clone(), graph));
        } else {
            f.quote.error = Some(t(error_key(r)));
        }
    }
    true
}

pub(super) fn error_key(r: &Reply) -> &'static str {
    match r.error_detail["code"].as_str() {
        Some("draft_script_mismatch") => "connections:draft.scriptMismatch",
        Some("draft_invalid") => "connections:draft.invalid",
        Some("draft_too_large") => "connections:draft.tooLarge",
        Some("draft_fee_limit") => "connections:draft.overBudget",
        Some("bump_unavailable") => "connections:bump.unavailable",
        Some("bump_low") => "connections:bump.low",
        Some("bump_high") => "connections:bump.high",
        Some("bump_funds") => "connections:bump.funds",
        Some("draft_policy") => "connections:advanced.blocked",
        Some("draft_locked") => "connections:advanced.locked",
        Some("draft_queued") => "connections:bump.queued",
        Some("draft_amount") => "connections:draft.amountError",
        Some("draft_unsupported") => "connections:draft.unsupported",
        _ => "connections:draft.stale",
    }
}

#[cfg(test)]
mod tests {
    use super::super::page::tests::payment;
    use super::*;
    use crate::app::tests::{answer, inject_ticket};
    use crate::wallets::detail::Read;

    #[test]
    fn only_a_current_complete_edit_can_receive_a_local_quote() {
        for case in [
            "matching", "amount", "rate", "max", "rbf", "hidden", "extra", "privacy",
        ] {
            let mut a = payment();
            super::super::scene(&mut a, 0);
            let args = available_args(&a).unwrap();
            let (id, ticket) = inject_ticket(&mut a, KIND, TAG);
            let f = a.wallets.detail.draft.as_mut().unwrap();
            let (mut data, _) = f.quote.view.take().unwrap();
            data["wallet"] = json!("w");
            f.quote.request = Some(args);
            f.quote.pending = Some(ticket);
            match case {
                "amount" => f.payment.payees[0].amount = TextEdit::new("120000"),
                "rate" => f.payment.rate = TextEdit::new("3.4"),
                "max" => f.payment.max = true,
                "privacy" => f.payment.self_spend = true,
                "rbf" => f.payment.no_rbf = true,
                "hidden" => a.prefs.privacy = crate::app::Privacy::HideAll,
                "extra" => data["psbt"] = json!([1]),
                _ => {}
            }
            answer(&mut a, &id, KIND, data);
            a.pump();
            assert!(a.read(KIND).is_none());
            if let Some(f) = &a.wallets.detail.draft {
                assert_eq!(f.quote.view.is_some(), case == "matching", "{case}");
                assert!(f.review.is_none() && f.pending.is_none() && !f.signing);
            } else {
                assert_eq!(case, "hidden");
            }
        }
    }

    #[test]
    fn suggestions_stay_in_the_supplied_pool_and_never_advance_the_review() {
        for case in [
            "ok",
            "unconfirmed",
            "changed",
            "new_choice",
            "wrong_wallet",
            "invalid_address",
        ] {
            let mut a = payment();
            super::super::scene(&mut a, 0);
            a.wallets.detail.utxos = Read::Ready(json!({"wallet":{"id":"w"},"utxos":[
                {"outpoint":"op:1","asset":"BTC","amount_sat":125900,"confirmation_status":"confirmed"},
                {"outpoint":"op:2","asset":"BTC","amount_sat":89000,"confirmation_status":"pending"}]}));
            let f = a.wallets.detail.draft.as_mut().unwrap();
            f.selected.clear();
            f.quote = Quote::default();
            assert!(selection_args(&a, "other").is_none());
            let args = selection_args(&a, "largest").unwrap();
            assert_eq!(args["candidates"], json!(["op:1"]));
            let (id, ticket) = inject_ticket(&mut a, KIND, TAG);
            let f = a.wallets.detail.draft.as_mut().unwrap();
            f.quote.selection = Some((ticket, args));
            let mut data = json!({"wallet":"w","outpoints":["op:1"],"input_values_sat":[125900]});
            match case {
                "unconfirmed" => {
                    data["outpoints"][0] = json!("op:2");
                    data["input_values_sat"][0] = json!(89000);
                }
                "changed" => data["input_values_sat"][0] = json!(125901),
                "new_choice" => {
                    f.selected.insert("manual:0".to_owned(), 100);
                }
                "wrong_wallet" => data["wallet"] = json!("other"),
                "invalid_address" => f.payment.payees[0].address = TextEdit::new("tb1q"),
                _ => {}
            }
            answer(&mut a, &id, KIND, data);
            a.pump();
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert!(!selecting(f) && f.review.is_none());
            assert_eq!(f.selected.contains_key("op:1"), case == "ok");
            if case == "ok" {
                assert!(f.quote.due.is_some());
                let fixed = f.quote.request.as_ref().unwrap();
                assert_eq!(fixed["outpoint"], "op:1");
                assert!(fixed.get("selection").is_none() && fixed.get("review_id").is_none());
            }
            assert_eq!(f.selected.contains_key("manual:0"), case == "new_choice");
            if case == "invalid_address" {
                assert!(selection_args(&a, "largest").is_none());
            }
        }
    }
}
