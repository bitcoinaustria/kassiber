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

/// A suggestion belongs only to the exact editable quote that displayed it.
/// Re-enter ordinary manual coin control, leaving review and signing untouched.
fn try_one(a: &mut App, serial: u64, quote_id: &str, index: usize) {
    if !quote::composing(a) || a.wallets.detail.queue.busy() {
        return;
    }
    let d = &mut a.wallets.detail;
    let Some(f) = &mut d.draft else { return };
    let Some((r, _)) = quote::current(f, &d.wallet).and_then(|q| q.view.as_ref()) else {
        return;
    };
    if f.serial != serial
        || f.selected.len() < 2
        || !same_inputs(f, r)
        || r["review_id"] != quote_id
        || r["hints"]["single_input_index"] != index
        || !source_matches(f, &d.wallet)
        || f.leaving.is_some()
    {
        return;
    }
    let Some((op, &value)) = f.selected.iter().nth(index) else {
        return;
    };
    if d.queue.blocked(op) {
        return;
    }
    f.selected = [(op.clone(), value)].into();
    f.automatic = None;
    f.before_max = None;
    f.show_auto_inputs = false;
    f.choosing = false;
    f.page = 0;
    f.quote = Default::default();
    f.slider = Default::default();
    f.error = None;
}

pub(super) fn comparison(tk: &Tk, f: &Form, r: &Value) -> Option<El> {
    if f.review.is_some()
        || !f.payment.editable()
        || f.payment.max
        || f.payment.self_spend
        || f.payment.payees.len() != 1
        || f.payment.deduct.is_some()
        || !same_inputs(f, r)
    {
        return None;
    }
    let id = r["review_id"].as_str()?.to_owned();
    let serial = f.serial;
    let many = f.selected.len() > 1;
    let mut body = col()
        .key("wd-privacy-preview")
        .gap(tk.r(0.35))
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
    if many
        && let Some(n) = r["hints"]["single_input_index"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n < f.selected.len())
    {
        let note = crate::i18n::tr(
            "privacyMirror:trail.explain",
            &[
                ("n", &(n + 1).to_string()),
                ("amount", &sats(r["input_values_sat"][n].as_u64()?)),
            ],
        );
        body = body.child(ui::helper(tk, &note).w_full()).child(
            button(
                tk,
                "wd-try-single",
                Variant::Outline,
                Size::Sm,
                None,
                &t("privacyMirror:trail.try"),
                true,
            )
            .on_press(move |a: &mut App| try_one(a, serial, &id, n)),
        );
    }
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_current_multi_input_quote_can_change_the_editor() {
        for case in ["current", "stale", "edited", "hidden", "index"] {
            let mut a = super::super::page::tests::payment();
            super::super::scene_pair(&mut a, false);
            let f = a.wallets.detail.draft.as_mut().unwrap();
            let serial = f.serial;
            let (r, _) = f.quote.view.as_mut().unwrap();
            r["hints"] = json!({"single_input_index":0});
            if case == "edited" {
                f.payment.rate = TextEdit::new("10");
            }
            if case == "hidden" {
                a.prefs.privacy = crate::app::Privacy::HideAll;
            }
            try_one(
                &mut a,
                serial,
                if case == "stale" { "other" } else { "scene" },
                usize::from(case == "index"),
            );
            let f = a.wallets.detail.draft.as_ref().unwrap();
            assert_eq!(
                f.selected.len(),
                if case == "current" { 1 } else { 2 },
                "{case}"
            );
            assert_eq!(f.quote.view.is_none(), case == "current");
            assert!(f.review.is_none() && !f.signing && f.pending.is_none());
        }
    }
}
