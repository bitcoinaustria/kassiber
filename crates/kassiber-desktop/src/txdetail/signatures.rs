//! Which keys signed this outgoing Bitcoin payment.
//!
//! Opening the panel reads the saved checks (`ui.transactions.signatures`).
//! Only the button verifies the transaction stored in this book and saves
//! the result. Neither asks a server, a device or another application.
use super::{Open, Target, widgets};
use crate::{
    app::{App, Reply, Ticket},
    i18n::{t, tc, tr},
    icons as I,
    settings::controls::PressIf,
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button},
        ic,
        oneline::{Cut, revealed},
    },
};
use rune::{El, col, row, text};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(super) const TAG: &str = "txd.signatures";
const KIND: &str = "ui.transactions.signatures";
const VERIFY: &str = "ui.transactions.signatures.verify";

#[derive(Default)]
pub(super) struct State {
    data: Value,
    /// The panel's own read. Replacing this state revokes both answers.
    reading: Option<Ticket>,
    /// A requested page or check on its way.
    asked: Option<(Asked, Ticket)>,
    error: Option<String>,
    expanded: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    Older,
    Check,
}

impl State {
    fn busy(&self) -> bool {
        self.asked.is_some()
    }

    /// Whether this answer is the panel's own read (`Some(None)`) or a
    /// request the user made.
    fn answered(&self, app: &App) -> Option<Option<Asked>> {
        if let Some((what, ticket)) = &self.asked
            && ticket.answers(app)
        {
            return Some(Some(*what));
        }
        self.reading
            .as_ref()
            .is_some_and(|ticket| ticket.answers(app))
            .then_some(None)
    }
}

/// An outgoing on-chain Bitcoin row. The daemon decides whether its wallet's
/// signing rule can be checked.
fn eligible(r: &Value) -> bool {
    r["asset"] == "BTC"
        && r["chain"] == "bitcoin"
        && !super::off_chain(r)
        && r["amountSat"].as_f64().is_some_and(|n| n <= 0.)
        && r["externalId"].as_str().is_some_and(|id| id.len() == 64)
}

/// The panel's own local read, with its other side reads.
pub(super) fn read(app: &mut App, to: &Target) {
    let scope = app.expected_scope();
    let Some(o) = super::panel_mut(app, to) else {
        return;
    };
    if !o.record.as_ref().is_some_and(eligible) {
        o.signatures = State::default();
        return;
    }
    let args = json!({"row": to.tx, "expected_scope": scope});
    let ticket = app.send_ticket(KIND, args, TAG);
    if let Some(o) = super::panel_mut(app, to) {
        o.signatures.reading = Some(ticket);
    }
}

fn older(app: &mut App) {
    let next = match &app.detail.open {
        Some(o) => o.signatures.data["next"].clone(),
        None => return,
    };
    if !next.is_null() {
        ask(app, Asked::Older, KIND, "through", next);
    }
}

fn verify(app: &mut App) {
    let policy = match &app.detail.open {
        Some(o) if o.signatures.data["supported"] == true => o.signatures.data["policy"].clone(),
        _ => return,
    };
    ask(app, Asked::Check, VERIFY, "policy", policy);
}

fn ask(app: &mut App, what: Asked, kind: &str, key: &str, value: Value) {
    let Some(o) = app.detail.open.as_ref().filter(|o| !o.signatures.busy()) else {
        return;
    };
    let mut args = json!({"row": o.id(), "expected_scope": app.expected_scope()});
    args[key] = value;
    let ticket = app.send_ticket(kind, args, TAG);
    if let Some(o) = app.detail.open.as_mut() {
        o.signatures.error = None;
        o.signatures.asked = Some((what, ticket));
    }
}

/// Reads this wallet's open payments again after its key names changed, the
/// ones parked behind other tabs too.
pub(crate) fn reload(app: &mut App, wallet: &str) {
    let parked = app.detail.tabs.iter().map(|t| t.parked.as_deref());
    let panels: Vec<Target> = std::iter::once(app.detail.open.as_deref())
        .chain(parked)
        .flatten()
        .filter(|o| o.signatures.data["wallet"] == wallet)
        .map(|o| o.target(Value::Null))
        .collect();
    for to in panels {
        read(app, &to);
    }
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    // The panel can have been parked behind another tab since it asked.
    let panels = || {
        let parked = app.detail.tabs.iter().map(|t| t.parked.as_deref());
        std::iter::once(app.detail.open.as_deref()).chain(parked)
    };
    let Some((serial, asked)) = panels()
        .flatten()
        .find_map(|o| Some((o.serial, o.signatures.answered(app)?)))
    else {
        return;
    };
    let to = Target {
        panel: serial,
        ..Target::nowhere()
    };
    let Some(o) = super::panel_mut(app, &to) else {
        return;
    };
    let id = o.id().map(str::to_owned);
    let s = &mut o.signatures;
    match asked {
        Some(_) => s.asked = None,
        None => s.reading = None,
    }
    if r.error.is_some() {
        // A failed display read leaves the section out; a requested one says why.
        if asked.is_some() {
            s.error = Some(message(r));
        }
        return;
    }
    if r.data["row"].as_str() != id.as_deref() {
        return;
    }
    if asked == Some(Asked::Older) {
        if r.data["policy"] != s.data["policy"] {
            return;
        }
        let page = r.data["checks"].as_array().cloned().unwrap_or_default();
        if let Some(list) = s.data["checks"].as_array_mut() {
            list.extend(page);
        }
        s.data["next"] = r.data["next"].clone();
        return;
    }
    s.data = r.data.clone();
    s.error = None;
    if asked == Some(Asked::Check) {
        s.expanded |= s.data["versions"] == true;
        // The wallet's Signers card and its payment marks list checked payments.
        crate::wallets::detail::signers::reload(app, r.data["wallet"].as_str().unwrap_or_default());
        crate::wallets::detail::refresh_proofs(app, &r.data["wallet"]);
    }
}

fn message(r: &Reply) -> String {
    t(match r.error_detail["code"].as_str().unwrap_or_default() {
        "signature_sync_required" => "transactions:signatures.syncFirst",
        "signature_mixed_keys" => "transactions:signatures.mixedKeys",
        "signature_invalid" => "transactions:signatures.notVerified",
        _ => "transactions:signatures.failed",
    })
}

pub(crate) fn rule(data: &Value) -> String {
    let (k, n) = (
        data["required"].as_u64().unwrap_or(0),
        data["total"].as_u64().unwrap_or(0),
    );
    if n == 1 {
        t("transactions:signatures.single")
    } else {
        tr(
            "transactions:signatures.rule",
            &[("k", &k.to_string()), ("n", &n.to_string())],
        )
    }
}

fn small(tk: &Tk, s: String) -> El {
    text(s)
        .font(tk.txs(400.))
        .color(tk.muted_fg)
        .wrap()
        .w_full()
}

/// The name a check shows for a key. One given only after the check says so.
pub(crate) fn key_name(key: &Value) -> String {
    let name = key["name"].as_str().unwrap_or_default();
    if key["named_later"] == true {
        tr("transactions:signatures.namedLater", &[("name", name)])
    } else {
        name.to_owned()
    }
}

/// One key: its name and master fingerprint.
pub(crate) fn key_line(tk: &Tk, fingerprint: &str, name: &str) -> El {
    let named = !name.is_empty();
    row()
        .w_full()
        .min_w(0.)
        .center_y()
        .gap(tk.r(0.5))
        .child(ic(&I::KEY_ROUND, tk.r(0.875), tk.muted_fg))
        .child(
            revealed(
                if named {
                    name.to_owned()
                } else {
                    t("transactions:signatures.unnamed")
                },
                Cut::End,
            )
            .font(tk.tsm(500.))
            .color(if named { tk.fg } else { tk.muted_fg })
            .grow(1.)
            .min_w(0.),
        )
        .child(
            text(fingerprint.to_owned())
                .font(tk.txs(450.).mono())
                .color(tk.muted_fg),
        )
}

pub(crate) fn checked_at(check: &Value) -> String {
    let time = check["time"].as_str().unwrap_or_default();
    let time = crate::assistant::page::medium_datetime(time) + " UTC";
    tr("transactions:signatures.checkedAt", &[("time", &time)])
}

fn check(tk: &Tk, check: &Value, stored: bool) -> El {
    let mut out = col().w_full().gap(tk.r(0.375));
    for key in check["keys"].as_array().into_iter().flatten() {
        out = out.child(key_line(
            tk,
            key["fingerprint"].as_str().unwrap_or_default(),
            &key_name(key),
        ));
    }
    if check["source"] == "psbt" {
        out = out.child(small(tk, t("transactions:signatures.proposal")));
    }
    let mut when = checked_at(check);
    if stored {
        when = format!("{} · {when}", t("transactions:signatures.storedVersion"));
    }
    let when = small(tk, when);
    out.child(match check["wtxid"].as_str() {
        Some(id) => when.help(tr("transactions:signatures.version", &[("wtxid", id)])),
        None => when,
    })
}

/// Whether a key signed a checked PSBT but not the synced payment. A
/// partly signed proposal, whose keys are a subset, agrees with it.
fn proposal_differs(checks: &[Value]) -> bool {
    fn keys(check: &Value) -> BTreeSet<&str> {
        let keys = check["keys"].as_array().into_iter().flatten();
        keys.filter_map(|key| key["fingerprint"].as_str()).collect()
    }
    let mut synced = checks.iter().filter(|c| c["source"] == "witness");
    let Some(signed) = synced.next().map(keys) else {
        return false;
    };
    checks
        .iter()
        .any(|c| c["source"] == "psbt" && !keys(c).is_subset(&signed))
}

pub(super) fn view(app: &App, tk: &Tk, o: &Open) -> Option<El> {
    let s = &o.signatures;
    if !o.visible_in_book(app)
        || !o.record.as_ref().is_some_and(eligible)
        || s.data["supported"] != true
        || s.data["row"].as_str() != o.id()
    {
        return None;
    }
    let checks = s.data["checks"].as_array()?;
    let count = s.data["count"].as_u64().unwrap_or(0) as usize;
    // A PSBT checked again after the sync does not hide the payment's own signatures.
    let synced = checks.iter().position(|c| c["source"] == "witness");
    let done = synced.is_some();
    let head = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(ic(
            if done {
                &I::SHIELD_CHECK
            } else {
                &I::KEY_ROUND
            },
            tk.r(1.),
            if done { tk.good.text } else { tk.muted_fg },
        ))
        .child(
            text(t("transactions:signatures.title"))
                .font(tk.tsm(600.))
                .color(tk.fg)
                .role("heading"),
        )
        .child(text(rule(&s.data)).font(tk.txs(450.)).color(tk.muted_fg));
    let mut body = widgets::inset(tk).key("txd-signatures").child(head);
    if s.data["versions"] == true {
        body = body.child(widgets::callout(
            tk,
            &tk.warn,
            &I::CIRCLE_ALERT,
            &t("transactions:signatures.versions"),
            Some(t("transactions:signatures.versionsBody")),
        ));
    } else if proposal_differs(checks) {
        body = body.child(widgets::callout(
            tk,
            &tk.warn,
            &I::CIRCLE_ALERT,
            &t("connections:proofs.differentProposal"),
            None,
        ));
    }
    if checks.is_empty() {
        body = body.child(small(tk, t("transactions:signatures.none")));
    }
    let shown = if s.expanded {
        0..checks.len()
    } else {
        let first = synced.unwrap_or(0);
        first..(first + 1).min(checks.len())
    };
    for i in shown {
        let item = &checks[i];
        if s.expanded && i > 0 {
            body = body.child(rune::el().w_full().h(1.).fill(tk.border));
        }
        let stored = s.data["versions"] == true
            && item["wtxid"].is_string()
            && item["wtxid"] == s.data["stored"];
        body = body.child(check(tk, item, stored).key(format!("txd-signature-{i}")));
    }
    if s.data["first_save"] == true {
        body = body.child(small(tk, t("transactions:signatures.firstSave")));
    }
    if let Some(e) = &s.error {
        body = body.child(ui::error_line(tk, e.clone()));
    }
    let action = |key: &str, variant, label: String| {
        button(
            tk,
            key.to_owned(),
            variant,
            Size::Xs,
            None,
            &label,
            !s.busy(),
        )
    };
    // Once verified, a signature stays valid. Offer a check only for a
    // version of the payment that has none.
    let unchecked = s.data["unchecked"] == true;
    if unchecked && done {
        body = body.child(small(tk, t("transactions:signatures.newVersion")));
    }
    let mut actions = Vec::new();
    if unchecked {
        let label = t(if done {
            "transactions:signatures.checkVersion"
        } else {
            "transactions:signatures.verify"
        });
        actions.push(
            action("txd-signatures-verify", Variant::Outline, label).press_if(!s.busy(), verify),
        );
    }
    if count > 1 {
        let label = if s.expanded {
            t("transactions:signatures.less")
        } else {
            tc("transactions:signatures.all", count, &[])
        };
        actions.push(
            action("txd-signatures-all", Variant::Ghost, label).on_press(|a: &mut App| {
                if let Some(o) = a.detail.open.as_mut() {
                    o.signatures.expanded ^= true;
                }
            }),
        );
    }
    if s.expanded && !s.data["next"].is_null() {
        actions.push(
            action(
                "txd-signatures-older",
                Variant::Ghost,
                t("transactions:signatures.older"),
            )
            .press_if(!s.busy(), older),
        );
    }
    if s.busy() {
        actions.push(ui::loading(tk.r(1.), tk.muted_fg));
    }
    if !actions.is_empty() {
        body = body.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.375))
                .flex_wrap()
                .children(actions),
        );
    }
    Some(body)
}

/// SYNTHETIC: `checks` as the daemon returns them for a 2-of-3 wallet.
pub(super) fn scene(app: &mut App, versions: bool, empty: bool) {
    let Some(o) = app.detail.open.as_deref_mut() else {
        return;
    };
    let key = |fp: &str, name: &str| json!({"fingerprint": fp, "name": name});
    let alice = key("c7d82f40", "Alice");
    let finance = key("ad9b6af1", "Finance");
    let entry = |keys: Vec<&Value>, id: &str, time: &str| json!({"source": "witness", "wtxid": id.repeat(4), "time": time, "keys": keys});
    let first = entry(
        vec![&alice, &finance],
        "1c3fb8d96e4a9270",
        "2026-11-03T16:32:00Z",
    );
    let mut backup = key("f129ca60", "Backup");
    backup["named_later"] = json!(true);
    let second = entry(
        vec![&finance, &backup],
        "e0785c649a7fc83d",
        "2026-11-03T16:43:00Z",
    );
    let checks = match (empty, versions) {
        (true, _) => vec![],
        (_, true) => vec![second, first],
        _ => vec![first],
    };
    if let Some(r) = o.record.as_mut() {
        r["chain"] = json!("bitcoin");
    }
    o.signatures = State {
        expanded: versions,
        data: json!({"supported": true, "row": o.id(), "wallet": "scene", "policy": "scene",
            "required": 2, "total": 3, "count": checks.len(), "versions": versions, "next": null,
            "stored": "e0785c649a7fc83d".repeat(4), "checks": checks, "first_save": empty,
            "unchecked": empty}),
        ..State::default()
    };
}

/// SYNTHETIC: the synced payment lacks a key that signed its proposal.
pub(super) fn scene_proposal(app: &mut App) {
    scene(app, false, false);
    let Some(o) = app.detail.open.as_deref_mut() else {
        return;
    };
    let keys = json!([{"fingerprint": "f129ca60", "name": "Backup"}]);
    let proposal = json!({"source": "psbt", "time": "2026-11-03T16:19:29Z", "keys": keys});
    if let Some(checks) = o.signatures.data["checks"].as_array_mut() {
        checks.push(proposal);
        o.signatures.data["count"] = json!(2);
    }
}

#[cfg(test)]
mod tests;
