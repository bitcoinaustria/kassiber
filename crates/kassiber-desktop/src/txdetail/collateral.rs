//! One local review on the transaction itself. All amounts and choices come
//! from the book. A graph match can highlight a choice, never submit it.
use super::{
    Open, Tab,
    draft::{self, s},
    loan::{self, Loan, hint},
};
use crate::app::{App, Reply, Ticket};
use crate::custody::model::{msat_btc, msat_sats};
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::transactions::model::Status;
use crate::ui::button::{Size, Variant, button};
use rune::{El, row, text};
use serde_json::{Value, json};

#[derive(Default)]
pub struct Review {
    pub ticket: Option<Ticket>,
    generation: Option<u64>,
    data: Value,
    selected: Option<String>,
}

impl Review {
    #[cfg(test)]
    pub fn picked(&self) -> bool {
        self.selected.is_some()
    }
}

fn eligible(app: &App, kind: &str, excluded: bool, paired: bool, status: Option<Status>) -> bool {
    super::host_loans(app)
        && !app.locked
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
        && bookable(app, o, r))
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
fn posted(app: &App) -> bool {
    app.detail
        .loans
        .iter()
        .flatten()
        .any(|m| s(m, "role") == "collateral_lock")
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
    (incoming && !posted(app)).then_some("transactions:collateral.blockedReturn")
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
    let wanted = wanted(app, o);
    if let Some(o) = app.detail.open.as_mut() {
        o.collateral.ticket = None;
        if valid {
            o.collateral.data = r.data.clone();
            // A picked booking with one possible outcome goes straight to its confirmation.
            if wanted && let Some([only]) = r.data["choices"].as_array().map(Vec::as_slice) {
                o.collateral.selected = only["plan_digest"].as_str().map(str::to_owned);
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

fn choose(app: &mut App, serial: u64, digest: &str, confirm: bool) {
    let Some(plan) = current(app, serial) else {
        return;
    };
    if !plan["choices"]
        .as_array()
        .is_some_and(|v| v.iter().any(|choice| choice["plan_digest"] == digest))
    {
        return;
    }
    let args = json!({"transaction":plan["transaction"],"plan_digest":digest,"expected_scope":app.expected_scope()});
    let Some(o) = app.detail.open.as_mut() else {
        return;
    };
    if !confirm {
        o.collateral.selected = Some(digest.to_owned());
    } else if o.collateral.selected.as_deref() == Some(digest) {
        o.busy.loan = true;
        o.collateral = Review::default();
        super::send_for(app, "ui.loans.apply", args, "txd.loan_mark", Value::Null);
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

pub(super) fn view(app: &App, tk: &Tk, o: &Open, r: &Value) -> Option<El> {
    if active(app)?.serial != o.serial {
        return None;
    }
    let id = s(r, "id");
    let mark = super::tabs::loan_of(app, id).filter(|m| s(m, "role").starts_with("collateral_"));
    let wanted = wanted(app, o);
    let serial = o.serial;
    let enabled = clean(app, o);
    let send = draft::f(r, "amountSat")? < 0.0;
    let c = &o.collateral;
    let data = &c.data;
    let ready = c.generation == Some(app.book_generation) && data["transaction"] == id;
    let choices = data["choices"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let matching = choices.iter().find(|v| v["match"].is_string());
    let selected = choices
        .iter()
        .find(|v| v["plan_digest"].as_str() == c.selected.as_deref() && c.selected.is_some());
    if !ready {
        let failed = c.ticket.is_none() && c.generation == Some(app.book_generation);
        return (failed && (wanted || mark.is_some())).then(|| {
            let retry = button(
                tk,
                "txd-collateral",
                Variant::Outline,
                Size::Sm,
                None,
                &t("transactions:collateral.retry"),
                enabled,
            )
            .on_press(request);
            loan::panel(tk, t("transactions:collateral.failed"))
                .child(hint(tk, t("transactions:collateral.failedHint")))
                .child(
                    row()
                        .gap(tk.r(0.5))
                        .flex_wrap()
                        .children(wanted.then(|| back(tk)))
                        .child(retry),
                )
        });
    }
    if mark.is_none() && !wanted && selected.is_none() && matching.is_none() {
        return None;
    }
    let title = if mark.is_some() {
        if send {
            "transactions:collateral.posted"
        } else {
            "transactions:collateral.received"
        }
    } else if send {
        "transactions:collateral.post"
    } else if matching.is_some() && selected.is_none() {
        "transactions:collateral.possible"
    } else {
        "transactions:collateral.return"
    };
    let mut body = loan::panel(tk, t(title));
    body = path(app, tk, body, &data["path"]);
    if mark.is_some() {
        if let Ok(remaining) = s(data, "remaining_msat").parse::<i128>()
            && remaining > 0
        {
            body = body.child(hint(
                tk,
                tr(
                    "transactions:collateral.balance",
                    &[("amount", &msat_btc(remaining))],
                ),
            ));
        }
        if data["review"] == true {
            body = body.child(hint(tk, t("transactions:collateral.held")));
        }
        let receipt = &data["path"]["receipt"];
        if let Some(target) = receipt["transaction_id"].as_str()
            && super::tabs::loan_of(app, target).is_none()
        {
            let target = target.to_owned();
            let label = tr(
                "transactions:collateral.check",
                &[
                    ("date", &date(receipt, "occurred_at")),
                    ("amount", &msat_btc(s(receipt, "amount_msat").parse().ok()?)),
                ],
            );
            body = body.child(
                row().child(
                    button(
                        tk,
                        "txd-receipt",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &label,
                        enabled,
                    )
                    .on_press(move |a: &mut App| {
                        if current(a, serial)
                            .is_some_and(|v| v["path"]["receipt"]["transaction_id"] == target)
                        {
                            super::follow(a, &target);
                            if let Some(o) = a.detail.open.as_mut() {
                                o.tab = Tab::Classify;
                            }
                            start(a);
                        }
                    }),
                ),
            );
        }
        return Some(body);
    }
    if choices.is_empty() {
        return Some(
            body.child(hint(tk, t("transactions:collateral.none")))
                .child(row().child(back(tk))),
        );
    }
    if o.dirty().count > 0 {
        body = body.child(hint(tk, t("transactions:collateral.saveFirst")));
    }
    let amount = msat_btc(s(data, "amount_msat").parse().ok()?);
    if let Some(choice) = selected {
        let after = s(choice, "after_msat").parse::<i128>().ok()?;
        let key = if send {
            "transactions:collateral.postEffect"
        } else {
            "transactions:collateral.returnEffect"
        };
        body = body.child(hint(tk, tr(key, &[("amount", &amount)])));
        if !send {
            body = path(app, tk, body, &choice["path"]);
        }
        if choice["source"].is_string() {
            body = body.child(hint(tk, describe(app, choice)?));
        }
        if !send && after > 0 {
            let rest = if after < 1_000_000_000 {
                msat_sats(after)
            } else {
                msat_btc(after)
            };
            body = body.child(
                text(tr("transactions:collateral.short", &[("amount", &rest)]))
                    .font(tk.tsm(500.0))
                    .color(tk.fg)
                    .wrap(),
            );
        }
        let digest = s(choice, "plan_digest").to_owned();
        body = body.child(
            row().gap(tk.r(0.5)).flex_wrap().child(back(tk)).child(
                button(
                    tk,
                    "txd-collateral-apply",
                    Variant::Default,
                    Size::Sm,
                    None,
                    &t("transactions:collateral.confirm"),
                    enabled,
                )
                .on_press(move |a: &mut App| choose(a, serial, &digest, true)),
            ),
        );
    } else {
        if let Some(choice) = matching {
            let key = if choice["match"] == "path" {
                "transactions:collateral.path"
            } else {
                "transactions:collateral.exact"
            };
            body = body.child(hint(tk, t(key)));
        }
        for choice in matching
            .into_iter()
            .chain(choices.iter().filter(|v| v["match"].is_null()))
        {
            let digest = s(choice, "plan_digest").to_owned();
            let label = if choice["source"].is_null() {
                t("transactions:collateral.new")
            } else {
                describe(app, choice)?
            };
            let action = if send && choice["source"].is_string() {
                "transactions:collateral.topup"
            } else {
                "transactions:collateral.review"
            };
            body = body.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.5))
                    .child(
                        text(label)
                            .font(tk.tsm(500.0))
                            .color(tk.fg)
                            .min_w(0.0)
                            .grow(1.0)
                            .wrap(),
                    )
                    .child(
                        button(
                            tk,
                            format!("txd-collateral-choice-{}", s(choice, "source")),
                            Variant::Outline,
                            Size::Sm,
                            None,
                            &t(action),
                            enabled,
                        )
                        .on_press(move |a: &mut App| choose(a, serial, &digest, false)),
                    ),
            );
        }
        if wanted {
            body = body.child(row().child(back(tk)));
        }
    }
    Some(body)
}

/// Back to the list when there was one to choose from, else out of the pick.
fn back(tk: &Tk) -> El {
    button(
        tk,
        "txd-collateral-back",
        Variant::Ghost,
        Size::Sm,
        None,
        &t("transactions:collateral.cancel"),
        true,
    )
    .on_press(|a: &mut App| {
        let listed = a.detail.open.as_deref().is_some_and(|o| {
            let c = &o.collateral;
            c.selected.is_some()
                && (!wanted(a, o) || c.data["choices"].as_array().is_some_and(|v| v.len() > 1))
        });
        if !listed {
            loan::cancel(a);
        } else if let Some(o) = a.detail.open.as_mut() {
            o.collateral.selected = None;
        }
    })
}

fn describe(app: &App, choice: &Value) -> Option<String> {
    let before = msat_btc(s(choice, "before_msat").parse().ok()?);
    let id = s(choice, "source");
    let mark = super::tabs::loan_of(app, id)?;
    let label = s(&mark, "description").trim();
    Some(format!(
        "{} · {} · {}",
        date(choice, "date"),
        before,
        draft::short_txid(if label.is_empty() { id } else { label })
    ))
}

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
