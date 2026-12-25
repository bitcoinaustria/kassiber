//! The Classify tab's label list: what fits the transaction, in fixed groups, and the rest one
//! row further. A label only helps to filter; no tax calculation reads it. So a label that
//! sounds like a tax treatment says where that is really decided.
use super::{
    Open, Select, Tab,
    draft::{self, Flow, f, opt_s, s},
    loan::{self, BORROWED, COLLATERAL},
    widgets,
};
use crate::app::App;
use crate::i18n::t;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use rune::{El, row};
use serde_json::Value;

/// The order never changes, so each label keeps its place.
const GROUPS: [&[&str]; 3] = [
    &[
        "Income",
        "Expense",
        "Merchant payment",
        "Fee",
        "Gift",
        "Transfer",
        "Swap",
    ],
    &[COLLATERAL, BORROWED],
    &["Unlabeled", "Review", "Other"],
];

/// Kinds already booked as income. Any other kind, also an unknown one, gets the reminder.
const INCOME_KINDS: [&str; 11] = [
    "income",
    "routing_income",
    "wages",
    "mining",
    "mining_reward",
    "staking",
    "interest",
    "lending_interest",
    "airdrop",
    "hardfork",
    "hard_fork",
];

/// Linked to another transaction. `internal` alone is no link: an import can call an unlinked
/// row a transfer.
pub(super) fn linked(r: &Value) -> bool {
    !r["pair"].is_null()
}

fn fits(r: &Value, code: &str) -> bool {
    // An unknown or zero amount rules nothing out.
    let amount = f(r, "amountSat").unwrap_or(0.0);
    let (incoming, outgoing) = (amount >= 0.0, amount <= 0.0);
    let linked = linked(r);
    match code {
        "Unlabeled" | "Other" => true,
        "Income" => incoming && !linked,
        "Expense" => outgoing && !linked,
        "Fee" => outgoing || linked,
        "Transfer" => draft::flow(r) == Flow::Transfer,
        "Swap" => draft::flow(r) == Flow::Swap,
        // The review status says the same, right beside this list.
        "Review" => false,
        _ => !linked,
    }
}

/// The listed labels per group, and whether any is left out. What is set or picked always
/// stays, and so does the saved label a pick can go back to.
fn groups(app: &App, o: &Open, r: &Value) -> (Vec<Vec<&'static str>>, bool) {
    let keep = [
        loan::current(app, o),
        loan::recorded(app, o),
        &o.draft.label,
        &o.base.label,
    ];
    let mut hidden = false;
    let groups = GROUPS
        .iter()
        .map(|group| {
            group
                .iter()
                .copied()
                .filter(|code| {
                    // Only the Transactions page wires loan marking.
                    if [COLLATERAL, BORROWED].contains(code) && !super::host_loans(app) {
                        return false;
                    }
                    let shown = o.labels_all || keep.contains(code) || fits(r, code);
                    hidden |= !shown;
                    shown
                })
                .collect::<Vec<_>>()
        })
        .filter(|group| !group.is_empty())
        .collect();
    (groups, hidden)
}

pub fn help(app: &App) -> String {
    t(if super::host_loans(app) {
        "transactions:classify.labelHint"
    } else {
        "transactions:classify.labelHintPlain"
    })
}

pub fn menu(app: &App, tk: &Tk, o: &Open, r: &Value, layer: &mut Vec<El>) {
    if o.select != Some(Select::Label) {
        return;
    }
    let (groups, hidden) = groups(app, o, r);
    let groups = groups
        .into_iter()
        .map(|group| {
            group
                .into_iter()
                .map(|code| (code.to_owned(), loan::label_text(code)))
                .collect()
        })
        .collect();
    let current = loan::current(app, o).to_owned();
    let focus = format!("txd-label-opt-{current}");
    let more = hidden.then(|| {
        let press = move |a: &mut App, tx: &mut rune::Tx| {
            if let Some(o) = a.detail.open.as_mut() {
                o.labels_all = true;
            }
            // The row that was pressed is gone: stay in the list, on its value.
            tx.focus(&focus, tx.by_keys());
        };
        (t("transactions:classify.showAllLabels"), press)
    });
    widgets::select_menu_groups(tk, layer, "txd-label", groups, &current, more, loan::choose);
}

/// Where the tax treatment is decided when the label only sounds like one.
fn decided_in(app: &App, o: &Open, r: &Value) -> Option<Tab> {
    if o.draft.excluded
        || loan::pending(app, o)
            .or_else(|| loan::marked(app, o))
            .is_some()
    {
        return None;
    }
    let incoming = f(r, "amountSat").unwrap_or(0.0) >= 0.0;
    let kind = o
        .draft
        .kind
        .clone()
        .or_else(|| opt_s(r, "kind"))
        .unwrap_or_default()
        .to_lowercase();
    match o.draft.label.as_str() {
        "Transfer" | "Swap" if !linked(r) && s(r, "type") != "Swap" => Some(Tab::Linked),
        "Gift" if !linked(r) && !matches!(kind.as_str(), "gift" | "donation") => Some(Tab::Tax),
        "Income" | "Merchant payment"
            if incoming && !linked(r) && !INCOME_KINDS.contains(&kind.as_str()) =>
        {
            Some(Tab::Tax)
        }
        _ => None,
    }
}

pub fn note(app: &App, tk: &Tk, o: &Open, r: &Value) -> Option<El> {
    let tab = decided_in(app, o, r)?;
    let (text, open) = if tab == Tab::Linked {
        (
            "transactions:classify.labelOnlyLinked",
            "transactions:classify.openLinked",
        )
    } else {
        (
            "transactions:classify.labelOnlyTax",
            "transactions:classify.openTax",
        )
    };
    Some(
        row()
            .key("txd-label-note")
            .w_full()
            .gap(tk.r(0.75))
            .center_y()
            .child(loan::hint(tk, t(text)).w(0.).grow(1.0).min_w(0.0))
            .child(
                button(
                    tk,
                    "txd-label-note-open",
                    Variant::Outline,
                    Size::Xs,
                    None,
                    &t(open),
                    true,
                )
                .on_press(move |a: &mut App| {
                    if let Some(o) = a.detail.open.as_mut() {
                        o.set_select(None);
                        o.tab = tab;
                    }
                }),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::quiet_app;
    use serde_json::json;

    fn show(app: &mut App, row: Value) {
        app.onboarding.identity = Some(Default::default());
        app.navigate("/transactions");
        let mut o = Open::new("one", Tab::Classify, vec![]);
        o.base = draft::baseline(&row);
        o.draft = o.base.clone();
        o.record = Some(row);
        app.detail.open = Some(Box::new(o));
        app.detail.loans = Some(vec![]);
    }

    fn row_of(sats: Option<i64>, kind: &str) -> Value {
        json!({"id":"one","asset":"BTC","amountSat":sats,"type":kind,"tags":[]})
    }

    fn listed(app: &App) -> (Vec<Vec<&'static str>>, bool) {
        let o = app.detail.open.as_deref().unwrap();
        groups(app, o, o.record.as_ref().unwrap())
    }

    fn open(app: &mut App) -> &mut Open {
        app.detail.open.as_mut().unwrap()
    }

    #[test]
    fn the_direction_picks_the_labels_and_nothing_is_out_of_reach() {
        let loans = vec![COLLATERAL, BORROWED];
        let rest = vec!["Unlabeled", "Other"];
        let mut app = quiet_app();
        show(&mut app, row_of(Some(-1000), "Withdrawal"));
        let out = vec!["Expense", "Merchant payment", "Fee", "Gift"];
        assert_eq!(listed(&app), (vec![out, loans.clone(), rest.clone()], true));
        show(&mut app, row_of(Some(1000), "Deposit"));
        let into = vec!["Income", "Merchant payment", "Gift"];
        assert_eq!(listed(&app), (vec![into, loans, rest.clone()], true));
        // A linked transfer or swap is neither income nor a loan.
        let mut transfer = row_of(Some(-10), "Transfer");
        transfer["internal"] = json!(true);
        // An import's word alone links nothing: such a row keeps every choice.
        show(&mut app, transfer.clone());
        let unlinked = listed(&app).0.concat();
        assert!(
            ["Expense", "Transfer", BORROWED]
                .iter()
                .all(|c| unlinked.contains(c))
        );
        loan::choose(&mut app, "Transfer");
        let o = app.detail.open.as_deref().unwrap();
        assert_eq!(decided_in(&app, o, &transfer), Some(Tab::Linked));
        transfer["pair"] = json!({"id":"pair"});
        show(&mut app, transfer);
        assert_eq!(listed(&app).0, vec![vec!["Fee", "Transfer"], rest.clone()]);
        let mut swap = row_of(Some(-1000), "Swap");
        swap["pair"] = json!({"id":"pair"});
        show(&mut app, swap);
        assert_eq!(listed(&app).0, vec![vec!["Fee", "Swap"], rest]);
        // Without an amount the direction is unknown: both sides stay.
        show(&mut app, row_of(None, "Withdrawal"));
        let both = listed(&app).0.concat();
        assert!(both.contains(&"Income") && both.contains(&"Expense"));

        // Every label the app knows is listed once all are shown, on any transaction.
        open(&mut app).labels_all = true;
        let (all, hidden) = listed(&app);
        let all = all.concat();
        assert!(!hidden && all.len() == draft::LABELS.len() + 2);
        assert!(draft::LABELS.iter().all(|(code, _)| all.contains(code)));
        // The next opening starts short again.
        open(&mut app).set_select(None);
        assert!(listed(&app).1);
    }

    #[test]
    fn a_label_that_is_set_stays_listed_even_against_the_direction() {
        let mut app = quiet_app();
        let mut row = row_of(Some(-1000), "Withdrawal");
        row["tags"] = json!(["Income", "Loan collateral"]);
        show(&mut app, row);
        assert!(listed(&app).0.concat().contains(&"Income"));
        // After another pick the saved one can still be taken back.
        loan::choose(&mut app, "Review");
        let codes = listed(&app).0.concat();
        assert!(codes.contains(&"Income") && codes.contains(&"Review"));
        // A mark on a transaction linked since stays visible, so it can be removed.
        let mut row = row_of(Some(-1000), "Transfer");
        row["pair"] = json!({"id":"pair"});
        show(&mut app, row);
        app.detail.loans = Some(vec![
            json!({"transaction_id":"one","role":"collateral_lock"}),
        ]);
        let codes = listed(&app).0.concat();
        assert!(codes.contains(&COLLATERAL) && !codes.contains(&BORROWED));
        // Pages without loan marking never list it.
        app.navigate("/overview");
        open(&mut app).labels_all = true;
        assert!(!listed(&app).0.concat().contains(&COLLATERAL));
    }

    #[test]
    fn a_label_never_passes_for_the_tax_treatment() {
        let cases = [
            ("Transfer", -1000, "withdrawal", Some(Tab::Linked)),
            ("Swap", 1000, "deposit", Some(Tab::Linked)),
            ("Gift", -1000, "withdrawal", Some(Tab::Tax)),
            ("Gift", -1000, "donation", None),
            ("Income", 1000, "deposit", Some(Tab::Tax)),
            ("Income", 1000, "unclassified_movement", Some(Tab::Tax)),
            ("Income", 1000, "lnd_invoice", Some(Tab::Tax)),
            ("Income", 1000, "staking", None),
            ("Gift", 1000, "deposit", Some(Tab::Tax)),
            ("Merchant payment", 1000, "deposit", Some(Tab::Tax)),
            ("Merchant payment", -1000, "withdrawal", None),
            ("Expense", -1000, "withdrawal", None),
            ("Other", 1000, "deposit", None),
        ];
        let mut app = quiet_app();
        for (label, sats, kind, tab) in cases {
            let mut row = row_of(Some(sats), "Withdrawal");
            row["kind"] = json!(kind);
            show(&mut app, row.clone());
            loan::choose(&mut app, label);
            let o = app.detail.open.as_deref().unwrap();
            assert_eq!(decided_in(&app, o, &row), tab, "{label} {kind}");
            // Linked, excluded and reviewed transactions need no reminder.
            let mut paired = row.clone();
            paired["pair"] = json!({"id":"pair"});
            assert_eq!(decided_in(&app, o, &paired), None, "{label} linked");
            open(&mut app).draft.excluded = true;
            let o = app.detail.open.as_deref().unwrap();
            assert_eq!(decided_in(&app, o, &row), None, "{label} excluded");
        }
        // The kind picked under Tax counts before it is saved.
        let row = row_of(Some(-1000), "Withdrawal");
        show(&mut app, row.clone());
        loan::choose(&mut app, "Gift");
        open(&mut app).draft.kind = Some("gift".into());
        let o = app.detail.open.as_deref().unwrap();
        assert_eq!(decided_in(&app, o, &row), None);
    }
}
