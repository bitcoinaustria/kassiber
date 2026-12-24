//! A second, advisory BDK quote for a daemon-suggested input. The original
//! stays editable. Only an explicit choice changes manual coin control.
use super::*;
use crate::i18n::tr;

#[derive(Clone, PartialEq)]
struct Offer {
    serial: u64,
    quote_serial: u64,
    review_id: String,
    index: usize,
}

pub(super) struct State {
    offer: Offer,
    phase: Phase,
}

enum Phase {
    Pending(Ticket),
    Unavailable,
    Ready { fee: u64, change: u64 },
}

fn ordinary(f: &Form) -> bool {
    f.payment.bump.is_none()
        && !f.payment.absolute
        && !f.payment.max
        && !f.payment.self_spend
        && f.payment.payees.len() == 1
        && f.payment.deduct.is_none()
        && f.fiat.is_none()
        && !f.signing
        && f.leaving.is_none()
        && f.review.is_none()
}

impl Offer {
    fn new(f: &Form, r: &Value) -> Option<Self> {
        let index = usize::try_from(r["hints"]["single_input_index"].as_u64()?).ok()?;
        (f.selected.len() > 1 && index < f.selected.len()).then_some(Self {
            serial: f.serial,
            quote_serial: f.quote_serial,
            review_id: r["review_id"].as_str()?.to_owned(),
            index,
        })
    }

    // Validate on request, delivery and adoption, including locks that can
    // change without editing a single payment field.
    fn current<'a>(&self, a: &'a App) -> Option<(&'a Value, &'a str, u64)> {
        let d = &a.wallets.detail;
        let f = d.draft.as_ref()?;
        if !quote::composing(a)
            || !ordinary(f)
            || d.queue.busy()
            || quote::selecting(f)
            || !source_matches(f, &d.wallet)
        {
            return None;
        }
        let (r, _) = quote::current(f, &d.wallet)?.view.as_ref()?;
        if Self::new(f, r)? != *self
            || !same_inputs(f, r)
            || r["wallet"] != d.wallet
            || self.review_id.is_empty()
            || !r["recipient"].is_string()
            || !r["fee_sat"].is_u64()
            || !r["change_sat"].is_u64()
        {
            return None;
        }
        let (op, &value) = f.selected.iter().nth(self.index)?;
        coins::eligible(a, quote::pool(a, f)?)
            .any(|(point, sat)| point == op && sat == value)
            .then_some((r, op.as_str(), value))
    }

    fn request(&self, a: &mut App) {
        let Some((_, op, value)) = self.current(a) else {
            return;
        };
        let d = &a.wallets.detail;
        let Some(f) = &d.draft else { return };
        if f.quote.comparison.is_some() {
            return;
        }
        let Some(args) = f
            .payment
            .request(&d.wallet, &[(op.to_owned(), value)].into())
        else {
            return;
        };
        let ticket = a.send_ticket(KIND, args, TAG);
        if let Some(f) = &mut a.wallets.detail.draft {
            f.quote.comparison = Some(State {
                offer: self.clone(),
                phase: Phase::Pending(ticket),
            });
        }
    }

    fn choose(&self, a: &mut App) {
        let Some((_, op, value)) = self.current(a) else {
            return;
        };
        let selected = [(op.to_owned(), value)].into();
        let Some(f) = &mut a.wallets.detail.draft else {
            return;
        };
        if !f
            .quote
            .comparison
            .as_ref()
            .is_some_and(|s| s.offer == *self && matches!(s.phase, Phase::Ready { .. }))
        {
            return;
        }
        // Discard both quotes. The ordinary editor builds a fresh quote and
        // review still requires a separate user action.
        f.selected = selected;
        f.automatic = None;
        f.before_max = None;
        f.show_auto_inputs = false;
        f.choosing = false;
        f.page = 0;
        f.quote = Default::default();
        f.slider = Default::default();
        f.error = None;
    }
}

fn validate(r: &Reply, original: &Value, point: &str, value: u64) -> Option<Phase> {
    let data = &r.data;
    let fee = data["fee_sat"].as_u64()?;
    let change = data["change_sat"].as_u64()?;
    let amount = data["amount_sat"].as_u64()?;
    if r.kind != KIND
        || r.error.is_some()
        || data["review_id"].as_str()?.is_empty()
        || data["review_id"] == original["review_id"]
        || [
            "psbt",
            "recipients",
            "external",
            "fee_bump",
            "self_spend",
            "send_max",
            "subtract_fee_from",
            "absolute_fee",
            "fee_preview",
        ]
        .iter()
        .any(|k| data.get(k).is_some())
        || [
            "wallet",
            "network",
            "recipient",
            "amount_sat",
            "sat_vb",
            "rate_tenths",
            "rbf",
            "lock_height",
        ]
        .iter()
        .any(|k| data[k] != original[k])
        || data["outpoints"] != json!([point])
        || data["input_values_sat"] != json!([value])
        || data["input_sat"] != value
        || amount.checked_add(fee)?.checked_add(change)? != value
    {
        return None;
    }
    Some(Phase::Ready { fee, change })
}

pub(super) fn reply(a: &mut App, r: &Reply) -> bool {
    let Some(state) = a
        .wallets
        .detail
        .draft
        .as_ref()
        .and_then(|f| f.quote.comparison.as_ref())
    else {
        return false;
    };
    if !matches!(&state.phase, Phase::Pending(ticket) if ticket.answers(a)) {
        return false;
    }
    let next = state.offer.current(a).map(|(original, op, value)| State {
        offer: state.offer.clone(),
        phase: validate(r, original, op, value).unwrap_or(Phase::Unavailable),
    });
    if let Some(f) = &mut a.wallets.detail.draft {
        f.quote.comparison = next;
    }
    true
}

pub(super) fn view(a: &App, tk: &Tk, f: &Form, r: &Value) -> Option<El> {
    if !ordinary(f) || !quote::composing(a) || !same_inputs(f, r) {
        return None;
    }
    let many = f.selected.len() > 1;
    let body = col()
        .key("wd-privacy-preview")
        .gap(tk.r(0.45))
        .w_full()
        .child(
            row()
                .w_full()
                .gap(tk.r(0.45))
                .center_y()
                .child(
                    crate::ui::ic(
                        &I::SHIELD,
                        tk.r(1.),
                        if many { tk.warn.text } else { tk.muted_fg },
                    )
                    .a11y_hidden(),
                )
                .child(
                    text(t(if many {
                        "privacyMirror:trail.multi"
                    } else {
                        "privacyMirror:trail.alone"
                    }))
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .wrap()
                    .w(0.)
                    .grow(1.),
                ),
        );
    let Some(offer) = Offer::new(f, r) else {
        return Some(body);
    };
    let amount = sats(r["input_values_sat"][offer.index].as_u64()?);
    let n = (offer.index + 1).to_string();
    let Some(state) = &f.quote.comparison else {
        if offer.current(a).is_none() {
            return Some(body);
        }
        let note = tr(
            "privacyMirror:trail.explain",
            &[("n", &n), ("amount", &amount)],
        );
        return Some(
            body.child(ui::helper(tk, &note).key("wd-compare-note").w_full())
                .child(
                    button(
                        tk,
                        "wd-try-single",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("privacyMirror:trail.try"),
                        true,
                    )
                    .on_press(move |a: &mut App| offer.request(a)),
                ),
        );
    };
    let cancel = button(
        tk,
        "wd-keep-inputs",
        Variant::Ghost,
        Size::Sm,
        None,
        &t("privacyMirror:trail.keep"),
        true,
    )
    .on_press({
        let offer = offer.clone();
        move |a: &mut App| {
            if let Some(f) = &mut a.wallets.detail.draft
                && f.quote
                    .comparison
                    .as_ref()
                    .is_some_and(|s| s.offer == offer)
            {
                f.quote.comparison = None;
            }
        }
    });
    let mut panel = col()
        .w_full()
        .key("wd-compare-panel")
        .gap(tk.r(0.5))
        .padding(tk.r(0.75))
        .radius(tk.r(0.625))
        .fill(tk.muted.alpha(0.45));
    let mut actions = row()
        .key("wd-compare-actions")
        .w_full()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(cancel);
    match state.phase {
        Phase::Ready { fee, change } if state.offer == offer && offer.current(a).is_some() => {
            let note = tr(
                "privacyMirror:trail.alternative",
                &[("n", &n), ("amount", &amount)],
            );
            panel = panel.child(
                text(note)
                    .key("wd-compare-heading")
                    .role("status")
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .wrap()
                    .w_full(),
            );
            for (key, from, to) in [
                ("connections:draft.miner", r["fee_sat"].as_u64()?, fee),
                (
                    "privacyMirror:trail.change",
                    r["change_sat"].as_u64()?,
                    change,
                ),
            ] {
                panel = panel.child(
                    row()
                        .key(format!("wd-compare-{key}"))
                        .w_full()
                        .center_y()
                        .justify_between()
                        .flex_wrap()
                        .gap(tk.r(0.25))
                        .child(text(t(key)).font(tk.txs(500.)).color(tk.muted_fg))
                        .child(
                            text(format!("{} → {}", sats(from), sats(to)))
                                .font(tk.tsm(500.).features("'tnum' 1"))
                                .color(tk.fg)
                                .wrap()
                                .min_w(0.),
                        ),
                );
            }
            actions = actions.child(
                button(
                    tk,
                    "wd-use-single",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &tr("privacyMirror:trail.use", &[("n", &n)]),
                    true,
                )
                .on_press(move |a: &mut App| offer.choose(a)),
            );
        }
        _ => {
            let msg = if matches!(state.phase, Phase::Pending(_)) {
                "privacyMirror:trail.comparing"
            } else {
                "privacyMirror:trail.unavailable"
            };
            panel = panel.child(
                ui::helper(tk, &t(msg))
                    .key("wd-compare-status")
                    .w_full()
                    .role("status"),
            );
        }
    }
    Some(body.child(panel.child(actions)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, drop_answers};
    use crate::wallets::detail::Read;

    fn setup() -> (App, Offer, Value) {
        let mut a = super::super::page::tests::payment();
        super::super::scene_pair(&mut a, false);
        let d = &mut a.wallets.detail;
        let f = d.draft.as_mut().unwrap();
        let (mut original, graph) = f.quote.view.take().unwrap();
        original["wallet"] = json!("w");
        original["hints"] = json!({"single_input_index":0});
        original["amount_sat"] = json!(150000);
        original["change_sat"] = json!(99447);
        f.payment = intent::Payment::restore(&original).unwrap();
        d.utxos = Read::Ready(json!({"utxos": f.selected.iter().map(|(op,value)| json!({
            "asset":"BTC", "outpoint":op, "confirmation_status":"confirmed","amount_sat":value
        })).collect::<Vec<_>>()}));
        let mut alt = original.clone();
        alt["review_id"] = json!("other");
        alt["outpoints"] = json!([original["outpoints"][0]]);
        alt["input_values_sat"] = json!([200000]);
        alt["input_sat"] = json!(200000);
        alt["fee_sat"] = json!(300);
        alt["change_sat"] = json!(49700);
        let offer = Offer::new(f, &original).unwrap();
        f.review = Some(original);
        f.graph = Some(graph);
        quote::scene(f, &d.wallet);
        (a, offer, alt)
    }

    fn start(a: &mut App, offer: &Offer) -> String {
        offer.request(a);
        offer.request(a);
        let mut calls = a.pending.iter().filter(|(_, (tag, _, _))| *tag == TAG);
        let id = calls.next().expect("local quote").0.clone();
        assert!(calls.next().is_none());
        drop_answers(a);
        id
    }

    #[test]
    fn comparison_never_adopts_an_input_without_a_current_explicit_choice() {
        for case in [
            "use",
            "dismiss",
            "amount",
            "edited",
            "locked",
            "stale",
            "hidden",
            "book",
            "missing",
            "later-lock",
            "later-edit",
            "later-quote",
            "later-review",
        ] {
            let (mut a, offer, data) = setup();
            let id = start(&mut a, &offer);
            let op = data["outpoints"][0].as_str().unwrap();
            offer.choose(&mut a);
            let d = &mut a.wallets.detail;
            let f = d.draft.as_mut().unwrap();
            assert_eq!(f.selected.len(), 2);
            match case {
                "dismiss" => f.quote.comparison = None,
                "amount" => f.payment.payees[0].amount = TextEdit::new("15"),
                "edited" => f.payment.rate = TextEdit::new("10"),
                "locked" => d.queue.held = json!({(op):true}),
                "stale" => f.serial += 1,
                "hidden" => a.prefs.privacy = crate::app::Privacy::HideAll,
                "book" => d.generation += 1,
                "missing" => d.utxos = Read::Ready(json!({"utxos":[]})),
                _ => {}
            }
            answer(&mut a, &id, KIND, data.clone());
            a.pump();
            assert!(a.read(KIND).is_none());
            let d = &mut a.wallets.detail;
            let Some(f) = &mut d.draft else {
                assert!(matches!(case, "hidden" | "book"));
                continue;
            };
            assert_eq!(f.selected.len(), 2, "{case}");
            assert_eq!(f.quote.view.as_ref().unwrap().0["fee_sat"], 553);
            assert!(f.review.is_none() && f.pending.is_none() && !f.signing);
            let ready = matches!(
                f.quote.comparison.as_ref().map(|s| &s.phase),
                Some(Phase::Ready {
                    fee: 300,
                    change: 49700
                })
            );
            assert_eq!(ready, case == "use" || case.starts_with("later-"), "{case}");
            match case {
                "later-edit" => f.payment.no_rbf = true,
                "later-lock" => d.queue.workspace = json!({"coin":{(op):{"locked":true}}}),
                "later-quote" => f.quote_serial += 1,
                "later-review" => f.review = Some(json!({"review_id":"scene"})),
                _ => {}
            }
            offer.choose(&mut a);
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert_eq!(
                f.selected.len(),
                if case == "use" { 1 } else { 2 },
                "{case}"
            );
            assert_eq!(f.quote.view.is_none(), case == "use");
            assert_eq!(f.review.is_some(), case == "later-review");
            assert!(f.pending.is_none() && !f.signing && a.pending.is_empty());
        }
    }

    #[test]
    fn only_a_current_spendable_coin_offers_comparison_or_adoption() {
        let size = (490., 460.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "compare",
            size,
            || setup().0,
            |a: &App, _| {
                let f = a.wallets.detail.draft.as_ref().unwrap();
                view(a, &a.tk(), f, &f.quote.view.as_ref().unwrap().0).unwrap()
            },
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        let (_, offer, data) = setup();
        rt.frame(0.);
        assert!(rt.find("wd-try-single").is_some());
        let mut inventory = Read::Loading;
        rt.update(|a, _| std::mem::swap(&mut a.wallets.detail.utxos, &mut inventory));
        assert!(offer.current(&rt.state).is_none());
        rt.frame(0.);
        assert!(rt.find("wd-try-single").is_none());
        rt.update(|a, _| a.wallets.detail.utxos = inventory);
        rt.frame(0.);
        assert!(rt.find("wd-try-single").is_some());
        let op = data["outpoints"][0].as_str().unwrap().to_owned();
        rt.update(|a, _| {
            let id = start(a, &offer);
            answer(a, &id, KIND, data);
            a.pump();
        });
        rt.frame(0.);
        assert!(rt.find("wd-use-single").is_some());
        rt.update(|a, _| a.wallets.detail.queue.held = json!({ (op):true }));
        rt.frame(0.);
        assert!(rt.find("wd-use-single").is_none());
        rt.click("wd-keep-inputs");
        rt.frame(0.);
        assert!(rt.find("wd-try-single").is_none());
        assert_eq!(
            rt.state
                .wallets
                .detail
                .draft
                .as_ref()
                .unwrap()
                .selected
                .len(),
            2
        );
    }

    #[test]
    fn unexpected_quote_fields_and_inconsistent_totals_never_offer_an_apply_action() {
        for (field, value) in [
            ("wallet", json!("different")),
            ("recipient", json!("other")),
            ("review_id", json!("scene")),
            ("input_values_sat", json!([199999])),
            ("outpoints", json!(["unrelated"])),
            ("amount_sat", json!(149999)),
            ("change_sat", json!(0)),
            ("fee_sat", json!(u64::MAX)),
            ("sat_vb", json!(3)),
            ("psbt", json!([])),
            ("fee_bump", json!({})),
            ("recipients", json!([])),
        ] {
            let (mut a, offer, mut data) = setup();
            let id = start(&mut a, &offer);
            data[field] = value;
            answer(&mut a, &id, KIND, data);
            a.pump();
            offer.choose(&mut a);
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert!(
                matches!(
                    f.quote.comparison.as_ref().map(|s| &s.phase),
                    Some(Phase::Unavailable)
                ),
                "{field}"
            );
            assert_eq!(f.selected.len(), 2);
            assert!(f.review.is_none() && f.quote.view.is_some());
        }
    }
}
