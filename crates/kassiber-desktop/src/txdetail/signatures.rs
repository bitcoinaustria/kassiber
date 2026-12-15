//! Local signature evidence for the selected observation only. The daemon
//! resolves the account from the row, checks the native txid and rebinds the
//! policy before any explicit verification. This view never requests a sync.
use super::{Open, Tab};
use crate::{
    app::{App, Reply, Ticket},
    i18n::{t, tc},
    theme::Tk,
    ui::button::{Size, Variant, button},
    wallets::{payment_identity as identity, signature_receipt as receipt, signing_rule},
};
use rune::{El, row, text};
use serde_json::{Value, json};

pub(super) const TAG: &str = "txd.signatures";
const KIND: &str = "ui.wallets.inspection";

#[derive(Default)]
pub(super) struct State {
    generation: u64,
    asked: bool,
    pending: Option<Ticket>,
    data: Value,
    expanded: bool,
    error: Option<&'static str>,
    verifying: bool,
    requested: Vec<i64>,
    cursors: Vec<i64>,
}

pub(super) fn active(a: &App, o: &Open) -> bool {
    !a.locked
        && !a.prefs.hide_sensitive()
        && o.tab == Tab::Details
        && !o.loading
        && o.generation == Some(a.book_generation)
        && o.scope.as_ref().is_some_and(|s| {
            s == &a.expected_scope() && s["profile_id"].is_string() && s["workspace_id"].is_string()
        })
}

// Never infer the account rule from the number of keys on this receipt.
fn policy_size(data: &Value) -> Option<(usize, usize)> {
    let required = usize::try_from(data["required"].as_u64()?).ok()?;
    let total = usize::try_from(data["total"].as_u64()?).ok()?;
    (1..=total).contains(&required).then_some((required, total))
}

pub(super) fn poll(a: &mut App) -> bool {
    let Some(o) = a.detail.open.as_deref() else {
        return false;
    };
    if !active(a, o) {
        if o.proofs.asked {
            a.detail.open.as_mut().unwrap().proofs = State::default();
            return true;
        }
        return false;
    }
    if o.proofs.asked && o.proofs.generation == a.book_generation {
        return false;
    }
    if o.record.as_ref().and_then(identity).is_none() {
        return false;
    }
    request(a, false, Some(0));
    true
}

// A manual check in the wallet can finish while this payment is docked.
// Reload only this exact account and transaction. Never copy current labels
// from the roster or turn the update into another verification.
pub(crate) fn refresh_signatures(a: &mut App, checked: &Value) {
    let Some(o) = a.detail.open.as_deref().filter(|o| active(a, o)) else {
        return;
    };
    let Some((id, txid)) = o.record.as_ref().and_then(identity) else {
        return;
    };
    let s = &o.proofs;
    if s.generation != a.book_generation
        || s.data["supported"] != true
        || s.data["wallet"] != checked["wallet"]
        || s.data["policy"] != checked["policy"]
        || s.data["row"] != id
        || s.data["txid"] != txid
        || checked["events"][0]["txid"] != txid
        || checked["events"][0]["source"] != "witness"
        || (s.pending.is_some() && s.verifying)
    {
        return;
    }
    a.detail.open.as_mut().unwrap().proofs.pending = None;
    request(a, false, Some(0));
}

fn request(a: &mut App, verify: bool, cursor: Option<i64>) {
    let Some(o) = a.detail.open.as_deref().filter(|o| active(a, o)) else {
        return;
    };
    let Some((id, txid)) = o.record.as_ref().and_then(identity) else {
        return;
    };
    let s = &o.proofs;
    if s.pending.is_some() && s.generation == a.book_generation {
        return;
    }
    let mut args = json!({"row":id,"txid":txid,"action":"transaction"});
    let mut cursors = s.cursors.clone();
    if verify {
        if s.generation != a.book_generation
            || s.data["supported"] != true
            || s.data["row"] != id
            || s.data["txid"] != txid
        {
            return;
        }
        args["action"] = json!("verify_transaction");
        args["policy"] = s.data["policy"].clone();
        args["wallet"] = s.data["wallet"].clone();
        cursors.clear();
    } else {
        match cursor {
            Some(0) => cursors.clear(),
            Some(n) => cursors.push(n),
            None => {
                cursors.pop();
            }
        }
        if let Some(n) = cursors.last() {
            args["through"] = json!(n);
        }
    }
    let ticket = a.send_ticket(KIND, args, TAG);
    let s = &mut a.detail.open.as_mut().unwrap().proofs;
    if s.generation != a.book_generation {
        *s = State::default();
    }
    s.generation = a.book_generation;
    s.asked = true;
    s.error = None;
    s.pending = Some(ticket);
    s.verifying = verify;
    s.requested = cursors;
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    let Some(o) = a.detail.open.as_deref() else {
        return;
    };
    if !o.proofs.pending.as_ref().is_some_and(|t| t.answers(a)) {
        return;
    }
    let Some((row, txid)) = o
        .record
        .as_ref()
        .and_then(identity)
        .filter(|_| active(a, o) && o.proofs.generation == a.book_generation)
    else {
        a.detail.open.as_mut().unwrap().proofs = State::default();
        return;
    };
    let matches = o.proofs.data.is_null()
        || (o.proofs.data["wallet"] == r.data["wallet"]
            && o.proofs.data["policy"] == r.data["policy"]
            && policy_size(&o.proofs.data) == policy_size(&r.data));
    let valid = matches
        && r.error.is_none()
        && r.data["supported"] == true
        && r.data["row"] == row
        && r.data["txid"] == txid
        && r.data["policy"].is_string()
        && r.data["wallet"].is_string()
        && policy_size(&r.data).is_some()
        && (!o.proofs.verifying
            || (r.data["representative"]["source"] == "witness"
                && r.data["representative"]["txid"] == txid))
        && r.data["events"]
            .as_array()
            .is_some_and(|events| events.iter().all(|e| e["txid"] == txid));
    let s = &mut a.detail.open.as_mut().unwrap().proofs;
    s.pending = None;
    if valid {
        s.data = r.data.clone();
        s.cursors = std::mem::take(&mut s.requested);
        if s.verifying {
            // Show the exact result of a recheck, even when it predates the
            // first page of saved versions of this transaction.
            if s.data["representative"]["other_signers"] == "witness" {
                s.expanded = false;
            }
            crate::wallets::detail::refresh_proofs(a, &r.data["wallet"]);
            a.toast(
                crate::app::ToastTone::Success,
                &t("connections:proofs.success"),
                None,
                None,
            );
        }
    } else if r.error.is_some() {
        let code = r.error_detail["code"].as_str().unwrap_or_default();
        if matches!(
            code,
            "stale_context" | "draft_stale" | "book_network_mismatch"
        ) {
            s.data = Value::Null;
        }
        s.error = Some(match code {
            "signature_sync_required" => "connections:proofs.sync",
            "signature_mixed_keys" if s.verifying => "connections:proofs.mixedKeys",
            "signature_invalid" if s.verifying => "connections:pro.unverified",
            _ => "connections:proofs.failed",
        });
    } else {
        s.data = Value::Null;
    }
}

fn action(tk: &Tk, name: &str, label: &str) -> El {
    button(
        tk,
        format!("txd-checks-{name}"),
        Variant::Outline,
        Size::Xs,
        None,
        &t(label),
        true,
    )
}

fn toggle(a: &mut App) {
    if let Some(o) = &mut a.detail.open
        && o.proofs.pending.is_none()
    {
        o.proofs.expanded = !o.proofs.expanded;
        if !o.proofs.expanded && !o.proofs.cursors.is_empty() {
            request(a, false, Some(0));
        }
    }
}

pub(super) fn indicator(a: &App, tk: &Tk, o: &Open) -> Option<El> {
    use crate::{icons as I, ui::ic};
    let s = &o.proofs;
    if !active(a, o) || !s.asked || s.generation != a.book_generation {
        return None;
    }
    let (row_id, txid) = identity(o.record.as_ref()?)?;
    if s.data["supported"] != true || s.data["row"] != row_id || s.data["txid"] != txid {
        return None;
    }
    let (required, total) = policy_size(&s.data)?;
    let events = s.data["events"].as_array()?;
    let best = s
        .data
        .get("representative")
        .filter(|e| !e.is_null())
        .or_else(|| events.first())
        .unwrap_or(&Value::Null);
    if !events.is_empty() && best["txid"] != txid {
        return None;
    }
    let keys = best["names"].as_object().map_or(0, |names| names.len());
    let (source, icon, ink) = if s.pending.is_some() {
        ("connections:pro.checking", &I::CLOCK, tk.muted_fg)
    } else if best["other_signers"] == "witness" {
        (
            "connections:proofs.differentWitnesses",
            &I::CIRCLE_ALERT,
            tk.warn.text,
        )
    } else if best["other_signers"] == "psbt" {
        (
            "connections:proofs.differentProposal",
            &I::CIRCLE_ALERT,
            tk.warn.text,
        )
    } else if events.is_empty() {
        ("connections:proofs.none", &I::KEY_ROUND, tk.muted_fg)
    } else {
        crate::wallets::proof_style(tk, best["source"].as_str()?, keys, required)?
    };
    let mut hint = format!(
        "{} · {}\n{}",
        t("connections:workspace.signatures"),
        signing_rule(required, total),
        t(source)
    );
    if keys > 0 && best["other_signers"].is_null() && s.pending.is_none() {
        hint.push_str(&format!(
            " · {}\n{}",
            tc("connections:proofs.keys", keys, &[]),
            tc(
                "connections:proofs.count",
                s.data["checks"]
                    .as_u64()
                    .map_or(events.len(), |n| n as usize),
                &[]
            )
        ));
    }
    hint.push('\n');
    hint.push_str(&t(if s.expanded {
        "connections:proofs.collapse"
    } else {
        "connections:proofs.showAll"
    }));
    Some(
        row()
            .key("txd-checks-expand")
            .role("button")
            .focusable(true)
            .expanded(s.expanded)
            .center()
            .size(tk.r(1.7), tk.r(1.7))
            .radius(tk.r(0.5))
            .fill(if s.expanded {
                tk.muted
            } else {
                rune::Color::TRANSPARENT
            })
            .hover(tk.accent)
            .label(hint.clone())
            .help(hint)
            .child(ic(icon, tk.r(1.08), ink))
            .on_press(toggle),
    )
}

pub(super) fn view(a: &App, tk: &Tk, o: &Open) -> Option<El> {
    let s = &o.proofs;
    if !s.expanded && s.error.is_none() && s.data["representative"]["other_signers"].is_null() {
        return None;
    }
    panel(a, tk, o)
}

fn panel(a: &App, tk: &Tk, o: &Open) -> Option<El> {
    let s = &o.proofs;
    if !active(a, o) || !s.asked || s.generation != a.book_generation {
        return None;
    }
    let (row_id, txid) = identity(o.record.as_ref()?)?;
    if s.data.is_null()
        && let Some(message) = s.error
    {
        return Some(
            super::widgets::surface_inset(tk)
                .padding(tk.r(0.75))
                .gap(tk.r(0.6))
                .child(crate::ui::error_line(tk, t(message)))
                .child(
                    action(tk, "reload", "connections:accounts.reload")
                        .on_press(|a: &mut App| request(a, false, Some(0))),
                ),
        );
    }
    if s.data["supported"] != true || s.data["row"] != row_id || s.data["txid"] != txid {
        return None;
    }
    let (required, total) = policy_size(&s.data)?;
    let events = s.data["events"].as_array()?;
    let mut card = super::widgets::surface_inset(tk)
        .padding(tk.r(0.75))
        .gap(tk.r(0.7))
        .key("txd-signatures");
    let mut top = row()
        .key("txd-checks-header")
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(
            text(t("connections:workspace.signatures"))
                .font(tk.tsm(600.))
                .color(tk.fg)
                .role("heading"),
        )
        .child(
            text(signing_rule(required, total))
                .font(tk.txs(450.))
                .color(tk.muted_fg),
        )
        .child(rune::el().grow(1.));
    if s.pending.is_some() {
        top = top.child(
            text(t("connections:pro.checking"))
                .key("txd-checks-pending")
                .font(tk.txs(450.))
                .color(tk.muted_fg),
        );
    } else if !events.is_empty() {
        let checks = s.data["checks"]
            .as_u64()
            .map_or(events.len(), |n| n as usize);
        top = top.child(
            text(tc("connections:proofs.count", checks, &[]))
                .font(tk.txs(450.))
                .color(tk.muted_fg),
        );
    }
    card = card.child(top).children(crate::wallets::signer_difference(
        tk,
        &s.data["representative"],
    ));
    // A txid can have more than one valid set of witness signatures. The
    // newest saved receipt need not match the local copy. Only a successful
    // explicit check in this view resolves which version is locally present.
    let versions = s.data["representative"]["other_signers"] == "witness";
    let checked = s.verifying && s.pending.is_none() && s.error.is_none();
    if events.is_empty() {
        card = card.child(
            text(t("connections:proofs.none"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        );
    } else if s.expanded {
        for (i, e) in events.iter().enumerate() {
            if i != 0 {
                card = card.child(rune::el().w_full().h(1.).fill(tk.border));
            }
            card = card.child(receipt(a, tk, e, required, true)?.key(format!("txd-check-{i}")));
        }
        card = card.child(
            text(t("connections:proofs.hint"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        );
    } else if versions && !checked {
        card = card.child(
            text(t("connections:proofs.selectVersion"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        );
    } else {
        let best = s
            .data
            .get("representative")
            .filter(|e| e["txid"] == txid)
            .or_else(|| events.first())?;
        if versions {
            card = card.child(
                text(t("connections:proofs.result"))
                    .font(tk.txs(500.))
                    .color(tk.muted_fg),
            );
        }
        card = card.child(receipt(a, tk, best, required, versions)?.key("txd-check-summary"));
    }
    if s.data["representative"]["source"] == "psbt" {
        card = card.child(
            text(t("connections:proofs.proposalOnly"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap()
                .w_full(),
        );
    }
    if let Some(message) = s.error {
        card = card.child(crate::ui::error_line(tk, t(message)));
    }
    if s.pending.is_none()
        && (s.expanded || (versions && !checked) || s.data["representative"]["source"] != "witness")
    {
        let mut actions = row()
            .key("txd-checks-actions")
            .w_full()
            .center_y()
            .gap(tk.r(0.4))
            .flex_wrap();
        if s.expanded {
            if !s.cursors.is_empty() {
                actions = actions.child(
                    action(tk, "newer", "connections:pro.newer")
                        .on_press(|a: &mut App| request(a, false, None)),
                );
            }
            if let Some(n) = s.data["next"].as_i64() {
                actions = actions.child(
                    action(tk, "older", "connections:pro.older")
                        .on_press(move |a: &mut App| request(a, false, Some(n))),
                );
            }
        }
        actions = actions.child(rune::el().grow(1.)).child(
            action(
                tk,
                "verify",
                if s.data["representative"]["source"] == "witness" {
                    "connections:proofs.again"
                } else {
                    "connections:proofs.verify"
                },
            )
            .on_press(|a: &mut App| request(a, true, Some(0))),
        );
        card = card.child(actions);
    }
    Some(card)
}

#[derive(Copy, Clone)]
pub(super) enum Example {
    Empty,
    Proposal,
    Synced,
    Both,
    Different,
    Versions,
    CheckedVersion,
}

pub(super) fn scene(a: &mut App, expanded: bool, example: Example) {
    let scope = a.expected_scope();
    let Some(o) = a.detail.open.as_deref_mut() else {
        return;
    };
    let Some((id, txid)) = o.record.as_ref().and_then(identity) else {
        return;
    };
    o.generation = Some(a.book_generation);
    o.scope = Some(scope);
    let mut events = vec![];
    let versions = matches!(example, Example::Versions | Example::CheckedVersion);
    if versions || matches!(example, Example::Synced | Example::Both) {
        events.push(json!({"source":"witness","txid":txid,"wtxid":"1c3fb8d96e4a9270".repeat(4),"time":"2026-11-03T16:43:00Z","names":{"c7d82f40":"Alice","ad9b6af1":"Finance"}}));
    }
    if versions || matches!(example, Example::Different) {
        let time = if versions {
            "2026-11-03T16:32:00Z"
        } else {
            "2026-11-03T16:43:00Z"
        };
        events.push(json!({"source":"witness","txid":txid,"wtxid":"e0785c649a7fc83d".repeat(4),"time":time,"names":{"f129ca60":"Backup","ad9b6af1":"Finance"}}));
    }
    if matches!(
        example,
        Example::Proposal | Example::Both | Example::Different
    ) {
        events.push(json!({"source":"psbt","txid":txid,"time":"2026-11-03T16:19:29Z","names":{"c7d82f40":"Alice"}}));
    }
    let verifying = matches!(example, Example::CheckedVersion);
    let mut representative = events
        .get(usize::from(verifying))
        .cloned()
        .unwrap_or_default();
    if versions {
        representative["other_signers"] = json!("witness");
    }
    if matches!(example, Example::Different) {
        representative["other_signers"] = json!("psbt");
    }
    o.proofs = State {
        asked: true,
        generation: a.book_generation,
        verifying,
        expanded,
        data: json!({"supported":true,"row":id,"txid":txid,"wallet":"scene","policy":"example","required":2,"total":3,"checks":events.len(),"representative":representative,"events":events}),
        ..State::default()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy,
        tests::{answer, inject_ticket, quiet_app},
    };
    fn app() -> App {
        let mut a = quiet_app();
        a.prefs.privacy = Privacy::Normal;
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeProfileId":"p","activeWorkspaceId":"w"}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        let mut o = Open::new("row", Tab::Details, vec![]);
        o.scope = Some(a.expected_scope());
        o.generation = Some(a.book_generation);
        o.loading = false;
        o.record = Some(
            json!({"id":"row","asset":"BTC","chain":"bitcoin","amountSat":-234,"externalId":"ab".repeat(32)}),
        );
        a.detail.open = Some(Box::new(o));
        a
    }
    fn pending(a: &mut App) -> String {
        let id = a
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == TAG)
            .unwrap()
            .0
            .clone();
        crate::app::tests::drop_answers(a);
        id
    }

    #[test]
    fn icon_opens_local_history_without_dispatch_and_disappears_when_masked() {
        let mut a = app();
        scene(&mut a, false, Example::Both);
        let calls = a.sent.len();
        for expanded in [false, true, false] {
            let o = a.detail.open.as_ref().unwrap();
            assert!(indicator(&a, &a.tk(), o).is_some());
            assert_eq!(view(&a, &a.tk(), o).is_some(), expanded);
            toggle(&mut a);
        }
        assert_eq!(a.sent.len(), calls);
        a.prefs.privacy = Privacy::HideAll;
        let o = a.detail.open.as_ref().unwrap();
        assert!(indicator(&a, &a.tk(), o).is_none());
        assert!(view(&a, &a.tk(), o).is_none());
    }

    #[test]
    fn a_key_difference_is_shown_once_for_this_payment_only() {
        fn render(a: &App, _: &mut rune::Cx<App>) -> El {
            let o = a.detail.open.as_ref().unwrap();
            rune_kit::root(view(a, &a.tk(), o).unwrap_or_else(rune::el), vec![])
        }
        let mut rt = rune::App::new(rune::AppSpec::new("checks", (500., 760.), app, render))
            .headless_runtime((500., 760.), rune::Env::new(true, 1.));
        for (example, expanded, count) in [
            (Example::Different, false, 1),
            (Example::Different, true, 1),
            (Example::Both, true, 0),
            (Example::Proposal, false, 0),
            (Example::Synced, false, 0),
            (Example::Empty, false, 0),
        ] {
            rt.update(|a, _| scene(a, expanded, example));
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            let notice = t("connections:proofs.differentProposal");
            let elements = rt.elements();
            assert_eq!(
                elements
                    .iter()
                    .filter(|el| el.text.as_deref() == Some(&notice))
                    .count(),
                count
            );
        }
    }

    #[test]
    fn multiple_witnesses_only_name_a_single_quorum_for_the_explicit_result() {
        fn render(a: &App, _: &mut rune::Cx<App>) -> El {
            let o = a.detail.open.as_ref().unwrap();
            rune_kit::root(view(a, &a.tk(), o).unwrap_or_else(rune::el), vec![])
        }
        let mut rt = rune::App::new(rune::AppSpec::new("versions", (500., 760.), app, render))
            .headless_runtime((500., 760.), rune::Env::new(true, 1.));
        for (example, expanded, failed) in [
            (Example::Versions, false, false),
            (Example::Versions, true, false),
            (Example::CheckedVersion, false, false),
            (Example::CheckedVersion, false, true),
            (Example::Versions, false, false),
        ] {
            rt.update(|a, _| {
                scene(a, expanded, example);
                if failed {
                    a.detail.open.as_mut().unwrap().proofs.error = Some("connections:proofs.sync");
                }
            });
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            let elements = rt.elements();
            let has = |s: &str| elements.iter().any(|e| e.text.as_deref() == Some(s));
            let resolved = matches!(example, Example::CheckedVersion) && !failed;
            assert!(has(&t("connections:proofs.differentWitnesses")));
            assert_eq!(
                has(&t("connections:proofs.selectVersion")),
                !expanded && !resolved
            );
            assert_eq!(has(&t("connections:proofs.result")), resolved);
            assert_eq!(has("Backup"), expanded || resolved);
            assert_eq!(has("Alice"), expanded);
            assert_eq!(has("wtxid 1c3fb8d9…6e4a9270"), expanded);
            assert_eq!(has("wtxid e0785c64…9a7fc83d"), expanded || resolved);
            assert_eq!(has(&t("connections:pro.synced")), expanded || resolved);
        }
    }

    #[test]
    fn a_receipt_never_sets_the_signing_rule() {
        let mut data = json!({"required":2,"total":3,
            "events":[{"source":"psbt","names":{"abcdef01":"Alice"}}]});
        assert_eq!(policy_size(&data), Some((2, 3)));
        for invalid in [Value::Null, json!(1), json!(-1), json!("3")] {
            data["total"] = invalid;
            assert_eq!(policy_size(&data), None);
        }
        data["total"] = json!(3);
        data["required"] = json!(0);
        assert_eq!(policy_size(&data), None);
    }

    #[test]
    fn a_check_from_the_signer_view_only_rereads_the_matching_open_payment() {
        for scenario in [
            "same", "sibling", "other", "policy", "psbt", "locked", "hidden",
        ] {
            let mut a = app();
            scene(&mut a, true, Example::Proposal);
            let mut checked = json!({"wallet":"scene", "policy":"example",
                "events":[{"source":"witness","txid":"ab".repeat(32)}]});
            match scenario {
                "sibling" => checked["wallet"] = json!("another"),
                "other" => checked["events"][0]["txid"] = json!("cd".repeat(32)),
                "policy" => checked["policy"] = json!("replaced"),
                "psbt" => checked["events"][0]["source"] = json!("psbt"),
                "locked" => a.locked = true,
                "hidden" => a.prefs.privacy = Privacy::HideAll,
                _ => {}
            }
            refresh_signatures(&mut a, &checked);
            let calls: Vec<_> = a.sent.iter().filter(|(k, _)| k == KIND).collect();
            assert_eq!(calls.len(), usize::from(scenario == "same"), "{scenario}");
            if let Some((_, request)) = calls.first() {
                assert_eq!(request["row"], "row");
                assert_eq!(request["action"], "transaction");
                assert!(request.get("names").is_none());
                assert!(a.detail.open.as_ref().unwrap().proofs.expanded);
            }
        }
    }

    #[test]
    fn opening_the_row_is_a_read_and_checking_an_external_spend_is_explicit() {
        let mut a = app();
        let txid = "ab".repeat(32);
        assert!(poll(&mut a));
        assert!(!poll(&mut a));
        let sent: Vec<_> = a.sent.iter().filter(|(k, _)| k == KIND).collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].1["action"], "transaction");
        assert_eq!(sent[0].1["row"], "row");
        assert!(sent[0].1.get("wallet").is_none());
        let id = pending(&mut a);
        let mut page = json!({"supported":true,"wallet":"vault","row":"row","txid":txid,
              "policy":"policy","required":2,"total":3,"events":[]});
        answer(&mut a, &id, KIND, page.clone());
        a.pump();
        assert!(!poll(&mut a));
        let o = a.detail.open.as_ref().unwrap();
        assert!(indicator(&a, &a.tk(), o).is_some());
        assert!(view(&a, &a.tk(), o).is_none());
        assert_eq!(o.proofs.data["events"], json!([]));
        toggle(&mut a);
        assert!(view(&a, &a.tk(), a.detail.open.as_ref().unwrap()).is_some());
        request(&mut a, true, Some(0));
        request(&mut a, true, Some(0));
        let requests: Vec<_> = a
            .sent
            .iter()
            .filter(|(k, r)| k == KIND && r["action"] == "verify_transaction")
            .collect();
        assert_eq!(requests.len(), 1);
        for key in ["wallet", "row", "txid", "policy"] {
            assert_eq!(requests[0].1[key], page[key]);
        }
        let id = pending(&mut a);
        let witness = json!({"source":"witness","txid":txid,"time":"2026-01-02T03:04:05Z",
            "names":{"aa0000bb":"Finance","ff0000ee":"Alice"}});
        page["representative"] = witness.clone();
        page["checks"] = json!(1);
        page["events"] = json!([witness]);
        answer(&mut a, &id, KIND, page.clone());
        a.pump();
        assert!(a.read(KIND).is_none());
        assert_eq!(a.detail.open.as_ref().unwrap().proofs.data, page);
        request(&mut a, true, Some(0));
        let id = pending(&mut a);
        crate::app::tests::answer_error(
            &mut a,
            &id,
            json!({"code":"signature_sync_required","message":"Sync again"}),
        );
        a.pump();
        let o = a.detail.open.as_ref().unwrap();
        assert_eq!(o.proofs.error, Some("connections:proofs.sync"));
        assert_eq!(o.proofs.data, page);
        assert!(view(&a, &a.tk(), o).is_some());
        request(&mut a, true, Some(0));
        let id = pending(&mut a);
        crate::app::tests::answer_error(
            &mut a,
            &id,
            json!({"code":"signature_mixed_keys","message":"Different input approvals"}),
        );
        a.pump();
        let o = a.detail.open.as_ref().unwrap();
        assert_eq!(o.proofs.error, Some("connections:proofs.mixedKeys"));
        assert_eq!(o.proofs.data, page);
        request(&mut a, true, Some(0));
        let id = pending(&mut a);
        crate::app::tests::answer_error(
            &mut a,
            &id,
            json!({"code":"draft_stale","message":"Different policy"}),
        );
        a.pump();
        assert!(a.detail.open.as_ref().unwrap().proofs.data.is_null());
    }

    #[test]
    fn only_a_current_visible_outbound_record_can_receive_names() {
        for scenario in [
            "ok",
            "privacy",
            "reopen",
            "claim",
            "wrong-event",
            "refresh",
            "switch",
            "scope",
            "lock",
            "tab",
        ] {
            let mut a = app();
            let (id, ticket) = inject_ticket(&mut a, KIND, TAG);
            let o = a.detail.open.as_mut().unwrap();
            o.proofs = State {
                asked: true,
                pending: Some(ticket),
                generation: a.book_generation,
                ..Default::default()
            };
            match scenario {
                "privacy" => a.prefs.privacy = Privacy::HideAmounts,
                "claim" => o.record.as_mut().unwrap()["amountSat"] = json!(54),
                "reopen" => o.proofs = State::default(),
                "refresh" => a.book_generation += 1,
                "switch" => o.record.as_mut().unwrap()["id"] = json!("another"),
                "scope" => o.scope = Some(json!({"workspace_id":"w","profile_id":"other"})),
                "lock" => a.locked = true,
                "tab" => o.tab = Tab::Classify,
                _ => {}
            }
            let txid = "ab".repeat(32);
            let receipt = if scenario == "wrong-event" {
                "ff".repeat(32)
            } else {
                txid.clone()
            };
            answer(
                &mut a,
                &id,
                KIND,
                json!({"supported":true,"wallet":"vault","row":"row","txid":txid,
                "policy":"policy","required":1,"total":1,"events":[{"source":"witness","txid":receipt,"time":"today","names":{"aa00bb11":"Finance"}}]}),
            );
            a.pump();
            assert!(a.read(KIND).is_none());
            let o = a.detail.open.as_ref().unwrap();
            assert_eq!(
                indicator(&a, &a.tk(), o).is_some(),
                scenario == "ok",
                "{scenario}"
            );
        }
    }
    #[test]
    fn no_match_on_an_exchange_reference_lightning_or_liquid() {
        for (k, v) in [
            ("chain", json!("liquid")),
            ("asset", json!("LBTC")),
            ("amountSat", json!(10)),
            ("externalId", json!("not a txid")),
            ("externalId", json!("zz".repeat(32))),
        ] {
            let mut a = app();
            a.detail.open.as_mut().unwrap().record.as_mut().unwrap()[k] = v;
            assert!(!poll(&mut a));
        }
    }
}
