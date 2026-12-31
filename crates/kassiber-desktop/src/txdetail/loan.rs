//! Loan marks as entries of the Classify tab's Label dropdown. Unlike the other labels they
//! change the tax treatment, so a pick opens a confirmation below instead of waiting for Save.
//! The transaction's direction decides which side of the loan it is.
use super::{
    Open, actions, collateral,
    draft::{self, s},
};
use crate::app::App;
use crate::custody::components::model::{
    decimal_btc_to_msat, format_custody_msat, msat_to_btc_input,
};
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use rune::{El, col, row, text};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loan {
    Collateral,
    Borrowed,
    /// Another label was picked: the mark goes.
    Off,
}

pub const COLLATERAL: &str = "Loan collateral";
pub const BORROWED: &str = "Borrowed BTC";

/// The transaction's recorded mark.
pub fn marked(app: &App, o: &Open) -> Option<Loan> {
    let mark = super::tabs::loan_of(app, o.id()?)?;
    Some(if s(&mark, "role").starts_with("collateral_") {
        Loan::Collateral
    } else {
        Loan::Borrowed
    })
}

/// The picked change that is not booked yet.
pub fn pending(app: &App, o: &Open) -> Option<Loan> {
    let marked = marked(app, o);
    o.loan_pick.filter(|pick| match pick {
        Loan::Off => marked.is_some(),
        Loan::Borrowed => true,
        pick => marked != Some(*pick),
    })
}

/// Current marks arrived: a pick they already show is done.
pub fn settle(app: &mut App) {
    let done = app
        .detail
        .open
        .as_deref()
        .is_some_and(|o| o.loan_pick.is_some() && pending(app, o).is_none());
    if done && let Some(o) = app.detail.open.as_mut() {
        o.loan_pick = None;
    }
}

fn code(loan: Option<Loan>, o: &Open) -> &str {
    match loan {
        Some(Loan::Collateral) => COLLATERAL,
        Some(Loan::Borrowed) => BORROWED,
        Some(Loan::Off) => &o.loan_label,
        None => &o.draft.label,
    }
}

/// The dropdown's value: the pick, else the recorded mark, else the label.
pub fn current<'a>(app: &App, o: &'a Open) -> &'a str {
    code(pending(app, o).or_else(|| marked(app, o)), o)
}

/// The recorded mark, else the label.
pub fn recorded<'a>(app: &App, o: &'a Open) -> &'a str {
    code(marked(app, o), o)
}

pub fn label_text(code: &str, r: &Value) -> String {
    let incoming = draft::f(r, "amountSat").is_some_and(|n| n > 0.);
    match code {
        COLLATERAL if incoming => t("transactions:collateral.received"),
        COLLATERAL => t("transactions:classification.loanCollateral"),
        BORROWED if incoming => t("transactions:table.row.collateral.principalReceivedAccounting"),
        BORROWED if s(r, "asset") == "BTC" => t("transactions:classify.loanPaymentLabel"),
        BORROWED => t("transactions:table.row.collateral.principalRepaidAccounting"),
        code => draft::label_text(code),
    }
}

pub fn choose(app: &mut App, code: &str) {
    let marked = app.detail.open.as_deref().and_then(|o| marked(app, o));
    let pick = match code {
        COLLATERAL => Some(Loan::Collateral),
        BORROWED => Some(Loan::Borrowed),
        _ => None,
    };
    let Some(o) = app.detail.open.as_mut().filter(|o| !o.busy.loan) else {
        return;
    };
    o.collateral = Default::default();
    o.loan_interest = Default::default();
    match pick {
        // The label underneath stays as it was and shows again once the mark is gone.
        Some(pick) => {
            o.draft.label = o.base.label.clone();
            o.loan_pick = (marked != Some(pick)).then_some(pick);
        }
        None if marked.is_some() => {
            o.loan_label = code.to_owned();
            o.loan_pick = Some(Loan::Off);
        }
        None => {
            o.draft.label = code.to_owned();
            o.loan_pick = None;
        }
    }
    collateral::poll(app);
}

pub(super) fn cancel(app: &mut App) {
    if let Some(o) = app.detail.open.as_mut() {
        o.loan_pick = None;
        o.collateral = Default::default();
    }
}

fn confirm(app: &mut App, serial: u64, pick: Loan, role: Option<&'static str>) {
    let Some(o) = app.detail.open.as_deref() else {
        return;
    };
    if o.serial != serial
        || o.saving
        || o.busy.loan
        || pending(app, o) != Some(pick)
        || (marked(app, o) == Some(Loan::Collateral)
            && o.record.as_ref().is_some_and(|r| s(r, "asset") == "BTC"))
        || o.record
            .as_ref()
            .is_none_or(|r| refused(app, o, pick, r).is_some())
    {
        return;
    }
    let interest = if role == Some("principal-repaid")
        && o.record.as_ref().is_some_and(|r| s(r, "asset") == "BTC")
    {
        if app.prefs.hide_sensitive()
            || app.locked
            || o.generation != Some(app.book_generation)
            || o.scope.as_ref() != Some(&app.expected_scope())
        {
            return;
        }
        let Some((principal, interest)) = split(o) else {
            return;
        };
        Some((principal + interest, interest))
    } else {
        None
    };
    actions::loan_mark(app, role, interest);
}

/// The mark is gone: the label picked in its place moves in, and is saved unless other edits
/// wait for Save. A parked panel shows it as an unsaved change.
pub(super) fn unmarked(app: &mut App, to: &super::Target) {
    let Some(o) = super::panel_mut(app, to).filter(|o| o.loan_pick == Some(Loan::Off)) else {
        return;
    };
    o.loan_pick = None;
    o.draft.label = o.loan_label.clone();
    let dirty = o.dirty();
    let save = dirty.label && dirty.count == 1;
    if save
        && app
            .detail
            .open
            .as_ref()
            .is_some_and(|o| o.serial == to.panel)
    {
        actions::save(app, false, false);
    }
}

pub(super) fn panel(tk: &Tk, title: String) -> El {
    panel_frame(tk).child(text(title).font(tk.tsm(600.0)).color(tk.fg).wrap())
}

pub(super) fn panel_frame(tk: &Tk) -> El {
    col()
        .key("txd-loan-panel")
        .w_full()
        .gap(tk.r(0.5))
        .padding(tk.r(0.75))
        .radius(tk.r(0.625))
        .border(1.0, tk.border)
}

pub(super) fn hint(tk: &Tk, msg: String) -> El {
    text(msg)
        .font(tk.txs(400.0))
        .color(tk.muted_fg)
        .w_full()
        .wrap()
}

/// Why the pick cannot be booked here. Bitcoin collateral has more reasons of its own.
fn refused(app: &App, o: &Open, pick: Loan, r: &Value) -> Option<&'static str> {
    // Both sides of a linked transfer or swap are the user's own: no loan on either.
    if pick != Loan::Off && super::label::linked(r) {
        return Some("transactions:collateral.blockedLinked");
    }
    // A plain mark keeps the old mark's loan: borrowed coins would quietly top up a pledge.
    // Bitcoin's review picks the loan itself.
    (pick == Loan::Collateral && s(r, "asset") != "BTC" && marked(app, o).is_some())
        .then_some("transactions:collateral.blockedBorrowed")
}

/// Accept a decimal in either display locale. Never round a sub-msat value.
fn split(o: &Open) -> Option<(i128, i128)> {
    let payment = s(o.record.as_ref()?, "paymentMsat").parse::<i64>().ok()? as i128;
    let input = o.loan_interest.text.trim();
    let interest = if input.is_empty() {
        0
    } else {
        if input.len() > 32
            || !input
                .bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b','))
        {
            return None;
        }
        let number = input.replace(',', ".");
        if number.split_once('.').is_some_and(|(_, f)| f.len() > 11) {
            return None;
        }
        decimal_btc_to_msat(&number)?
    };
    (payment > 0 && interest <= payment).then_some((payment - interest, interest))
}

fn repayment(tk: &Tk, o: &Open) -> El {
    let label = t("transactions:classify.loanInterest");
    let input = rune_kit::TextInput::new(&o.loan_interest)
        .label(label.clone())
        .placeholder("0")
        .height(tk.r(2.25))
        .text_style(tk.tsm(400.))
        .on_edit(|a: &mut App| &mut a.detail.open.as_mut().unwrap().loan_interest)
        .build(&super::widgets::form_kit(tk))
        .key("txd-loan-interest")
        .w_full();
    let preview = match split(o) {
        Some((principal, _)) => hint(
            tk,
            tr(
                "transactions:classify.loanPrincipal",
                &[("amount", &format_custody_msat(principal, "BTC"))],
            ),
        ),
        None => text(t("transactions:classify.loanInterestInvalid"))
            .font(tk.txs(400.))
            .color(tk.destructive)
            .wrap()
            .w_full(),
    };
    col()
        .w_full()
        .gap(tk.r(0.25))
        .child(hint(tk, label))
        .child(input)
        .child(preview)
}

fn recorded_payment(tk: &Tk, o: &Open, mark: &Value) -> El {
    let summary = if mark["interest_msat"].is_string() {
        tr(
            "transactions:classify.loanSplit",
            &[
                ("principal", &msat_to_btc_input(&mark["principal_msat"])),
                ("interest", &msat_to_btc_input(&mark["interest_msat"])),
            ],
        )
    } else {
        t("transactions:classify.loanRepaidEffect")
    };
    let serial = o.serial;
    row()
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .child(hint(tk, summary).w(0.).grow(1.))
        .child(
            button(
                tk,
                "txd-loan-edit",
                Variant::Outline,
                Size::Sm,
                None,
                &t("transactions:classify.loanEdit"),
                !o.busy.loan,
            )
            .on_press(move |app: &mut App| {
                let Some(o) = app
                    .detail
                    .open
                    .as_deref()
                    .filter(|o| o.serial == serial && !o.busy.loan)
                else {
                    return;
                };
                let Some(mark) = o.id().and_then(|id| super::tabs::loan_of(app, id)) else {
                    return;
                };
                let o = app.detail.open.as_mut().unwrap();
                o.loan_interest = rune::TextEdit::new(msat_to_btc_input(&mark["interest_msat"]));
                o.loan_pick = Some(Loan::Borrowed);
            }),
        )
}

/// What the dropdown's loan entries need below it: a confirmation, a reason, or the state.
pub fn view(app: &App, tk: &Tk, o: &Open, r: &Value, footer: &mut Option<El>) -> Option<El> {
    let incoming = draft::f(r, "amountSat").unwrap_or(0.0) >= 0.0;
    let bitcoin = s(r, "asset") == "BTC";
    let Some(pick) = pending(app, o) else {
        // Collateral shows its balance; an unmarked receipt may be offered as a return.
        let review = (marked(app, o) != Some(Loan::Borrowed))
            .then(|| collateral::view(app, tk, o, r, footer))
            .flatten();
        return review.or_else(|| {
            let mark = super::tabs::loan_of(app, o.id()?)?;
            if bitcoin
                && !incoming
                && marked(app, o) == Some(Loan::Borrowed)
                && !app.prefs.hide_sensitive()
                && r["paymentMsat"].is_string()
            {
                return Some(recorded_payment(tk, o, &mark));
            }
            Some(hint(tk, super::linked::role_label(s(&mark, "role"))).key("txd-loan-role"))
        });
    };
    if let Some(reason) = refused(app, o, pick, r) {
        return Some(hint(tk, t(reason)));
    }
    if bitcoin && (pick == Loan::Collateral || marked(app, o) == Some(Loan::Collateral)) {
        return match collateral::unavailable(app, o, r) {
            Some(reason) => Some(hint(tk, t(reason))),
            None => collateral::view(app, tk, o, r, footer),
        };
    }
    let outgoing = bitcoin && !incoming && pick == Loan::Borrowed;
    if outgoing && (app.prefs.hide_sensitive() || !r["paymentMsat"].is_string()) {
        return Some(hint(tk, t("transactions:classify.loanUnavailable")));
    }
    let (role, title, effect, action) = match (pick, incoming) {
        (Loan::Off, _) => (
            None,
            t("transactions:table.row.collateral.unmark"),
            "transactions:classify.loanOffEffect",
            "transactions:table.row.collateral.unmark",
        ),
        (Loan::Collateral, _) => (
            Some(if incoming { "returned" } else { "collateral" }),
            super::linked::role_label(if incoming {
                "collateral_release"
            } else {
                "collateral_lock"
            }),
            "transactions:classify.loanCollateralEffect",
            "transactions:collateral.confirm",
        ),
        (Loan::Borrowed, true) => (
            Some("principal-received"),
            super::linked::role_label("loan_principal_received"),
            "transactions:classify.loanReceivedEffect",
            "transactions:collateral.confirm",
        ),
        (Loan::Borrowed, false) => (
            Some("principal-repaid"),
            t("transactions:classify.loanPayment"),
            if outgoing {
                "transactions:classify.loanInterestEffect"
            } else {
                "transactions:classify.loanRepaidEffect"
            },
            "transactions:collateral.confirm",
        ),
    };
    let serial = o.serial;
    Some(
        panel(tk, title)
            .children(outgoing.then(|| repayment(tk, o)))
            .child(hint(tk, t(effect)))
            .child(
                row()
                    .gap(tk.r(0.5))
                    .flex_wrap()
                    .child(
                        button(
                            tk,
                            "txd-loan-back",
                            Variant::Ghost,
                            Size::Sm,
                            None,
                            &t("transactions:collateral.cancel"),
                            !o.busy.loan,
                        )
                        .on_press(cancel),
                    )
                    .child(
                        button(
                            tk,
                            "txd-loan-confirm",
                            if pick == Loan::Off {
                                Variant::Destructive
                            } else {
                                Variant::Default
                            },
                            Size::Sm,
                            None,
                            &t(action),
                            !o.busy.loan && !o.saving && (!outgoing || split(o).is_some()),
                        )
                        .on_press(move |a: &mut App| confirm(a, serial, pick, role)),
                    ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject_ticket, quiet_app};
    use crate::txdetail::Tab;
    use serde_json::json;

    fn show(app: &mut App, kind: &str, sats: i64, loans: Vec<Value>) {
        app.onboarding.identity = Some(Default::default());
        app.navigate("/transactions");
        let mut o = Open::new("one", Tab::Classify, vec![]);
        o.record = Some(
            json!({"id":"one","asset":"BTC","amountSat":sats,"paymentMsat":(sats.abs()*1000).to_string(),"type":kind}),
        );
        o.loading = false;
        o.generation = Some(app.book_generation);
        o.scope = Some(app.expected_scope());
        app.detail.open = Some(Box::new(o));
        app.detail.loans = Some(loans);
        app.detail.loans_generation = app.book_generation;
    }

    fn sent(app: &App, kind: &str) -> Vec<String> {
        app.pending
            .iter()
            .filter(|(_, (_, sent, _))| sent == kind)
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn open(app: &App) -> &Open {
        app.detail.open.as_deref().unwrap()
    }

    #[test]
    fn repayments_accept_only_exact_interest_within_the_payment() {
        let mut app = quiet_app();
        show(&mut app, "Send", -1000, vec![]);
        choose(&mut app, BORROWED);
        let serial = open(&app).serial;
        assert_eq!(split(open(&app)), Some((1_000_000, 0)));
        for amount in [
            "-1",
            "1e-8",
            ".",
            "0.000000000001",
            "0.00001000001",
            "1,0.0",
        ] {
            app.detail.open.as_mut().unwrap().loan_interest.text = amount.into();
            assert_eq!(split(open(&app)), None);
            confirm(&mut app, serial, Loan::Borrowed, Some("principal-repaid"));
        }
        assert!(sent(&app, "ui.loans.mark").is_empty());
        app.detail.open.as_mut().unwrap().loan_interest.text = "0,00000000001".into();
        assert_eq!(split(open(&app)), Some((999_999, 1)));
        app.detail.open.as_mut().unwrap().loan_interest.text = "0.00001".into();
        assert_eq!(split(open(&app)), Some((0, 1_000_000)));
        app.book_generation += 1;
        confirm(&mut app, serial, Loan::Borrowed, Some("principal-repaid"));
        assert!(sent(&app, "ui.loans.mark").is_empty());
        cancel(&mut app);
        choose(&mut app, BORROWED);
        assert_eq!(split(open(&app)), Some((1_000_000, 0)));
    }

    #[test]
    fn a_refused_collateral_label_says_why() {
        let size = (460., 900.);
        let spec = rune::AppSpec::new("classify", size, quiet_app, |a, _| {
            let o = a.detail.open.as_ref().unwrap();
            crate::txdetail::tabs::classify(
                a,
                &a.tk(),
                o,
                o.record.as_ref().unwrap(),
                &mut Vec::new(),
                &mut None,
            )
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        let pledge = json!({"transaction_id":"pledge","role":"collateral_lock"});
        for (kind, sats, loans, reason) in [
            ("Send", -1000, vec![], None),
            ("LN payment", -1000, vec![], None),
            ("Transfer", -1000, vec![], None),
            ("Receive", 1000, vec![pledge], None),
            ("Receive", 1000, vec![], Some("blockedReturn")),
            ("Channel open", -1000, vec![], Some("blockedKind")),
        ] {
            rt.update(|app, _| {
                show(app, kind, sats, loans);
                choose(app, COLLATERAL);
            });
            assert_eq!(current(&rt.state, open(&rt.state)), COLLATERAL);
            assert_eq!(
                open(&rt.state).collateral.ticket.is_some(),
                reason.is_none(),
                "{kind} {sats}"
            );
            rt.frame(1. / 60.);
            rt.invalidate();
            rt.frame(1. / 60.);
            let tree = rt.accessibility_json().to_string();
            for key in ["blockedKind", "blockedReturn"] {
                assert_eq!(
                    tree.contains(&t(&format!("transactions:collateral.{key}"))),
                    reason == Some(key),
                    "{kind} {key}"
                );
            }
        }
    }

    #[test]
    fn a_pick_books_nothing_until_confirmed_and_another_label_removes_the_mark() {
        let mut app = quiet_app();
        show(&mut app, "Send", -1000, vec![]);
        let serial = open(&app).serial;
        choose(&mut app, BORROWED);
        assert_eq!(open(&app).dirty().count, 0);
        confirm(&mut app, serial, Loan::Off, None);
        confirm(
            &mut app,
            serial + 1,
            Loan::Borrowed,
            Some("principal-repaid"),
        );
        // Linked meanwhile: neither side of a transfer can be a loan.
        let pair = json!({"id":"pair"});
        app.detail.open.as_mut().unwrap().record.as_mut().unwrap()["pair"] = pair;
        confirm(&mut app, serial, Loan::Borrowed, Some("principal-repaid"));
        app.detail.open.as_mut().unwrap().record.as_mut().unwrap()["pair"] = Value::Null;
        assert!(sent(&app, "ui.loans.mark").is_empty());
        confirm(&mut app, serial, Loan::Borrowed, Some("principal-repaid"));
        confirm(&mut app, serial, Loan::Borrowed, Some("principal-repaid"));
        assert_eq!(sent(&app, "ui.loans.mark").len(), 1);

        // Marked: the same entry is no change, another label takes the mark's place.
        let mark = json!({"transaction_id":"one","role":"loan_principal_repaid"});
        show(&mut app, "Send", -1000, vec![mark]);
        let serial = open(&app).serial;
        assert_eq!(current(&app, open(&app)), BORROWED);
        choose(&mut app, "Expense");
        assert_eq!(current(&app, open(&app)), "Expense");
        assert_eq!(
            open(&app).dirty().count,
            0,
            "no Save beside the confirmation"
        );
        choose(&mut app, BORROWED);
        assert_eq!(pending(&app, open(&app)), None);
        assert_eq!(open(&app).dirty().count, 0);
        choose(&mut app, "Expense");
        confirm(&mut app, serial, Loan::Off, None);
        assert_eq!(sent(&app, "ui.loans.unmark").len(), 1);
        // The label waits for the mark to go, so a failure changes neither.
        assert!(sent(&app, "ui.transactions.metadata.update").is_empty());
        let to = crate::txdetail::Target {
            panel: serial,
            tx: "one".into(),
            key: Value::Null,
        };
        unmarked(&mut app, &to);
        assert_eq!(sent(&app, "ui.transactions.metadata.update").len(), 1);

        // The panel shows, offers and confirms the same next to any page.
        for page in ["/overview", "/review"] {
            let mark = json!({"transaction_id":"one","role":"collateral_lock"});
            show(&mut app, "Send", -1000, vec![mark]);
            app.navigate(page);
            assert_eq!(current(&app, open(&app)), COLLATERAL, "{page}");
            choose(&mut app, BORROWED);
            assert_eq!(pending(&app, open(&app)), Some(Loan::Borrowed), "{page}");
        }
    }

    #[test]
    fn a_single_booking_goes_straight_to_its_confirmation() {
        for count in [1, 2] {
            let mut app = quiet_app();
            show(&mut app, "Send", -1000, vec![]);
            choose(&mut app, COLLATERAL);
            assert_eq!(sent(&app, "ui.loans.review").len(), 1);
            // Tests have no daemon: answer a request of our own instead.
            let (id, ticket) = inject_ticket(&mut app, "ui.loans.review", "txd.collateral");
            app.detail.open.as_mut().unwrap().collateral.ticket = Some(ticket);
            let choices: Vec<_> = (0..count)
                .map(|i| json!({"plan_digest": format!("d{i}"), "after_msat": "1"}))
                .collect();
            answer(
                &mut app,
                &id,
                "ui.loans.review",
                json!({"transaction":"one","send":true,"amount_msat":"1","choices":choices}),
            );
            app.pump();
            assert_eq!(open(&app).collateral.picked(), count == 1);
            assert!(sent(&app, "ui.loans.apply").is_empty());
        }
    }

    #[test]
    fn saving_other_edits_keeps_the_panel_and_its_open_pick() {
        let mut app = quiet_app();
        show(&mut app, "Send", -1000, vec![]);
        app.detail.open.as_mut().unwrap().draft.note = "why".into();
        choose(&mut app, BORROWED);
        actions::save(&mut app, true, false);
        let id = sent(&app, "ui.transactions.metadata.update").pop().unwrap();
        answer(&mut app, &id, "ui.transactions.metadata.update", json!({}));
        app.pump();
        assert_eq!(pending(&app, open(&app)), Some(Loan::Borrowed));
    }

    #[test]
    fn another_assets_borrowed_mark_is_removed_before_it_is_collateral() {
        let mut app = quiet_app();
        let mark = json!({"transaction_id":"one","role":"loan_principal_repaid"});
        show(&mut app, "Send", -1000, vec![mark]);
        app.detail.open.as_mut().unwrap().record.as_mut().unwrap()["asset"] = json!("LBTC");
        let serial = open(&app).serial;
        choose(&mut app, COLLATERAL);
        confirm(&mut app, serial, Loan::Collateral, Some("collateral"));
        assert!(sent(&app, "ui.loans.mark").is_empty());
    }
}
