//! Which keys signed this outgoing Bitcoin payment.
//!
//! Opening the panel reads the saved checks (`ui.transactions.signatures`).
//! Only the button verifies the transaction stored in this book and saves
//! the result. Neither asks a server, a device or another application.
use super::{Open, Target, active_target, send_to, widgets};
use crate::{
    app::{App, Reply},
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

pub(super) const TAG: &str = "txd.signatures";
pub(super) const VERIFY_TAG: &str = "txd.signatures_verify";
const KIND: &str = "ui.transactions.signatures";
const VERIFY: &str = "ui.transactions.signatures.verify";

#[derive(Default)]
pub(super) struct State {
    data: Value,
    /// A requested page or check is on its way.
    busy: bool,
    error: Option<String>,
    expanded: bool,
}

/// An outgoing on-chain Bitcoin row. The daemon decides whether its wallet's
/// signing rule can be checked.
fn eligible(r: &Value) -> bool {
    r["asset"] == "BTC"
        && r["chain"] == "bitcoin"
        && r["paymentMethod"] != "Lightning"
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
    send_to(app, to.clone(), KIND, args, TAG);
}

fn older(app: &mut App) {
    let to = active_target(app, json!("older"));
    let scope = app.expected_scope();
    let Some(s) = app.detail.open.as_mut().map(|o| &mut o.signatures) else {
        return;
    };
    if s.busy || s.data["next"].is_null() {
        return;
    }
    s.busy = true;
    let args = json!({"row": to.tx, "through": s.data["next"], "expected_scope": scope});
    send_to(app, to, KIND, args, TAG);
}

fn verify(app: &mut App) {
    let to = active_target(app, Value::Null);
    let scope = app.expected_scope();
    let Some(o) = app.detail.open.as_mut() else {
        return;
    };
    let s = &mut o.signatures;
    if s.busy || s.data["supported"] != true {
        return;
    }
    s.busy = true;
    s.error = None;
    let args = json!({"row": to.tx, "policy": s.data["policy"], "expected_scope": scope});
    send_to(app, to, VERIFY, args, VERIFY_TAG);
}

/// Reads the shown payment again after its wallet's key names changed.
pub(crate) fn reload(app: &mut App) {
    if app.detail.open.is_some() {
        let to = active_target(app, Value::Null);
        read(app, &to);
    }
}

pub(super) fn reply(app: &mut App, to: Option<&Target>, tag: &str, r: &Reply) {
    let Some(to) = to else { return };
    let Some(o) = super::panel_mut(app, to) else {
        return;
    };
    let s = &mut o.signatures;
    let older = to.key == "older";
    if older || tag == VERIFY_TAG {
        s.busy = false;
    }
    if r.error.is_some() {
        // A failed display read leaves the section out; a requested one says why.
        if older || tag == VERIFY_TAG {
            s.error = Some(message(r));
        }
        return;
    }
    if r.data["row"] != json!(to.tx) {
        return;
    }
    if older {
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
    if tag == VERIFY_TAG && s.data["versions"] == true {
        s.expanded = true;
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
    let time = time.replace('T', " ").replace('Z', " UTC");
    tr("transactions:signatures.checkedAt", &[("time", &time)])
}

fn check(tk: &Tk, check: &Value, stored: bool) -> El {
    let mut out = col().w_full().gap(tk.r(0.375));
    for key in check["keys"].as_array().into_iter().flatten() {
        out = out.child(key_line(
            tk,
            key["fingerprint"].as_str().unwrap_or_default(),
            key["name"].as_str().unwrap_or_default(),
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
    let done = checks.first().is_some_and(|c| c["source"] == "witness");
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
    }
    if checks.is_empty() {
        body = body.child(small(tk, t("transactions:signatures.none")));
    }
    let shown = if s.expanded { checks.len() } else { 1 };
    for (i, item) in checks.iter().take(shown).enumerate() {
        if i > 0 {
            body = body.child(rune::el().w_full().h(1.).fill(tk.border));
        }
        let stored = s.data["versions"] == true
            && item["wtxid"].is_string()
            && item["wtxid"] == s.data["verified"];
        body = body.child(check(tk, item, stored).key(format!("txd-signature-{i}")));
    }
    if s.data["first_save"] == true {
        body = body.child(small(tk, t("transactions:signatures.firstSave")));
    }
    if let Some(e) = &s.error {
        body = body.child(ui::error_line(tk, e.clone()));
    }
    let action = |key: &str, variant, label: String| {
        button(tk, key.to_owned(), variant, Size::Xs, None, &label, !s.busy)
    };
    let mut actions = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.375))
        .flex_wrap()
        .child(
            action(
                "txd-signatures-verify",
                Variant::Outline,
                t(if done {
                    "transactions:signatures.again"
                } else {
                    "transactions:signatures.verify"
                }),
            )
            .press_if(!s.busy, verify),
        );
    if count > 1 {
        let label = if s.expanded {
            t("transactions:signatures.less")
        } else {
            tc("transactions:signatures.all", count, &[])
        };
        actions = actions.child(
            action("txd-signatures-all", Variant::Ghost, label).on_press(|a: &mut App| {
                if let Some(o) = a.detail.open.as_mut() {
                    o.signatures.expanded ^= true;
                }
            }),
        );
    }
    if s.expanded && !s.data["next"].is_null() {
        actions = actions.child(
            action(
                "txd-signatures-older",
                Variant::Ghost,
                t("transactions:signatures.older"),
            )
            .press_if(!s.busy, older),
        );
    }
    if s.busy {
        actions = actions.child(ui::loading(tk.r(1.), tk.muted_fg));
    }
    Some(body.child(actions))
}

/// SYNTHETIC: `checks` as the daemon returns them for a 2-of-3 wallet.
pub(super) fn scene(app: &mut App, versions: bool, empty: bool) {
    // The demo wallet's own answer must not replace the sample.
    app.detail.targets.remove(TAG);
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
    let backup = key("f129ca60", "");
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
            "verified": "e0785c649a7fc83d".repeat(4), "checks": checks, "first_save": empty}),
        ..State::default()
    };
}

#[cfg(test)]
mod tests;
