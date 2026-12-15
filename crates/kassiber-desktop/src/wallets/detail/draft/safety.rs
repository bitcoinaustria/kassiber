//! The graph check has a separate, one-shot reply ticket. It cannot consume a
//! signing reply or replace an editor error. Editing drops the entire check.
use super::*;

pub(super) fn ready(f: &Form) -> bool {
    f.step() == 1
        && !f.receiving
        && f.privacy.is_null()
        && f.privacy_pending.is_none()
        && !f.privacy_failed
        && f.pending.is_none()
        && f.usb.is_none()
        && f.leaving.is_none()
        && !f.exporting
}

pub(super) fn start(a: &mut App) -> bool {
    if !payment_scope(a) || a.wallets.detail.queue.busy() {
        return false;
    }
    request(a, Action::Privacy);
    if let Some(f) = &mut a.wallets.detail.draft {
        f.privacy_failed = f.privacy_pending.is_none();
    }
    true
}

pub(super) fn reply(a: &mut App, r: &Reply) -> bool {
    if !a
        .wallets
        .detail
        .draft
        .as_ref()
        .and_then(|f| f.privacy_pending.as_ref())
        .is_some_and(|ticket| ticket.answers(a))
    {
        return false;
    }
    if !payment_scope(a) {
        close(a);
        return true;
    }
    let d = &mut a.wallets.detail;
    let Some(f) = &mut d.draft else { return true };
    f.privacy_pending = None;
    let check = &r.data["privacy"];
    if r.error.is_none()
        && r.kind == "ui.wallets.signatures"
        && r.data["wallet"] == d.wallet
        && f.review
            .as_ref()
            .is_some_and(|v| v["review_id"].is_string() && v["review_id"] == r.data["review_id"])
        && check["seen"].is_array()
        && check["complete"].is_boolean()
        && ["links", "reuse", "unknown"]
            .iter()
            .all(|k| check[*k].is_u64())
    {
        f.privacy = check.clone();
    } else {
        f.privacy_failed = true;
    }
    true
}

fn hints(f: &Form, r: &Value) -> Vec<&'static str> {
    let mut keys = vec![];
    let p = &f.privacy;
    let facts = &r["hints"];
    if p["seen"].as_array().is_some_and(|v| !v.is_empty())
        || p["reuse"].as_u64().unwrap_or(0) > 0
        || facts["repeated"] == true
    {
        keys.push("reuse");
    }
    if facts["groups"] == true {
        keys.push("groups");
    } else if p["links"].as_u64().unwrap_or(0) > 0 {
        keys.push("links");
    }
    if facts["batch"] == true {
        keys.push("batch");
    }
    if facts["mixed"] == true {
        keys.push("mixed");
    }
    if facts["round"] == true {
        keys.push("round");
    }
    if p["complete"] == false {
        keys.push("incomplete");
    }
    keys
}
pub(super) fn notice(tk: &Tk, f: &Form, r: &Value) -> Option<El> {
    let keys = hints(f, r);
    let mut body = col().w_full().gap(tk.r(0.4)).key("wd-safety");
    if keys.is_empty() && !f.privacy_failed {
        return None;
    }
    if let Some(first) = keys.first() {
        let mut line = row()
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .child(crate::ui::ic(&I::SHIELD, tk.r(1.), tk.warn.text))
            .child(
                text(t(&format!("connections:safety.{first}")))
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .wrap()
                    .w(0.)
                    .grow(1.),
            );
        if keys.len() > 1 {
            line = line.child(
                crate::ui::icon_button(
                    tk,
                    "wd-safety-more",
                    if f.hints_open {
                        &I::CHEVRON_UP
                    } else {
                        &I::CHEVRON_DOWN
                    },
                    &t("connections:advanced.privacy"),
                )
                .on_press(|a: &mut App| {
                    if let Some(f) = &mut a.wallets.detail.draft {
                        f.hints_open = !f.hints_open;
                    }
                }),
            );
        }
        body = body.child(line);
        if f.hints_open {
            for key in &keys[1..] {
                body = body.child(ui::helper(tk, &t(&format!("connections:safety.{key}"))));
            }
        }
    }
    if f.privacy_failed && f.step() == 1 {
        body = body.child(
            row()
                .w_full()
                .center_y()
                .flex_wrap()
                .gap(tk.r(0.5))
                .child(
                    ui::helper(tk, &t("connections:advanced.privacyFailed"))
                        .w(0.)
                        .grow(1.),
                )
                .child(
                    button(
                        tk,
                        "wd-check-privacy",
                        Variant::Ghost,
                        Size::Sm,
                        Some(&I::REFRESH_CW),
                        &t("connections:advanced.privacy"),
                        true,
                    )
                    .on_press(|a: &mut App| {
                        start(a);
                    }),
                ),
        );
    }
    Some(body)
}
