//! A fee rate is a user choice. Network estimates use the same fixed
//! question as Settings, only for this account's named Electrum backend.
use super::*;
use crate::wallets::workspace;
use crate::{
    i18n::tr,
    txdetail::graph::sources::offline,
    ui::{segment, segmented},
};
use rune::{Drag, Phase};
mod outlook;
use outlook::{Pool, panel};
pub(super) use outlook::{depth, forecast};

#[derive(Default)]
pub(super) struct Estimates {
    server: String,
    ticket: Option<Ticket>,
    pool_ticket: Option<Ticket>,
    targets: Vec<(u64, u64)>,
    pool: Option<Pool>,
    failed: bool,
    fetched_at: f64,
    pool_at: f64,
    request: u64,
}

fn backend(a: &App) -> Option<&str> {
    let d = &a.wallets.detail;
    let wallet = &d.utxos.ready()?["wallet"];
    if wallet["id"] != d.wallet || wallet["backend"]["kind"] != "electrum" {
        return None;
    }
    wallet["backend"]["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
}

fn ask(a: &mut App, name: &str) {
    if !quote::composing(a)
        || offline(a)
        || backend(a) != Some(name)
        || a.wallets
            .detail
            .draft
            .as_ref()
            .is_none_or(|f| f.fees.ticket.is_some() || f.fees.pool_ticket.is_some())
    {
        return;
    }
    let ticket = a.send_ticket(
        "ui.backends.query",
        json!({"backend":name,"question":"fees"}),
        RATE_TAG,
    );
    let pool_ticket = a.send_ticket(
        "ui.backends.query",
        json!({"backend":name,"question":"mempool"}),
        POOL_TAG,
    );
    if let Some(f) = &mut a.wallets.detail.draft {
        f.fees = Estimates {
            server: name.to_owned(),
            ticket: Some(ticket),
            pool_ticket: Some(pool_ticket),
            request: f.fees.request + 1,
            ..Default::default()
        };
    }
}

/// Backend estimates have at most hundredths precision. Round *up* to an
/// offered tenth without using a binary float as the chosen payment rate.
fn offered(v: &Value) -> Option<u64> {
    let n = v.as_number()?.to_string();
    let (whole, decimal) = n.split_once('.').unwrap_or((&n, ""));
    let tenth = whole.parse::<u64>().ok()?.checked_mul(10)?;
    if decimal.len() > 2 || !decimal.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut digits = decimal.bytes().map(|b| u64::from(b - b'0'));
    let result = tenth
        .checked_add(digits.next().unwrap_or(0))?
        .checked_add(u64::from(digits.next().unwrap_or(0) > 0))?;
    (10..=1000).contains(&result).then_some(result)
}

pub(super) fn on_reply(a: &mut App, r: &Reply) -> bool {
    let Some(f) = &a.wallets.detail.draft else {
        return false;
    };
    let pool = f.fees.pool_ticket.as_ref().is_some_and(|t| t.answers(a));
    if !pool && !f.fees.ticket.as_ref().is_some_and(|t| t.answers(a)) {
        return false;
    }
    let current = quote::composing(a) && backend(a) == Some(f.fees.server.as_str()) && !offline(a);
    let network = a
        .wallets
        .detail
        .utxos
        .ready()
        .and_then(|v| v["wallet"]["network"].as_str());
    let Some(f) = &mut a.wallets.detail.draft else {
        return true;
    };
    if pool {
        f.fees.pool_ticket = None;
    } else {
        f.fees.ticket = None;
    }
    if !current {
        f.fees = Estimates::default();
        return true;
    }
    let ok = r.kind == "ui.backends.query"
        && r.error.is_none()
        && r.data["question"] == if pool { "mempool" } else { "fees" }
        && r.data["backend"]["name"] == f.fees.server
        && r.data["backend"]["kind"] == "electrum"
        && r.data["backend"]["network"]
            .as_str()
            .is_none_or(|n| n.is_empty() || Some(n) == network)
        && r.data["supported"] == true;
    if pool {
        f.fees.pool = ok.then(|| Pool::parse(&r.data["answer"])).flatten();
        f.fees.pool_at = a.clock;
        return true;
    }
    if ok && let Some(data) = r.data["answer"]["estimates"].as_array() {
        for entry in data {
            if let Some(target @ (1 | 3 | 6 | 12 | 24 | 144)) = entry["target_blocks"].as_u64()
                && let Some(rate) = offered(&entry["sat_per_vb"])
                && !f.fees.targets.iter().any(|(t, _)| *t == target)
            {
                f.fees.targets.push((target, rate));
            }
        }
        f.fees.targets.sort_unstable_by_key(|(target, _)| *target);
        f.fees.fetched_at = a.clock;
    }
    f.fees.failed = f.fees.targets.is_empty();
    true
}

fn choose(a: &mut App, rate: u64) {
    if !quote::composing(a) || !(10..=1000).contains(&rate) {
        return;
    }
    if let Some(f) = &mut a.wallets.detail.draft {
        f.payment.rate = TextEdit::new(intent::localized_rate(rate));
        f.payment.absolute = false;
    }
}

// A logarithmic track gives the lower rates more room. Only integer
// tenths are written back to the editor and sent to the daemon.
fn scale(pos: f32) -> u64 {
    (10. * 100_f32.powf(pos.clamp(0., 1.))).round() as u64
}

fn track(tk: &Tk, rate: u64) -> El {
    let position = (rate as f32 / 10.).log(100.);
    let height = tk.r(1.35);
    let radius = tk.r(0.44);
    let line = |colour| {
        rune::el()
            .h(tk.r(0.19))
            .radius(tk.r(0.1))
            .fill(colour)
            .inert()
    };
    let advance =
        move |a: &mut App, by: i32| choose(a, ((rate as i32) + by.signum()).clamp(10, 1000) as u64);
    row()
        .key("wd-fee-track")
        .w_full()
        .h(height)
        .center_y()
        .role("slider")
        .label(t("connections:draft.rate"))
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .range_value(rate as f64 / 10., 1., 100.)
        .range_step(0.1)
        .a11y_value(format!("{} sat/vB", intent::localized_rate(rate)))
        .on_step(move |a: &mut App, d: i32, _| advance(a, d))
        .on_step_limit(|a: &mut App, last, _| choose(a, if last { 1000 } else { 10 }))
        .on_drag(move |a: &mut App, d: &mut Drag, tx: &mut Tx| {
            if !d.cancelled()
                && d.w > radius * 2.
                && matches!(d.phase, Phase::Down | Phase::Move | Phase::Up)
            {
                choose(a, scale((d.x - radius) / (d.w - 2. * radius)));
                tx.instant();
            }
        })
        .child(line(tk.chart_btc).w(0.).grow(position))
        .child(
            rune::el()
                .size(radius * 2., radius * 2.)
                .radius(radius)
                .fill(tk.fg)
                .inert(),
        )
        .child(line(tk.border).w(0.).grow(1. - position))
}

fn mode(tk: &Tk, f: &Form) -> El {
    segmented(
        tk,
        [false, true]
            .into_iter()
            .map(|fixed| {
                segment(
                    tk,
                    if fixed { "wd-fee-fixed" } else { "wd-fee-rate" },
                    t(if fixed {
                        "connections:draft.fixed"
                    } else {
                        "connections:draft.perVbyte"
                    }),
                    f.payment.absolute == fixed,
                )
                .on_press(move |a: &mut App| {
                    if !quote::composing(a) {
                        return;
                    }
                    let d = &mut a.wallets.detail;
                    if let Some(f) = &mut d.draft {
                        if fixed
                            && f.payment.fixed.text.is_empty()
                            && let Some(sat) = quote::current(f, &d.wallet)
                                .and_then(|q| q.view.as_ref())
                                .and_then(|(v, _)| v["fee_sat"].as_u64())
                        {
                            f.payment.fixed = TextEdit::new(sat.to_string());
                        }
                        f.payment.absolute = fixed;
                    }
                })
            })
            .collect(),
    )
}

pub(super) fn editor(a: &App, tk: &Tk, f: &Form) -> El {
    let p = &f.payment;
    let fixed = p.absolute;
    let key = if fixed {
        "wd-total-fee"
    } else {
        "wd-draft-rate"
    };
    let field = if fixed { &p.fixed } else { &p.rate };
    let label = t(if fixed {
        "connections:draft.fee"
    } else {
        "connections:draft.rate"
    });
    let input = ui::field_frame(tk, key)
        .h(tk.r(2.7))
        .center_y()
        .pr(tk.r(0.7))
        .gap(tk.r(0.35))
        .child(
            compose::amount_field(field, tk.tbase(600.).mono(), fixed)
                .key(format!("{key}-field"))
                .single_line()
                .px(tk.r(0.75))
                .grow(1.)
                .min_w(0.)
                .label(label)
                .color(tk.fg)
                .caret(tk.fg, tk.primary.alpha(0.3))
                .on_edit_opt(move |a: &mut App| {
                    let f = a.wallets.detail.draft.as_mut().filter(|x| {
                        x.review.is_none() && x.pending.is_none() && x.payment.absolute == fixed
                    })?;
                    Some(if fixed {
                        &mut f.payment.fixed
                    } else {
                        &mut f.payment.rate
                    })
                }),
        )
        .child(
            text(if fixed { "sat" } else { "sat/vB" })
                .font(tk.tsm(500.))
                .color(tk.muted_fg),
        );
    let mut pane = col().key("output:fee").w_full().gap(tk.r(0.68)).child(
        row()
            .w_full()
            .center_y()
            .justify_between()
            .flex_wrap()
            .gap(tk.r(0.6))
            .child(crate::ui::ic(
                &I::SLIDERS_HORIZONTAL,
                tk.r(1.12),
                tk.chart_btc,
            ))
            .child(
                workspace::heading(
                    tk,
                    &t(if p.bump.as_ref().is_some_and(accelerate::Plan::child) {
                        if fixed {
                            "connections:bump.childFee"
                        } else {
                            "connections:bump.packageRate"
                        }
                    } else {
                        "connections:draft.networkFee"
                    }),
                )
                .w(0.)
                .grow(1.),
            )
            .child(mode(tk, f)),
    );
    let rate = intent::tenths(&p.rate.text);
    if fixed {
        pane = pane
            .child(input)
            .child(ui::helper(tk, &t("connections:draft.fixedHelp")));
        let max = p.max_fixed_sat();
        if !p.fixed.text.trim().is_empty()
            && intent::amount(&p.fixed.text, false).is_none_or(|n| n > max)
        {
            pane = pane.child(crate::ui::error_line(
                tk,
                crate::i18n::tr("connections:draft.fixedInvalid", &[("limit", &sats(max))]),
            ));
        }
    } else {
        let ticks = row().w_full().justify_between().children(
            [10u64, 20, 50, 100, 250, 500, 1000].into_iter().map(|n| {
                let label = intent::localized_rate(n);
                text(label.clone())
                    .key(format!("wd-rate-{n}"))
                    .label(format!("{label} sat/vB"))
                    .role("button")
                    .focusable(true)
                    .font(tk.txs(if rate == Some(n) { 650. } else { 450. }).mono())
                    .color(if rate == Some(n) { tk.fg } else { tk.muted_fg })
                    .cursor(rune::Cursor::Pointer)
                    .on_press(move |a: &mut App| choose(a, n))
            }),
        );
        let control = col()
            .grow(1.)
            .w(0.)
            .min_w(tk.r(12.))
            .child(track(tk, rate.unwrap_or(10)))
            .child(ticks);
        pane = pane.child(
            row()
                .w_full()
                .center_y()
                .flex_wrap()
                .gap(tk.r(1.15))
                .child(input.w(tk.r(9.4)))
                .child(control),
        );
        if rate.is_none() {
            pane = pane.child(crate::ui::error_line(tk, t("connections:draft.rateHelp")));
        }
    }
    pane = pane.child(panel(a, tk, f));
    if p.bump.is_some() {
        return pane;
    }
    pane.child(
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.48))
            .key("wd-fee-rbf")
            .role("checkbox")
            .checked(!p.no_rbf)
            .label(t("connections:draft.rbf"))
            .help(t("connections:draft.rbfHelp"))
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .child(ui::checkbox_box(tk, !p.no_rbf, true))
            .child(
                text(t("connections:draft.rbf"))
                    .font(tk.tsm(500.))
                    .color(tk.fg),
            )
            .on_press(|a: &mut App| {
                if quote::composing(a)
                    && let Some(f) = &mut a.wallets.detail.draft
                    && f.payment.bump.is_none()
                {
                    f.payment.no_rbf = !f.payment.no_rbf;
                }
            }),
    )
}

// Synthetic scene data only. No ticket, network request or signed proposal.
pub(super) fn example(a: &mut App) {
    let name = "Signet · Demo Electrum";
    a.reads.insert(
        "ui.network.offline".to_owned(),
        Reply {
            kind: "ui.network.offline".to_owned(),
            data: json!({"offline":false,"environment_blocked":false}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        },
    );
    let d = &mut a.wallets.detail;
    if let super::super::Read::Ready(inv) = &mut d.utxos {
        inv["wallet"]["id"] = json!(d.wallet);
        inv["wallet"]["backend"] = json!({"name":name,"kind":"electrum"});
    }
    let Some(f) = &mut d.draft else {
        return;
    };
    let bands = [
        (23.2, 110000),
        (15.1, 185000),
        (9.0, 515000),
        (7.5, 340000),
        (6.1, 560000),
        (5.0, 540000),
        (4.5, 610000),
        (3.1, 500000),
        (2.3, 910000),
        (1.6, 560000),
        (1.0, 580000),
    ];
    let volume: u64 = bands.iter().map(|(_, n)| *n).sum();
    let data = json!({"vsize":volume,"fee_histogram":bands.iter().map(|(r,n)|json!({"min_sat_per_vb":r,"vsize":n})).collect::<Vec<_>>()});
    f.fees = Estimates {
        server: name.to_owned(),
        targets: vec![(1, 90), (3, 50), (6, 20), (12, 17), (24, 13), (144, 10)],
        pool: Pool::parse(&data),
        fetched_at: a.clock,
        pool_at: a.clock,
        request: 1,
        ..Default::default()
    };
}

#[cfg(test)]
mod tests {
    use super::super::page::tests::payment;
    use super::*;
    use crate::app::tests::{answer, inject_ticket};
    use crate::wallets::detail::Read;
    fn form() -> App {
        let mut a = payment();
        scene(&mut a, 0);
        a.wallets.detail.utxos = Read::Ready(
            json!({"wallet":{"id":"w","network":"signet","backend":{"kind":"electrum","name":"treasury"}}}),
        );
        a
    }

    #[test]
    fn opening_the_fee_editor_is_local_and_offline_blocks_even_an_explicit_request() {
        let mut a = form();
        let _ = editor(&a, &a.tk(), a.wallets.detail.draft.as_ref().unwrap());
        ask(&mut a, "other");
        assert!(a.pending.is_empty());
        super::super::page::tests::offline(&mut a);
        ask(&mut a, "treasury");
        assert!(a.pending.is_empty());
        a.reads.remove("ui.network.offline");
        ask(&mut a, "treasury");
        ask(&mut a, "treasury");
        assert_eq!(a.pending.len(), 2);
        assert!(
            a.wallets
                .detail
                .draft
                .as_ref()
                .unwrap()
                .fees
                .ticket
                .is_some()
        );
    }

    #[test]
    fn estimates_are_ephemeral_tied_to_the_backend_and_never_applied_on_arrival() {
        let kind = "ui.backends.query";
        for case in [
            "matching",
            "server",
            "target",
            "switched",
            "offline",
            "wrong_book",
            "wrong_network",
        ] {
            let mut a = form();
            let (id, ticket) = inject_ticket(&mut a, kind, RATE_TAG);
            a.wallets.detail.draft.as_mut().unwrap().fees = Estimates {
                server: "treasury".into(),
                ticket: Some(ticket),
                ..Default::default()
            };
            let mut data = json!({"backend":{"name":"treasury","kind":"electrum","network":"signet"},"question":"fees","supported":true,
                "answer":{"estimates":[{"target_blocks":3,"sat_per_vb":3.11},{"target_blocks":1,"sat_per_vb":201.9}]}});
            match case {
                "server" => data["backend"]["name"] = json!("other"),
                "target" => data["answer"]["estimates"][0]["target_blocks"] = json!(7),
                "switched" => a.wallets.detail.utxos = Read::Loading,
                "offline" => super::super::page::tests::offline(&mut a),
                "wrong_book" => a.book_generation += 1,
                "wrong_network" => data["backend"]["network"] = json!("main"),
                _ => {}
            }
            answer(&mut a, &id, kind, data);
            a.pump();
            assert!(a.read(kind).is_none());
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert_eq!(f.payment.rate.text, "2");
            assert_eq!(f.fees.targets == [(3, 32)], case == "matching", "{case}");
        }
    }

    #[test]
    fn fee_and_pool_tickets_are_independent_and_survive_neither_replacement_nor_offline() {
        let kind = "ui.backends.query";
        for case in [
            "matching",
            "offline",
            "backend",
            "wrong_book",
            "closed",
            "mismatch",
            "wrong_network",
            "swapped",
        ] {
            let mut a = form();
            let (id, ticket) = inject_ticket(&mut a, kind, RATE_TAG);
            let (other, pool_ticket) = inject_ticket(&mut a, kind, POOL_TAG);
            a.wallets.detail.draft.as_mut().unwrap().fees = Estimates {
                server: "treasury".into(),
                ticket: Some(ticket),
                pool_ticket: Some(pool_ticket),
                request: 1,
                ..Default::default()
            };
            let mut data = json!({"backend":{"name":"treasury","kind":"electrum","network":"signet"},"question":"mempool","supported":true,
                "answer":{"vsize":4500,"fee_histogram":[{"min_sat_per_vb":3.11,"vsize":4500}]}});
            match case {
                "offline" => super::super::page::tests::offline(&mut a),
                "backend" => a.wallets.detail.utxos = Read::Loading,
                "wrong_book" => a.book_generation += 1,
                "closed" => scene(&mut a, 0),
                "mismatch" => data["backend"]["name"] = json!("other"),
                "wrong_network" => data["backend"]["network"] = json!("main"),
                "swapped" => data["question"] = json!("fees"),
                _ => {}
            }
            answer(&mut a, &other, kind, data);
            a.pump();
            assert!(a.read(kind).is_none());
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert_eq!(f.fees.pool.is_some(), case == "matching", "{case}");
            assert!(f.fees.targets.is_empty());
            if case == "matching" {
                assert!(f.fees.ticket.is_some() && f.fees.pool_ticket.is_none());
                answer(
                    &mut a,
                    &id,
                    kind,
                    json!({"backend":{"name":"treasury","kind":"electrum","network":"signet"},
                    "question":"fees","supported":true,"answer":{"estimates":[{"target_blocks":3,"sat_per_vb":3.11}]}}),
                );
                a.pump();
                let f = a.wallets.detail.draft.as_ref().unwrap();
                assert!(f.fees.pool.is_some() && f.fees.targets == [(3, 32)]);
                assert_eq!(f.payment.rate.text, "2");
                let fake = json!({"max_vbytes":144,"fee_sat":288});
                assert!(forecast(&a, &a.tk(), f, &fake).is_some());
                a.clock += 601.;
                assert!(
                    forecast(&a, &a.tk(), a.wallets.detail.draft.as_ref().unwrap(), &fake)
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn rate_track_and_estimates_respect_precision_and_caps() {
        assert_eq!(scale(0.), 10);
        assert_eq!(scale(0.5), 100);
        assert_eq!(scale(1.), 1000);
        for n in 10..=1000 {
            assert_eq!(scale((n as f32 / 10.).log(100.)), n);
        }
        for (rate, want) in [
            (json!(1.01), Some(11)),
            (json!(3.0), Some(30)),
            (json!(99.99), Some(1000)),
            (json!(100.01), None),
            (json!(0.1), None),
            (json!(null), None),
            (json!(-1), None),
            (json!("90"), None),
        ] {
            assert_eq!(offered(&rate), want);
        }
    }
}
