//! Book-wide BTC collateral. The transaction table's period, filters and
//! pagination never enter the reconciliation or the choice of a drill-down.
use std::collections::HashMap;

use crate::app::{App, Reply, Ticket};
use crate::custody::model::msat_btc;
use crate::i18n::{t, tc};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button_trailing};
use crate::{format, icons as I, txdetail, ui};
use rune::{Cx, El, col, row, text};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub(super) struct Group {
    transaction: String,
    pub name: Option<String>,
    #[serde(skip)]
    ambiguous: bool,
    date: String,
    payments: usize,
    #[serde(default)]
    pub history: Vec<Payment>,
    remaining_msat: Option<String>,
    status: String,
}

impl Group {
    fn name(&self) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| t("transactions:loans.unnamed"))
    }

    fn date_label(&self) -> String {
        let date = format::Day::parse(&self.date)
            .map(|d| d.long_ui())
            .unwrap_or_else(|| "—".into());
        if self.ambiguous {
            format!("{date} · {}", format::compact_id(&self.transaction))
        } else {
            date
        }
    }

    pub fn label(&self) -> String {
        if self.ambiguous {
            format!("{} · {}", self.name(), self.date_label())
        } else {
            self.name()
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Payment {
    pub transaction: String,
    pub kind: Kind,
}

#[derive(Clone, Copy, Deserialize, Hash, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Initial,
    Topup,
    Return,
}

impl Kind {
    pub fn label(self) -> String {
        t(match self {
            Self::Initial => "transactions:collateral.initial",
            Self::Topup => "transactions:collateral.added",
            Self::Return => "transactions:collateral.returned",
        })
    }
}

#[derive(Hash)]
pub(super) struct Mark {
    pub role: String,
    pub interest: bool,
}

#[derive(Default)]
pub(super) struct Loans {
    pub version: u64,
    pub marks: HashMap<String, Mark>,
    pub open: bool,
    pub groups: Vec<Group>,
    pub positions: HashMap<String, (usize, usize)>,
    generation: Option<u64>,
    scope: Value,
    ticket: Option<Ticket>,
}

impl Loans {
    pub fn invalidate(&mut self) {
        self.version = super::next_version();
        self.positions.clear();
        self.marks.clear();
        self.groups.clear();
        self.generation = None;
        self.ticket = None;
    }

    pub fn payment(&self, id: &str) -> Option<(&Group, Kind)> {
        let &(group, leg) = self.positions.get(id)?;
        let g = &self.groups[group];
        Some((g, g.history[leg].kind))
    }

    pub fn caption(&self, id: &str) -> Option<String> {
        let (g, kind) = self.payment(id)?;
        Some(format!("{} · {}", g.label(), kind.label()))
    }

    fn load_groups(&mut self, data: &Value) {
        self.version = super::next_version();
        self.groups = Vec::deserialize(data).unwrap_or_default();
        self.positions.clear();
        let mut names = HashMap::new();
        for g in &self.groups {
            *names.entry(g.name.clone()).or_insert(0) += 1;
        }
        for (i, group) in self.groups.iter_mut().enumerate() {
            group.ambiguous = group.name.is_none() || names[&group.name] > 1;
            for (j, leg) in group.history.iter().enumerate() {
                self.positions.insert(leg.transaction.clone(), (i, j));
            }
        }
    }

    fn current(&self, app: &App) -> bool {
        self.generation == Some(app.book_generation) && self.scope == app.expected_scope()
    }
}

pub(super) fn poll(app: &mut App) -> bool {
    if app.txs.loans.current(app) || app.locked || app.switching() {
        return false;
    }
    let scope = app.expected_scope();
    if ["workspace_id", "profile_id"]
        .iter()
        .any(|key| scope[key].as_str().is_none_or(str::is_empty))
    {
        return false;
    }
    let ticket = app.send_ticket(
        "ui.loans.list",
        json!({"overview":true,"expected_scope":scope}),
        "txs.loans",
    );
    let previous = &app.txs.loans;
    app.txs.loans = Loans {
        open: previous.open && previous.scope == scope,
        generation: Some(app.book_generation),
        ticket: Some(ticket),
        scope,
        ..Default::default()
    };
    true
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    let loans = &app.txs.loans;
    if !loans.current(app)
        || !loans
            .ticket
            .as_ref()
            .is_some_and(|ticket| ticket.answers(app))
    {
        return;
    }
    let loans = &mut app.txs.loans;
    loans.ticket = None;
    if r.error.is_some() {
        return;
    }
    for mark in r.data["marks"].as_array().into_iter().flatten() {
        if let (Some(id), Some(role)) = (mark["transaction_id"].as_str(), mark["role"].as_str()) {
            loans.marks.insert(
                id.into(),
                Mark {
                    role: role.into(),
                    interest: mark["has_interest"] == true || role == "loan_interest_paid",
                },
            );
        }
    }
    loans.load_groups(&r.data["groups"]);
    loans.open &= !loans.groups.is_empty();
}

pub(super) fn available(app: &App) -> bool {
    !app.txs.loans.groups.is_empty()
        && !app.prefs.hide_sensitive()
        && !app.locked
        && !app.switching()
        && app.txs.loans.current(app)
}

fn visible(app: &App) -> bool {
    available(app) && !app.txs.timeline.open && !app.txs.expanded
}

pub(super) fn toggle(app: &App, tk: &Tk) -> Option<El> {
    if !visible(app) {
        return None;
    }
    let loans = &app.txs.loans;
    Some(
        button_trailing(
            tk,
            "txs-loans",
            Variant::Outline,
            Size::Sm,
            Some(&I::COINS),
            &tc("transactions:loans.toggle", loans.groups.len(), &[]),
            if loans.open {
                &I::CHEVRON_UP
            } else {
                &I::CHEVRON_DOWN
            },
            true,
        )
        .expanded(loans.open)
        .on_press(|a: &mut App| {
            a.txs.popup = None;
            a.txs.loans.open = !a.txs.loans.open;
        }),
    )
}

fn open(app: &mut App, id: &str) {
    if !visible(app) || !app.txs.loans.groups.iter().any(|g| g.transaction == id) {
        return;
    }
    let ids = app
        .txs
        .loans
        .groups
        .iter()
        .map(|g| g.transaction.clone())
        .collect();
    classify(app, id, ids);
}

pub(super) fn open_payment(app: &mut App, id: &str, positions: &std::collections::BTreeSet<usize>) {
    if !available(app) {
        return;
    }
    let Some((group, _)) = app.txs.loans.payment(id) else {
        return;
    };
    // Save & next stays in the clicked, filtered period. The loan panel
    // itself still offers explicit navigation through the entire history.
    let ids = positions
        .iter()
        .map(|&j| group.history[j].transaction.clone())
        .collect();
    classify(app, id, ids);
}

fn classify(app: &mut App, id: &str, ids: Vec<String>) {
    app.txs.popup = None;
    txdetail::open_search_result(app, id);
    if let Some(o) = app.detail.open.as_mut() {
        o.tab = txdetail::Tab::Classify;
        o.collateral.expanded = true;
    }
    super::set_detail_param(app, Some(id), "classify");
    txdetail::set_nav_list(app, ids);
}

fn line(tk: &Tk) -> El {
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.75))
        .px(tk.card_pad())
        .py(tk.r(0.625))
}

fn columns(tk: &Tk, name: El, amount: El, count: El, status: El, end: El) -> El {
    line(tk)
        .child(name.grow(1.).min_w(0.).shrink())
        .child(row().w(tk.r(13.)).justify_end().child(amount))
        .child(row().w(tk.r(7.)).center().child(count))
        .child(row().w(tk.r(8.)).child(status))
        .child(end.w(tk.r(1.)))
}

fn entry(tk: &Tk, g: &Group, compact: bool, selected: bool) -> El {
    let id = g.transaction.clone();
    let name = g.name();
    let date = g.date_label();
    let amount = g
        .remaining_msat
        .as_deref()
        .and_then(|v| v.parse::<i128>().ok())
        .filter(|v| *v >= 0)
        .map(msat_btc)
        .unwrap_or_else(|| "—".into());
    let (label, ink) = match g.status.as_str() {
        "open" => (t("transactions:loans.open"), tk.sky.text),
        "returned" => (t("transactions:loans.returned"), tk.good.text),
        _ => (t("transactions:loans.review"), tk.warn.text),
    };
    let payments = tc("transactions:loans.count", g.payments, &[]);
    let spoken = format!("{name}, {date}, {amount}, {payments}, {label}");
    let title = text(name)
        .font(tk.tsm(500.))
        .color(tk.fg)
        .truncate_middle()
        .min_w(0.);
    let date = text(date)
        .font(tk.txs(400.))
        .color(tk.muted_fg)
        .truncate_middle()
        .min_w(0.);
    let amount = text(amount).font(tk.tsm(500.)).color(tk.fg);
    let status = row()
        .center_y()
        .gap(tk.r(0.375))
        .child(ui::dot(tk.r(0.375), ink))
        .child(text(label).font(tk.txs(500.)).color(ink));
    let end = ui::ic(&I::CHEVRON_RIGHT, tk.r(1.), tk.muted_fg);
    let item = if compact {
        line(tk)
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(tk.r(0.25))
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(tk.r(0.5))
                            .child(title.grow(1.).shrink())
                            .child(status),
                    )
                    .child(date)
                    .child(
                        row()
                            .w_full()
                            .center_y()
                            .justify_between()
                            .flex_wrap()
                            .child(amount)
                            .child(text(payments).font(tk.txs(400.)).color(tk.muted_fg)),
                    ),
            )
            .child(end)
    } else {
        columns(
            tk,
            col().gap(tk.r(0.125)).child(title).child(date),
            amount,
            text(format::count(g.payments))
                .font(tk.tsm(400.))
                .color(tk.fg),
            status,
            end,
        )
    };
    let item = if selected { item.fill(tk.muted) } else { item };
    item.key(format!("txs-loan-{id}"))
        .role("button")
        .label(spoken)
        .focusable(true)
        .border_sides([1., 0., 0., 0.], tk.border)
        .hover(tk.accent)
        .on_press(move |a: &mut App| open(a, &id))
}

pub(super) fn view(app: &App, cx: &Cx<App>, tk: &Tk) -> Option<El> {
    let loans = &app.txs.loans;
    if !loans.open || !visible(app) {
        return None;
    }
    let compact = crate::shell::content_width(app, cx, tk) < tk.r(49.);
    let title = t("transactions:loans.title");
    let caption = |key| text(t(key)).font(tk.txs(500.)).color(tk.muted_fg);
    let mut panel = ui::surface(tk)
        .key("txs-loan-overview")
        .w_full()
        .clip_rounded(tk.card_radius())
        .role("region")
        .label(title.clone())
        .child(
            line(tk)
                .flex_wrap()
                .child(text(title).font(tk.tbase(500.)).color(tk.fg))
                .child(caption("transactions:loans.scope")),
        );
    if !compact {
        panel = panel.child(
            columns(
                tk,
                caption("transactions:loans.loan"),
                caption("transactions:loans.amount"),
                caption("transactions:loans.payments"),
                caption("transactions:loans.status"),
                row(),
            )
            .fill(tk.muted.alpha(0.35)),
        );
    }
    let selected = app.detail.open.as_deref().and_then(|o| o.id());
    let rows = col()
        .key("txs-loan-rows")
        .w_full()
        .max_h(tk.r(20.))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .children(
            loans
                .groups
                .iter()
                .map(|g| entry(tk, g, compact, selected == Some(g.transaction.as_str()))),
        );
    Some(panel.child(rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Privacy, Route, tests::quiet_app};

    fn snapshot(id: &str) -> Reply {
        Reply {
            kind: "ui.loans.list".into(),
            data: json!({"marks":[{"transaction_id":id,"role":"collateral_lock"},{"transaction_id":"repayment","role":"loan_principal_repaid","has_interest":true}],
                "groups":[{"transaction":id,"name":"Local name","remaining_msat":"1",
                "status":"open","date":"2025-03-01","payments":2}]}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        }
    }

    #[test]
    fn only_a_current_visible_group_can_open_classify_outside_the_table() {
        let mut a = quiet_app();
        a.route = Route("/transactions?period=2024&collateral=open".into());
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                data: json!({"activeProfileId":"p","activeWorkspaceId":"w"}),
                ..snapshot("unused")
            },
        );
        assert!(poll(&mut a));
        let old = a.pending.keys().next().unwrap().clone();
        a.book_generation += 1;
        assert!(poll(&mut a));
        let current = a.pending.keys().find(|k| **k != old).unwrap().clone();
        a.deliver_as("txs.loans", &old, snapshot("old"));
        assert!(!visible(&a));
        a.deliver_as("txs.loans", &current, snapshot("current"));
        assert_eq!(a.txs.loans.marks["current"].role, "collateral_lock");
        assert!(a.txs.loans.marks["repayment"].interest);
        assert!(!a.txs.loans.marks["current"].interest);
        assert!(visible(&a));
        for mode in [Privacy::HideAmounts, Privacy::HideAll] {
            a.prefs.privacy = mode;
            assert!(!visible(&a));
            open(&mut a, "current");
            assert!(a.detail.open.is_none());
        }
        a.prefs.privacy = Privacy::Normal;
        open(&mut a, "old");
        assert!(a.detail.open.is_none());
        open(&mut a, "current");
        let o = a.detail.open.as_ref().unwrap();
        assert_eq!(o.tab, txdetail::Tab::Classify);
        assert_eq!(o.query, "current");
        assert!(o.collateral.expanded);
        assert!(a.route.0.contains("period=2024&collateral=open"));
        assert!(a.route.0.contains("tx=current&tab=classify"));
        a.txs.loans.invalidate();
        assert!(!visible(&a));
    }
}
