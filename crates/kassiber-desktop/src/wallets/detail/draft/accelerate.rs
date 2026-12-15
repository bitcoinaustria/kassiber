//! An acceleration starts on the selected observation. The editable part is
//! the fee and, for RBF, at most one explicitly chosen confirmed coin.
use super::*;
use crate::{i18n::tr, ui::ic, wallets::workspace};
use std::collections::{BTreeMap, BTreeSet};

type Coins = BTreeMap<String, u64>;

pub(super) struct Plan {
    pub wallet: String,
    pub network: String,
    pub source: Value,
    parent_fee: u64,
    parent_size: u64,
    original: Vec<(String, u64)>,
    needs_coin: bool,
    can_add: bool,
}

fn points(v: &Value) -> Option<Vec<(String, u64)>> {
    let ids = v["outpoints"].as_array()?;
    let amounts = v["input_values_sat"].as_array()?;
    if ids.len() != amounts.len() || !(1..=MAX_INPUTS).contains(&ids.len()) {
        return None;
    }
    let mut seen = BTreeSet::new();
    ids.iter()
        .zip(amounts)
        .map(|(p, n)| {
            let id = p.as_str()?;
            if id.parse::<bitcoin::OutPoint>().ok()?.to_string() != id || !seen.insert(id) {
                return None;
            }
            Some((id.to_owned(), n.as_u64().filter(|n| *n > 0)?))
        })
        .collect()
}

fn base(
    v: &Value,
    source: Value,
    facts: &Value,
    original: Vec<(String, u64)>,
    needs_coin: bool,
) -> Option<Plan> {
    let wallet = v["wallet"]
        .as_str()
        .filter(|s| !s.is_empty() && !s.contains(['/', '?', '#']))?
        .to_owned();
    let network = v["network"].as_str()?.to_owned();
    let method = source["method"].as_str()?;
    let txid = source["txid"].as_str()?.parse::<bitcoin::Txid>().ok()?;
    source["row"].as_str().filter(|s| !s.is_empty())?;
    if matches!(method, "cpfp" | "spend") {
        let vout = u32::try_from(source["vout"].as_u64()?).ok()?;
        if original.len() != 1
            || original[0].0 != bitcoin::OutPoint::new(txid, vout).to_string()
            || source.get("additional").is_some()
        {
            return None;
        }
    } else if !matches!(method, "rbf" | "cancel") || original.is_empty() {
        return None;
    }
    let parent_fee = facts["parent_fee_sat"]
        .as_u64()
        .filter(|n| *n <= bitcoin::Amount::MAX_MONEY.to_sat())?;
    let parent_size = facts["parent_vbytes"]
        .as_u64()
        .filter(|n| (1..=100_000).contains(n))?;
    let can_add = method == "rbf" && original.len() < MAX_INPUTS;
    Some(Plan {
        wallet,
        network,
        source,
        parent_fee,
        parent_size,
        original,
        needs_coin,
        can_add,
    })
}

impl Plan {
    pub(super) fn restore(review: &Value) -> Option<Self> {
        let source = &review["fee_bump"];
        let mut original = points(review)?;
        if let Some(extra) = source.get("additional")
            && original.pop()?.0 != *extra
        {
            return None;
        }
        let plan = base(
            review,
            source.clone(),
            &review["acceleration"],
            original,
            source["method"] == "rbf" && review["acceleration"]["tracked_vout"].is_null(),
        )?;
        plan.ready().then_some(plan)
    }

    pub(super) fn spend(&self) -> bool {
        self.source["method"] == "spend"
    }
    pub(super) fn child(&self) -> bool {
        self.spend() || self.source["method"] == "cpfp"
    }
    pub(super) fn ready(&self) -> bool {
        !self.needs_coin || self.source["additional"].is_string()
    }

    pub(super) fn matches_selection(&self, selected: &Coins) -> bool {
        let extra = self.source["additional"].as_str();
        selected.len() == self.original.len() + usize::from(extra.is_some())
            && self
                .original
                .iter()
                .all(|(p, v)| selected.get(p) == Some(v))
            && extra.is_none_or(|p| {
                self.can_add
                    && selected.contains_key(p)
                    && self.original.iter().all(|(id, _)| id != p)
            })
    }

    pub(super) fn matches_review(&self, r: &Value, selected: &Coins) -> bool {
        let acc = &r["acceleration"];
        if !self.matches_selection(selected)
            || r["fee_bump"] != self.source
            || r["wallet"] != self.wallet
            || r["network"] != self.network
            || acc["parent_fee_sat"] != self.parent_fee
            || acc["parent_vbytes"] != self.parent_size
            || !acc["extra_fee_sat"].is_u64()
            || !acc["total_fee_sat"].is_u64()
        {
            return false;
        }
        let Some(got) = points(r) else {
            return false;
        };
        got.starts_with(&self.original)
            && got.len() == selected.len()
            && got.iter().all(|(p, n)| selected.get(p) == Some(n))
            && (self.spend()
                || (!self.child() && self.source["method"] != "cancel")
                || (r["wallet_outputs"] == json!([true])
                    && r["change_sat"] == 0
                    && r["send_max"] == true))
    }

    fn from_options(v: &Value, vout: Option<u32>) -> Option<(intent::Payment, Coins)> {
        let mut source = v["fee_bump"].clone();
        let mut payment = intent::Payment::default();
        let plan = if let Some(index) = vout {
            let txid = source["txid"].as_str()?.parse::<bitcoin::Txid>().ok()?;
            let coin = v["outputs"]
                .as_array()?
                .iter()
                .find(|c| c["vout"] == index)
                .filter(|c| c.get("reserved_by").is_none())?;
            source["method"] = json!("spend");
            source["vout"] = json!(index);
            base(
                v,
                source,
                v,
                vec![(
                    bitcoin::OutPoint::new(txid, index).to_string(),
                    coin["amount_sat"].as_u64().filter(|n| *n > 0)?,
                )],
                false,
            )?
        } else {
            let rbf = &v["rbf"];
            if v["cancel"] == true {
                source["method"] = json!("cancel");
                payment.max = true;
                base(v, source, v, points(rbf)?, false)?
            } else {
                let recipients = rbf["recipients"].as_array()?;
                if !(1..=intent::MAX_RECIPIENTS).contains(&recipients.len())
                    || recipients.len() != rbf["recipient_count"]
                {
                    return None;
                }
                for (i, dest) in recipients.iter().enumerate() {
                    if i > 0 {
                        payment.append()?;
                    }
                    let row = &mut payment.payees[i];
                    let address = dest["recipient"].as_str()?.to_owned();
                    row.address = TextEdit::new(&address);
                    row.validated = address;
                    row.amount = TextEdit::new(dest["amount_sat"].as_u64()?.to_string());
                }
                source["method"] = json!("rbf");
                let plan = base(v, source, v, points(rbf)?, rbf["change_sat"].is_null())?;
                if plan.needs_coin && !plan.can_add {
                    return None;
                }
                plan
            }
        };
        let suggested = (plan.parent_fee * 10)
            .div_ceil(plan.parent_size)
            .saturating_add(10)
            .clamp(10, 1000);
        payment.rate = TextEdit::new(intent::localized_rate(suggested));
        let coins = plan.original.iter().cloned().collect();
        payment.bump = Some(plan);
        Some((payment, coins))
    }
}

/// Keep transaction tabs and their unsaved metadata. The full wallet task
/// suppresses the dock until it closes.
pub(crate) fn open(a: &mut App, data: &Value, vout: Option<u32>) -> bool {
    if !a.prefs.experimental_pro
        || a.locked
        || a.prefs.hide_sensitive()
        || a.wallets.detail.draft.is_some()
        || a.wallets.detail.queue.pending.is_some()
        || super::super::sync_running(a)
        || crate::wallets::focused(a)
    {
        return false;
    }
    let Some((payment, selected)) = Plan::from_options(data, vout) else {
        return false;
    };
    let Some(plan) = &payment.bump else {
        return false;
    };
    let Some(c) = crate::wallets::conn::find(a, &plan.wallet).filter(|c| {
        c.kind == "descriptor"
            && !c.deprecated
            && c.chain.as_deref().is_none_or(|s| s == "bitcoin")
            && c.network.as_deref().is_none_or(|s| s == plan.network)
    }) else {
        return false;
    };
    let w = &a.wallets.detail;
    if w.wallet == plan.wallet
        && (w.queue.saved.is_some() && w.queue.held.is_null()
            || selected.keys().any(|op| w.queue.blocked(op)))
    {
        return false;
    }
    a.navigate(&format!("/connections/{}", plan.wallet));
    if crate::wallets::route_id(a).as_deref() != Some(&plan.wallet) {
        return false;
    }
    if a.wallets.detail.wallet != plan.wallet || a.wallets.detail.generation != a.book_generation {
        super::super::load(a, &c);
    }
    let d = &mut a.wallets.detail;
    d.dialogs += 1;
    let choosing = plan.needs_coin;
    d.draft = Some(Form {
        serial: d.dialogs,
        replacement: (plan.source["method"] == "rbf").then(|| data.clone()),
        selected,
        payment,
        choosing,
        ..Default::default()
    });
    true
}

/// Switching to a cancellation is a separate choice. Recreate the draft
/// from the original options and invalidate every previous quote and input.
pub(super) fn alternative(tk: &Tk, f: &Form) -> Option<El> {
    f.replacement.as_ref()?;
    let cancel = f.payment.bump.as_ref()?.source["method"] == "rbf";
    let serial = f.serial;
    Some(
        button(
            tk,
            "wd-replacement-mode",
            Variant::Ghost,
            Size::Sm,
            None,
            &t(if cancel {
                "connections:advanced.cancel"
            } else {
                "connections:bump.rbfTitle"
            }),
            true,
        )
        .help(t(if cancel {
            "connections:advanced.cancelHelp"
        } else {
            "connections:bump.replaceHelp"
        }))
        .on_press(move |a: &mut App| switch_replacement(a, serial, cancel)),
    )
}
fn switch_replacement(a: &mut App, serial: u64, cancel: bool) {
    if !quote::composing(a) {
        return;
    }
    let d = &mut a.wallets.detail;
    let Some(f) = &mut d.draft else { return };
    let Some(mut options) = f
        .replacement
        .clone()
        .filter(|v| f.serial == serial && v["wallet"] == d.wallet)
    else {
        return;
    };
    options["cancel"] = json!(cancel);
    let Some((payment, selected)) = Plan::from_options(&options, None) else {
        return;
    };
    let choosing = payment.bump.as_ref().is_some_and(|p| p.needs_coin);
    d.dialogs += 1;
    *f = Form {
        serial: d.dialogs,
        selected,
        payment,
        choosing,
        replacement: Some(options),
        ..Default::default()
    };
}

pub(super) fn method(source: &Value) -> &'static str {
    if source["method"] == "cancel" {
        "RBF ↩"
    } else if matches!(source["method"].as_str(), Some("cpfp" | "spend")) {
        "CPFP"
    } else {
        "RBF"
    }
}

fn rate(fee: u64, size: u64) -> String {
    let tenths = fee.saturating_mul(10).checked_div(size).unwrap_or_default();
    format!("{} sat/vB", intent::localized_rate(tenths))
}

pub(super) fn total_size(r: &Value) -> Option<u64> {
    let size = r["vbytes"].as_u64().or_else(|| r["max_vbytes"].as_u64())?;
    if matches!(r["fee_bump"]["method"].as_str(), Some("cpfp" | "spend")) {
        size.checked_add(r["acceleration"]["parent_vbytes"].as_u64()?)
    } else {
        Some(size)
    }
}

pub(super) fn comparison(tk: &Tk, plan: &Plan, quote: Option<&Value>) -> El {
    let mut header = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.55))
        .flex_wrap()
        .child(ui::badge_secondary(tk, method(&plan.source)))
        .child(
            workspace::heading(tk, &t("connections:bump.original"))
                .grow(1.)
                .w(0.),
        )
        .child(
            text(sats(plan.parent_fee))
                .font(tk.tsm(550.).mono())
                .color(tk.fg),
        );
    header = header.child(
        text(format!("· {} vB", plan.parent_size))
            .font(tk.txs(440.).mono())
            .color(tk.muted_fg),
    );
    let panel = col()
        .key("wd-acceleration")
        .gap(tk.r(0.6))
        .w_full()
        .child(header)
        .child(identifier(tk, plan.source["txid"].as_str().unwrap_or_default()).w_full());
    let mut rates = row().w_full().gap(tk.r(0.72)).center_y().flex_wrap().child(
        text(rate(plan.parent_fee, plan.parent_size))
            .font(tk.tbase(550.).mono())
            .color(tk.muted_fg),
    );
    if let Some(r) = quote
        && let Some(size) = total_size(r)
        && let Some(total) = r["acceleration"]["total_fee_sat"].as_u64()
    {
        rates = rates
            .child(ic(&I::ARROW_RIGHT, tk.r(1.05), tk.muted_fg))
            .child(
                text(rate(total, size))
                    .font(rune::TextStyle::new(tk.r(1.4), 630.).mono())
                    .color(tk.fg),
            );
        if plan.child() {
            rates = rates.child(ui::badge_outline(tk, &t("connections:bump.package")));
        }
    }
    panel.child(rates).child(ui::helper(
        tk,
        &t(if plan.source["method"] == "cancel" {
            "connections:advanced.cancelHelp"
        } else if plan.spend() {
            "connections:bump.spendHelp"
        } else if plan.child() {
            "connections:bump.childHelp"
        } else {
            "connections:bump.replaceHelp"
        }),
    ))
}

pub(super) fn extra_controls(a: &App, tk: &Tk, f: &Form, plan: &Plan) -> Option<El> {
    if !plan.can_add {
        return None;
    }
    let inv = a.wallets.detail.utxos.ready()?;
    let pool = spendable(inv)
        .filter(|(p, _)| {
            !a.wallets.detail.queue.blocked(p) && !plan.original.iter().any(|(id, _)| id == p)
        })
        .collect::<Vec<_>>();
    let extra = plan.source["additional"].as_str();
    if pool.is_empty() && extra.is_none() {
        return plan
            .needs_coin
            .then(|| ui::helper(tk, &t("connections:bump.noCoins")));
    }
    let mut card = col().w_full().gap(tk.r(0.5));
    let show = f.choosing || !plan.ready();
    let label = t(if show {
        "connections:bump.chooseCoin"
    } else {
        "connections:bump.addCoin"
    });
    let mut heading =
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.4))
            .child(ic(&I::COINS, tk.r(1.1), tk.chart_btc));
    let serial = f.serial;
    if show {
        heading = heading.child(ui::label(tk, &label));
    } else {
        heading = heading.child(
            button(
                tk,
                "wd-extra-open",
                Variant::Outline,
                Size::Xs,
                None,
                &label,
                true,
            )
            .on_press(move |a: &mut App| {
                if quote::composing(a)
                    && let Some(form) = &mut a.wallets.detail.draft
                    && form.serial == serial
                {
                    form.choosing = true;
                    form.page = 0;
                }
            }),
        );
    }
    card = card.child(heading);
    if show || extra.is_some() {
        let window = coins::Window::new(
            if show { f.page } else { 0 },
            if show { pool.len() } else { 1 },
        );
        let rows = pool
            .iter()
            .copied()
            .filter(|(id, _)| show || Some(*id) == extra);
        for (i, (id, value)) in window.rows(rows) {
            let active = Some(id) == extra;
            let name = id.to_owned();
            let title = format!("{} · {}", id, sats(value));
            card = card.child(
                row()
                    .key(format!("wd-extra-{i}"))
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.6))
                    .py(tk.r(0.45))
                    .hover(tk.accent)
                    .role("checkbox")
                    .label(title)
                    .checked(active)
                    .focusable(true)
                    .cursor(rune::Cursor::Pointer)
                    .child(ui::checkbox_box(tk, active, true))
                    .child(identifier(tk, id).grow(1.).w(0.))
                    .child(text(sats(value)).font(tk.tsm(500.).mono()).color(tk.fg))
                    .on_press(move |a: &mut App| select_extra(a, serial, &name, value)),
            );
        }
        card = card
            .child(window.navigation(tk, f))
            .child(ui::helper(tk, &t("connections:bump.link")));
    }
    Some(card)
}

fn select_extra(a: &mut App, serial: u64, point: &str, value: u64) {
    if !quote::composing(a) {
        return;
    }
    let d = &mut a.wallets.detail;
    let Some(inv) = d.utxos.ready() else {
        return;
    };
    if !spendable(inv).any(|p| p == (point, value)) {
        return;
    }
    let Some(f) = &mut d.draft else {
        return;
    };
    let Some(plan) = &mut f.payment.bump else {
        return;
    };
    if serial != f.serial || !plan.can_add || plan.original.iter().any(|(p, _)| p == point) {
        return;
    }
    let was = plan.source["additional"].as_str() == Some(point);
    if let Some(old) = plan.source["additional"].as_str() {
        f.selected.remove(old);
    }
    if was {
        if let Some(fields) = plan.source.as_object_mut() {
            fields.remove("additional");
        }
    } else {
        plan.source["additional"] = json!(point);
        f.selected.insert(point.to_owned(), value);
    }
    f.choosing = !plan.ready();
    f.page = 0;
}

pub(super) fn package_line(tk: &Tk, r: &Value) -> Option<El> {
    let acc = &r["acceleration"];
    let total = acc["total_fee_sat"].as_u64()?;
    let size = total_size(r)?;
    let vbytes = format!(
        "{}{} vB",
        if r["vbytes"].is_u64() { "" } else { "≤ " },
        size
    );
    let label = tr("connections:bump.both", &[("size", &vbytes)]);
    Some(ui::detail_row(
        tk,
        &label,
        &sats(total),
        ui::Val::Number,
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::super::page::tests::payment;
    use super::*;
    use crate::wallets::detail::Read;

    fn data() -> Value {
        json!({"wallet":"w","network":"signet","fee_bump":{"row":"row","txid":"93".repeat(32)},
            "parent_fee_sat":553,"parent_vbytes":276,
            "outputs":[{"vout":1,"amount_sat":29447,"change":true}],
            "rbf":{"input_values_sat":[200000,50000],"outpoints":[format!("{}:1","ab".repeat(32)),format!("{}:0","98".repeat(32))],
                "recipient_count":1,"amount_sat":220000,"change_sat":29447,
                "recipients":[{"recipient":"tb1qru0378clru0378clru0378clru0378clnfp0rf","amount_sat":220000}]}})
    }

    #[test]
    fn only_a_current_visible_account_can_start_a_local_acceleration() {
        let options = data();
        for case in [
            "match", "child", "queue", "open", "missing", "invalid", "network", "locked", "hidden",
            "welcome",
        ] {
            let mut a = payment();
            if case != "welcome" {
                a.onboarding.identity = Some(Default::default());
            }
            if case != "open" {
                close(&mut a);
            }
            let mut options = options.clone();
            match case {
                "queue" => a.wallets.detail.queue.saved = Some(json!({"revision":"x"})),
                "missing" => options["wallet"] = json!("other"),
                "network" => options["network"] = json!("main"),
                "invalid" => options["rbf"]["input_values_sat"] = json!([200000]),
                "locked" => a.locked = true,
                "hidden" => a.prefs.privacy = crate::app::Privacy::HideAll,
                _ => {}
            }
            let applied = open(&mut a, &options, (case == "child").then_some(1));
            assert_eq!(applied, matches!(case, "match" | "child"), "{case}");
            assert!(a.pending.is_empty());
            if !applied {
                continue;
            }
            let f = a.wallets.detail.draft.as_mut().unwrap();
            assert!(f.review.is_none() && f.pending.is_none());
            if case == "child" {
                assert!(!f.payment.complete());
                f.payment.payees[0].address =
                    TextEdit::new("tb1qru0378clru0378clru0378clru0378clnfp0rf");
                f.payment.payees[0].amount = TextEdit::new("18000");
            }
            assert!(f.payment.complete());
            assert!(source_matches(f, "w"));
            assert!(!source_matches(f, "another"));
            let args = f.payment.request("w", &f.selected).unwrap();
            assert_eq!(args.get("recipient").is_some(), case == "child");
            assert!(args.get("outpoint").is_none());
            assert_eq!(args["sat_vb"], "3.1");
            assert_eq!(args["fee_bump"]["txid"], options["fee_bump"]["txid"]);
            if case == "child" {
                assert_eq!(f.selected.len(), 1);
                assert_eq!(args["fee_bump"]["vout"], 1);
                assert_eq!(args["fee_bump"]["method"], "spend");
                assert_eq!(args["amount_sat"], "18000");
            } else {
                assert_eq!(f.selected.len(), 2);
                assert_eq!(args["fee_bump"]["method"], "rbf");
            }
        }
    }

    #[test]
    fn adding_an_extra_coin_is_explicit_reversible_and_cannot_drop_parent_inputs() {
        let mut a = payment();
        a.onboarding.identity = Some(Default::default());
        close(&mut a);
        let mut options = data();
        options["rbf"]["change_sat"] = Value::Null;
        let extra = format!("{}:0", "46".repeat(32));
        a.wallets.detail.utxos = Read::Ready(json!({"utxos":[{"asset":"BTC","amount_sat":9000,
            "confirmation_status":"confirmed","outpoint":extra}]}));
        assert!(open(&mut a, &options, None));
        let f = a.wallets.detail.draft.as_ref().unwrap();
        let serial = f.serial;
        assert!(!f.payment.complete());
        assert!(f.payment.request("w", &f.selected).is_none());
        select_extra(&mut a, serial + 1, &extra, 9000);
        select_extra(&mut a, serial, &extra, 1);
        assert_eq!(a.wallets.detail.draft.as_ref().unwrap().selected.len(), 2);
        select_extra(&mut a, serial, &extra, 9000);
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert_eq!(f.selected.len(), 3);
        assert_eq!(
            f.payment.request("w", &f.selected).unwrap()["fee_bump"]["additional"],
            extra
        );
        let mut missing = f.selected.clone();
        missing.pop_last();
        assert!(f.payment.request("w", &missing).is_none());
        select_extra(&mut a, serial, &extra, 9000);
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert!(!f.payment.complete());
        assert_eq!(f.selected.len(), 2);
    }

    #[test]
    fn exact_parent_child_and_input_values_survive_queue_and_reject_mismatches() {
        for kind in ["rbf", "cpfp", "spend"] {
            let mut a = payment();
            scene_fees(&mut a, kind);
            let f = a.wallets.detail.draft.as_ref().unwrap();
            let review = &f.quote.view.as_ref().unwrap().0;
            assert!(same_inputs(f, review));
            let args = f.payment.request("w", &f.selected).unwrap();
            let restored = queue::restore(review, 99).unwrap();
            assert_eq!(
                restored.payment.request("w", &restored.selected),
                Some(args.clone())
            );
            assert_eq!(args["fee_bump"]["method"], kind);
            for (field, val) in [
                ("wallet", json!("different")),
                ("network", json!("main")),
                ("outpoints", json!([])),
                ("input_values_sat", json!([5])),
                ("fee_bump", Value::Null),
            ] {
                let mut bad = review.clone();
                bad[field] = val;
                assert!(!same_inputs(f, &bad));
            }
            let mut bad = review.clone();
            bad["acceleration"]["parent_fee_sat"] = json!(2);
            assert!(!same_inputs(f, &bad));
            if kind == "cpfp" {
                bad = review.clone();
                bad["wallet_outputs"] = json!([false]);
                assert!(!same_inputs(f, &bad));
                bad = review.clone();
                bad["fee_bump"]["vout"] = json!(0);
                assert!(queue::restore(&bad, 2).is_none());
            }
        }
    }
}

#[test]
fn replacement_and_cancellation_are_separate_unsigned_drafts() {
    let mut a = super::page::tests::payment();
    let data = json!({"wallet":"w","network":"signet","fee_bump":{"row":"row","txid":"ab".repeat(32)},"parent_fee_sat":125,"parent_vbytes":144,
        "rbf":{"input_values_sat":[22000],"outpoints":[format!("{}:1","ac".repeat(32))],
        "recipient_count":1,"amount_sat":21000,"change_sat":875,
        "recipients":[{"recipient":"tb1qru0378clru0378clru0378clru0378clnfp0rf","amount_sat":21000}]}});
    let (payment, selected) = Plan::from_options(&data, None).unwrap();
    let d = &mut a.wallets.detail;
    d.dialogs += 1;
    let first = d.dialogs;
    d.draft = Some(Form {
        serial: first,
        payment,
        selected,
        replacement: Some(data),
        ..Default::default()
    });
    let sent = a.sent.len();
    switch_replacement(&mut a, first, true);
    let cancel = a.wallets.detail.draft.as_ref().unwrap();
    assert_eq!(
        cancel.payment.bump.as_ref().unwrap().source["method"],
        "cancel"
    );
    assert!(cancel.payment.max && cancel.review.is_none());
    let serial = cancel.serial;
    switch_replacement(&mut a, first, false);
    assert_eq!(a.wallets.detail.draft.as_ref().unwrap().serial, serial);
    switch_replacement(&mut a, serial, false);
    let fee = a.wallets.detail.draft.as_ref().unwrap();
    assert_eq!(fee.payment.bump.as_ref().unwrap().source["method"], "rbf");
    assert_eq!(fee.payment.payees[0].amount.text, "21000");
    assert!(!fee.payment.max && fee.review.is_none() && fee.usb.is_none());
    assert_eq!(a.sent.len(), sent);
}
