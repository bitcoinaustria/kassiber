//! One local review on the transaction itself. All amounts and choices come
//! from the book. A graph match can highlight a choice, never submit it.
use super::{
    Open, Select, Tab,
    draft::{self, s},
    loan::{self, Loan, hint},
};
use crate::app::{App, Reply, Ticket};
use crate::custody::model::msat_btc;
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::transactions::model::Status;
use crate::ui::button::{Size, Variant, button};
use rune::{El, col, row, text};
use serde_json::{Value, json};

#[derive(Default)]
pub struct Review {
    pub ticket: Option<Ticket>,
    generation: Option<u64>,
    data: Value,
    selected: Option<String>,
    pub(crate) expanded: bool,
    search: rune::TextEdit,
    correction: Option<correction::Draft>,
    name: Option<rune::TextEdit>,
}

impl Review {
    #[cfg(test)]
    pub fn picked(&self) -> bool {
        self.selected.is_some()
    }
}

fn eligible(app: &App, kind: &str, excluded: bool, paired: bool, status: Option<Status>) -> bool {
    !app.locked
        && !app.prefs.hide_sensitive()
        && !excluded
        && !paired
        && status != Some(Status::Failed)
        // The other type names are display guesses (a held send can read "Transfer" or "Fee"),
        // so they never refuse a booking. The review checks real links.
        && kind != "Channel open"
}

fn active(app: &App) -> Option<&Open> {
    let o = app.detail.open.as_deref()?;
    let r = o.record.as_ref()?;
    (o.tab == Tab::Classify
        && !o.loading
        && o.generation == Some(app.book_generation)
        && o.scope.as_ref() == Some(&app.expected_scope())
        && app.detail.loans_generation == app.book_generation
        && app.detail.loans.is_some()
        && s(r, "asset") == "BTC"
        && !s(r, "id").is_empty()
        && !app.locked
        && !app.switching()
        && !app.prefs.hide_sensitive()
        && (bookable(app, o, r) || loan::marked(app, o) == Some(Loan::Collateral)))
    .then_some(o)
}

fn bookable(app: &App, o: &Open, r: &Value) -> bool {
    eligible(
        app,
        s(r, "type"),
        r["excluded"] == true || o.draft.excluded,
        !r["pair"].is_null(),
        Status::normalize(s(r, "queueStatus")).or_else(|| Status::normalize(s(r, "reviewStatus"))),
    )
}

/// Some payment is marked as posted collateral, so a receipt can be its return.
pub(super) fn posted(app: &App) -> bool {
    app.detail
        .loans
        .iter()
        .flatten()
        .any(|m| s(m, "role") == "collateral_lock" && matches!(s(m, "asset"), "" | "BTC"))
}

/// Why this Bitcoin movement cannot be booked as collateral.
pub(super) fn unavailable(app: &App, o: &Open, r: &Value) -> Option<&'static str> {
    if !bookable(app, o, r) {
        return Some(if app.prefs.hide_sensitive() {
            "transactions:collateral.blockedHidden"
        } else if r["excluded"] == true || o.draft.excluded {
            "transactions:collateral.blockedExcluded"
        } else if super::label::linked(r) {
            "transactions:collateral.blockedLinked"
        } else {
            "transactions:collateral.blockedKind"
        });
    }
    let incoming = draft::f(r, "amountSat").is_some_and(|v| v > 0.0);
    app.detail.loans.as_ref()?;
    // An orphaned return still needs its removal action. Only a new
    // return needs an existing pledge to choose from.
    (incoming && !posted(app) && loan::marked(app, o) != Some(Loan::Collateral))
        .then_some("transactions:collateral.blockedReturn")
}

fn clean(app: &App, o: &Open) -> bool {
    !o.saving
        && !o.busy.loan
        && o.busy.link.is_none()
        && o.dirty().count == 0
        && app.detail.tag.text.is_empty()
}

/// The user picked collateral and has not booked it yet.
fn wanted(app: &App, o: &Open) -> bool {
    loan::pending(app, o) == Some(Loan::Collateral)
}

pub fn start(app: &mut App) {
    if let Some(o) = app.detail.open.as_mut() {
        o.loan_pick = Some(Loan::Collateral);
    }
    request(app);
}

fn request(app: &mut App) {
    if let Some(o) = app.detail.open.as_mut() {
        o.collateral = Review::default();
    }
    poll(app);
}

pub fn poll(app: &mut App) -> bool {
    let Some(o) = active(app) else {
        if let Some(o) = app.detail.open.as_mut()
            && (o.tab != Tab::Classify
                || app.prefs.hide_sensitive()
                || app.locked
                || o.collateral.generation.is_some())
        {
            o.collateral = Review::default();
        }
        return false;
    };
    if o.collateral.generation == Some(app.book_generation) || o.busy.loan {
        return false;
    }
    let id = o.id().unwrap_or_default().to_owned();
    let marks = app.detail.loans.as_deref().unwrap_or_default();
    let booked = marks
        .iter()
        .any(|m| s(m, "transaction_id") == id && s(m, "role").starts_with("collateral_"));
    let incoming = o
        .record
        .as_ref()
        .and_then(|r| draft::f(r, "amountSat"))
        .is_some_and(|v| v > 0.0);
    // Unasked, only a receipt that may be a return is looked up.
    let ask = if incoming {
        posted(app)
    } else {
        wanted(app, o)
    };
    if !booked && !ask {
        return false;
    }
    let ticket = app.send_ticket(
        "ui.loans.review",
        json!({"transaction":id,"expected_scope":app.expected_scope()}),
        "txd.collateral",
    );
    if let Some(o) = app.detail.open.as_mut() {
        o.collateral = Review {
            expanded: o.collateral.expanded,
            ticket: Some(ticket),
            generation: Some(app.book_generation),
            ..Default::default()
        };
    }
    true
}

pub(super) fn on_reply(app: &mut App, r: &Reply) {
    let Some(o) = active(app) else { return };
    if !o
        .collateral
        .ticket
        .as_ref()
        .is_some_and(|ticket| ticket.answers(app))
        || o.collateral.generation != Some(app.book_generation)
    {
        return;
    }
    let valid = r.error.is_none() && r.data["transaction"] == o.id().unwrap_or_default();
    let pick = loan::pending(app, o);
    if let Some(o) = app.detail.open.as_mut() {
        o.collateral.ticket = None;
        if let Some(editor) = &mut o.collateral.correction {
            editor.reply(valid, &r.data);
            return;
        }
        if valid {
            o.collateral.data = r.data.clone();
            let options = plans(&r.data);
            let one = match pick {
                Some(Loan::Off) => options.iter().find(|c| c["action"] == "remove"),
                Some(Loan::Borrowed) => options.iter().find(|c| c["action"] == "borrowed"),
                Some(Loan::Collateral) if options.len() == 1 => options.first(),
                _ => None,
            };
            if let Some(choice) = one {
                o.collateral.select(choice);
            } else if pick == Some(Loan::Off) && r.data["can_correct"] == true {
                // Removing the mark needs a joint preview if a return depends on it.
                let serial = o.serial;
                let id = s(&r.data, "transaction");
                correction::request_plan(app, serial, json!({(id):"remove"}));
            }
        }
    }
}

fn current(app: &App, serial: u64) -> Option<&Value> {
    let o = active(app)?;
    let c = &o.collateral;
    (o.serial == serial
        && clean(app, o)
        && c.generation == Some(app.book_generation)
        && c.data["transaction"] == o.id()?)
    .then_some(&c.data)
}

fn plans(data: &Value) -> &[Value] {
    data["changes"]
        .as_array()
        .or_else(|| data["choices"].as_array())
        .map(Vec::as_slice)
        .unwrap_or_default()
}

impl Review {
    fn select(&mut self, choice: &Value) {
        self.search = Default::default();
        self.selected = choice["plan_digest"].as_str().map(str::to_owned);
        self.name = match s(choice, "action") {
            "rename" => Some(rune::TextEdit::new(s(&self.data, "name"))),
            "new" => Some(rune::TextEdit::new("")),
            _ => None,
        };
    }

    fn valid_name(&self) -> bool {
        self.name
            .as_ref()
            .is_none_or(|n| n.text.chars().count() <= 80 && !n.text.chars().any(char::is_control))
    }
}

fn choose(app: &mut App, serial: u64, digest: &str, confirm: bool) {
    if !active(app).is_some_and(|o| o.record.as_ref().is_some_and(|r| bookable(app, o, r))) {
        return;
    }
    let Some(plan) = current(app, serial) else {
        return;
    };
    let Some(choice) = plans(plan)
        .iter()
        .find(|c| c["plan_digest"] == digest)
        .cloned()
    else {
        return;
    };
    let mut args = json!({"transaction":plan["transaction"],"plan_digest":digest,"expected_scope":app.expected_scope()});
    let Some(o) = app.detail.open.as_mut() else {
        return;
    };
    if !confirm {
        o.collateral.select(&choice);
    } else if o.collateral.selected.as_deref() == Some(digest) && o.collateral.valid_name() {
        if let Some(edit) = &o.collateral.name {
            args["name"] = json!(edit.text.trim());
        }
        o.busy.loan = true;
        o.collateral = Review::default();
        let tag = if choice["action"] == "remove" {
            "txd.loan_unmark"
        } else {
            "txd.loan_mark"
        };
        super::send_for(app, "ui.loans.apply", args, tag, Value::Null);
    }
}

fn date(v: &Value, key: &str) -> String {
    crate::format::Day::parse(s(v, key))
        .map(|d| d.long_ui())
        .unwrap_or_default()
}

fn path(app: &App, tk: &Tk, mut body: El, p: &Value) -> El {
    for (field, key) in [
        ("destination", "transactions:collateral.destination"),
        ("via", "transactions:collateral.via"),
    ] {
        if let Some(address) = p[field].as_str() {
            let label = t(key);
            body = body.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.375))
                    .child(
                        text(label.clone())
                            .font(tk.txs(400.0))
                            .color(tk.muted_fg)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(
                        text(crate::ui::address::short(address))
                            .font(tk.tsm(500.0))
                            .color(tk.fg),
                    )
                    .child(super::tabs::copy_button(
                        app,
                        tk,
                        field,
                        &label,
                        address.to_owned(),
                    )),
            );
        }
    }
    body
}

mod picker;
pub(super) use picker::menu;
mod correction;
mod panel;
pub(super) use panel::view;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject_ticket, quiet_app};

    #[test]
    fn only_a_reviewed_choice_on_the_same_clean_panel_can_be_confirmed() {
        let mut app = quiet_app();
        app.onboarding.identity = Some(Default::default());
        app.navigate("/transactions");
        let mut o = Open::new("one", Tab::Classify, vec![]);
        o.record = Some(json!({"id":"one","asset":"BTC","amountSat":-1000}));
        o.loading = false;
        o.generation = Some(app.book_generation);
        o.scope = Some(app.expected_scope());
        let serial = o.serial;
        let (id, ticket) = inject_ticket(&mut app, "ui.loans.review", "txd.collateral");
        o.collateral.ticket = Some(ticket);
        o.collateral.generation = o.generation;
        app.detail.open = Some(Box::new(o));
        app.detail.loans = Some(vec![]);
        app.detail.loans_generation = app.book_generation;
        answer(
            &mut app,
            &id,
            "ui.loans.review",
            json!({"transaction":"one","choices":[{"plan_digest":"digest"}]}),
        );
        app.pump();
        assert!(current(&app, serial).is_some());
        let writes = |a: &App| {
            a.pending
                .values()
                .filter(|(_, kind, _)| kind == "ui.loans.apply")
                .count()
        };
        choose(&mut app, serial, "digest", true);
        choose(&mut app, serial, "digest", false);
        choose(&mut app, serial + 1, "digest", true);
        app.detail.open.as_mut().unwrap().draft.note = "unsaved".into();
        choose(&mut app, serial, "digest", true);
        app.detail.open.as_mut().unwrap().draft.note.clear();
        app.locked = true;
        choose(&mut app, serial, "digest", true);
        app.locked = false;
        assert_eq!(writes(&app), 0);
        choose(&mut app, serial, "digest", true);
        choose(&mut app, serial, "digest", true);
        assert_eq!(writes(&app), 1);
    }

    #[test]
    fn an_orphaned_return_can_be_removed_but_an_excluded_one_is_read_only() {
        let mut app = quiet_app();
        let mut o = Open::new("one", Tab::Classify, vec![]);
        o.record = Some(json!({"id":"one","asset":"BTC","amountSat":1000}));
        let r = o.record.as_ref().unwrap();
        app.detail.loans = Some(vec![]);
        assert_eq!(
            unavailable(&app, &o, r),
            Some("transactions:collateral.blockedReturn")
        );
        app.detail.loans = Some(vec![
            json!({"transaction_id":"one","role":"collateral_release"}),
        ]);
        assert_eq!(unavailable(&app, &o, r), None);
        o.draft.excluded = true;
        assert_eq!(
            unavailable(&app, &o, r),
            Some("transactions:collateral.blockedExcluded")
        );
    }

    #[test]
    fn collateral_actions_require_an_eligible_movement() {
        let mut app = quiet_app();
        app.onboarding.identity = Some(Default::default());
        app.navigate("/transactions");
        let allowed = |kind, status| eligible(&app, kind, false, false, status);
        assert!(allowed("Send", None));
        for kind in ["LN payment", "Transfer", "Fee", "Buy", "Sell"] {
            assert!(allowed(kind, None), "{kind}");
        }
        assert!(!allowed("Channel open", None));
        assert!(!allowed("Send", Some(Status::Failed)));
        assert!(!eligible(&app, "Receive", false, true, None));
    }
}
