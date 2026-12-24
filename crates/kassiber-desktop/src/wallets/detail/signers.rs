//! The Details tab's Signers card: a Bitcoin wallet's signing rule, the
//! user's names for its keys and the payments whose signatures were checked.
//! Everything here is a local read or write of this book. Manage opens the keys'
//! attributes, device checks and setup files (`roster`).
use super::{
    App, El, I, Reply, Tab, TextEdit, Tk, Value, addresses, col, json, roster, row, t, text, ui,
};
use crate::{
    app::Ticket,
    i18n::tr,
    settings::controls::PressIf,
    txdetail::signatures::{checked_at, key_line, key_name, rule},
    ui::button::{Size, Variant, button, icon_button},
};

pub(super) const TAG: &str = "wallets.detail.signers";
const KIND: &str = "ui.wallets.signers";
const RENAME: &str = "ui.wallets.signers.rename";

#[derive(Default)]
pub(super) struct State {
    /// The wallet and book generation the data was read for.
    wallet: String,
    generation: u64,
    pending: Option<Ticket>,
    /// The request on its way asks for older payments.
    older: bool,
    data: Value,
    error: Option<String>,
    /// The key being named; its draft is `name`.
    editing: Option<String>,
    name: TextEdit,
}

fn shown(a: &App) -> bool {
    a.wallets.detail.tab == Tab::Details
        && super::current(a).is_some_and(|c| addresses::available(a, &c))
}

fn current(a: &App) -> Option<&State> {
    let s = &a.wallets.detail.signers;
    (shown(a) && s.wallet == a.wallets.detail.wallet && s.generation == a.book_generation)
        .then_some(s)
}

/// Reads once per wallet and book state while the Details tab is open.
pub(super) fn poll(a: &mut App) -> bool {
    if !shown(a) {
        let left = !a.wallets.detail.signers.wallet.is_empty();
        a.wallets.detail.signers = State::default();
        return left;
    }
    if current(a).is_some() {
        return false;
    }
    read(a);
    true
}

/// Reads the shown card again after a payment of its wallet was checked. A
/// name on its way to the book comes first; its reply lists the payments too.
pub(crate) fn reload(a: &mut App, wallet: &str) {
    if current(a)
        .is_some_and(|s| s.wallet == wallet && !(s.editing.is_some() && s.pending.is_some()))
    {
        read(a);
    }
}

fn read(a: &mut App) {
    let wallet = a.wallets.detail.wallet.clone();
    let args = json!({"wallet": wallet, "expected_scope": a.expected_scope()});
    let ticket = a.send_ticket(KIND, args, TAG);
    let generation = a.book_generation;
    let s = &mut a.wallets.detail.signers;
    if s.wallet != wallet {
        *s = State::default();
    }
    s.wallet = wallet;
    s.generation = generation;
    s.older = false;
    s.pending = Some(ticket);
}

fn older(a: &mut App) {
    let Some(s) = current(a) else { return };
    if s.pending.is_some() || s.data["next"].is_null() {
        return;
    }
    let args = json!({"wallet": s.wallet, "through": s.data["next"],
        "expected_scope": a.expected_scope()});
    let ticket = a.send_ticket(KIND, args, TAG);
    let s = &mut a.wallets.detail.signers;
    s.older = true;
    s.pending = Some(ticket);
}

fn save(a: &mut App) {
    let Some(s) = current(a) else { return };
    let Some(editing) = s.editing.clone().filter(|_| s.pending.is_none()) else {
        return;
    };
    let mut names = serde_json::Map::new();
    for signer in s.data["signers"].as_array().into_iter().flatten() {
        let Some(fingerprint) = signer["fingerprint"].as_str() else {
            return;
        };
        let name = if fingerprint == editing {
            json!(s.name.text.trim())
        } else {
            signer["name"].clone()
        };
        names.insert(fingerprint.to_owned(), name);
    }
    let args = json!({"wallet": s.wallet, "policy": s.data["policy"],
        "revision": s.data["revision"], "names": names, "expected_scope": a.expected_scope()});
    let ticket = a.send_ticket(RENAME, args, TAG);
    let s = &mut a.wallets.detail.signers;
    s.older = false;
    s.error = None;
    s.pending = Some(ticket);
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    if !a
        .wallets
        .detail
        .signers
        .pending
        .as_ref()
        .is_some_and(|ticket| ticket.answers(a))
    {
        return;
    }
    let live = current(a).is_some();
    let s = &mut a.wallets.detail.signers;
    s.pending = None;
    if !live {
        return;
    }
    if r.error.is_some() {
        s.error = Some(t(
            match r.error_detail["code"].as_str().unwrap_or_default() {
                "signer_name" => "connections:signers.invalidName",
                _ => "connections:signers.failed",
            },
        ));
        return;
    }
    if r.data["wallet"].as_str() != Some(&s.wallet) {
        return;
    }
    s.error = None;
    if s.older {
        let page = r.data["payments"].as_array().cloned().unwrap_or_default();
        if r.data["policy"] == s.data["policy"]
            && let Some(list) = s.data["payments"].as_array_mut()
        {
            list.extend(page);
            s.data["next"] = r.data["next"].clone();
        }
        return;
    }
    s.data = r.data.clone();
    if r.kind == RENAME {
        s.editing = None;
        // Open payments show these names too.
        let wallet = s.wallet.clone();
        crate::txdetail::signatures::reload(a, &wallet);
    }
}

fn edit(a: &mut App, fingerprint: Option<String>) {
    let s = &mut a.wallets.detail.signers;
    // The reply of a save on its way ends the edit it belongs to.
    if s.pending.is_some() {
        return;
    }
    let name = s.data["signers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|k| k["fingerprint"].as_str() == fingerprint.as_deref())
        .and_then(|k| k["name"].as_str())
        .unwrap_or_default();
    s.name = TextEdit::new(name);
    s.name.focused = fingerprint.is_some();
    s.error = None;
    s.editing = fingerprint;
}

fn signer(tk: &Tk, s: &State, fingerprint: &str, name: &str) -> El {
    let line = row().w_full().min_w(0.).center_y().gap(tk.r(0.5));
    let busy = s.pending.is_some();
    if s.editing.as_deref() == Some(fingerprint) {
        if busy {
            return line
                .child(key_line(tk, fingerprint, s.name.text.trim()).w(0.).grow(1.))
                .child(crate::ui::loading(tk.r(1.), tk.muted_fg));
        }
        return line
            .flex_wrap()
            .child(
                ui::input_submit(
                    tk,
                    "wd-signer-name",
                    &s.name,
                    &tr("connections:signers.nameFor", &[("key", fingerprint)]),
                    &t("connections:signers.placeholder"),
                    |a| &mut a.wallets.detail.signers.name,
                    false,
                    save,
                )
                .grow(1.)
                .min_w(tk.r(9.)),
            )
            .child(
                button(
                    tk,
                    "wd-signer-save",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("common:actions.save"),
                    true,
                )
                .on_press(save),
            )
            .child(
                button(
                    tk,
                    "wd-signer-cancel",
                    Variant::Ghost,
                    Size::Sm,
                    None,
                    &t("common:actions.cancel"),
                    true,
                )
                .on_press(|a: &mut App| edit(a, None)),
            );
    }
    let id = fingerprint.to_owned();
    line.child(key_line(tk, fingerprint, name).w(0.).grow(1.))
        .child(
            icon_button(
                tk,
                format!("wd-signer-{fingerprint}"),
                Variant::Ghost,
                tk.r(1.75),
                &I::PENCIL,
                tk.r(0.875),
                tr("connections:signers.nameFor", &[("key", fingerprint)]),
            )
            .disabled(busy)
            .press_if(!busy, move |a| edit(a, Some(id.clone()))),
        )
}

fn payment(tk: &Tk, p: &Value) -> El {
    let txid = p["txid"].as_str().unwrap_or_default();
    let names = p["keys"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|k| match key_name(k) {
            name if name.is_empty() => k["fingerprint"].as_str().unwrap_or_default().to_owned(),
            name => name,
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let line = row()
        .key(format!("wd-signed-{txid}"))
        .w_full()
        .min_w(0.)
        .center_y()
        .gap(tk.r(0.75))
        .py(tk.r(0.35))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .gap(tk.r(0.125))
                .child(
                    text(names.clone())
                        .font(tk.tsm(500.))
                        .color(tk.fg)
                        .truncate(),
                )
                .child(
                    text(checked_at(p))
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .truncate(),
                ),
        )
        .child(
            text(crate::txdetail::draft::short_txid(txid))
                .font(tk.txs(450.).mono())
                .color(tk.muted_fg),
        );
    match p["row"].as_str() {
        None => line,
        Some(id) => {
            let id = id.to_owned();
            line.role("button")
                .label(format!("{names}, {txid}"))
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .radius(tk.r(0.35))
                .hover(tk.accent)
                .focus_highlight(tk.accent)
                .on_press(move |a: &mut App| crate::txdetail::open(a, &id, "details"))
        }
    }
}

pub(super) fn card(a: &App, tk: &Tk) -> Option<El> {
    let s = current(a)?;
    if s.data.is_null() {
        // The first read failed. Dropping the state asks again.
        let retry = button(
            tk,
            "wd-signers-retry",
            Variant::Outline,
            Size::Xs,
            None,
            &t("common:actions.retry"),
            true,
        )
        .on_press(|a: &mut App| a.wallets.detail.signers = State::default());
        let body = col()
            .w_full()
            .padding(tk.r(1.))
            .gap(tk.r(0.5))
            .items_start()
            .child(crate::ui::error_line(tk, s.error.clone()?))
            .child(retry);
        return Some(frame(a, tk, None, body));
    }
    if s.data["supported"] != true {
        // Checks do not cover legacy and nested scripts. Their keys still have names.
        let c = super::current(a).filter(|c| roster::available(a, c))?;
        let body = col()
            .w_full()
            .px(tk.r(1.))
            .py(tk.r(0.75))
            .child(ui::helper(tk, &t("connections:workspace.namesHelp")));
        return Some(frame(a, tk, roster::rule(a, &c), body));
    }
    let mut body = col()
        .w_full()
        .px(tk.r(1.))
        .py(tk.r(0.75))
        .gap(tk.r(0.5))
        .children(s.data["signers"].as_array()?.iter().map(|k| {
            signer(
                tk,
                s,
                k["fingerprint"].as_str().unwrap_or_default(),
                k["name"].as_str().unwrap_or_default(),
            )
        }));
    if s.editing.is_some() && s.data["first_save"] == true {
        body = body.child(ui::helper(tk, &t("transactions:signatures.firstSave")));
    }
    if let Some(e) = &s.error {
        body = body.child(crate::ui::error_line(tk, e.clone()));
    }
    let payments = s.data["payments"].as_array()?;
    body = body.child(
        text(t(if payments.is_empty() {
            "connections:signers.empty"
        } else {
            "connections:signers.checked"
        }))
        .font(tk.txs(if payments.is_empty() { 400. } else { 600. }))
        .color(tk.muted_fg)
        .pt(tk.r(0.375))
        .wrap()
        .w_full(),
    );
    body = body.children(payments.iter().map(|p| payment(tk, p)));
    if !s.data["next"].is_null() {
        let ready = s.pending.is_none();
        body = body.child(
            button(
                tk,
                "wd-signers-older",
                Variant::Ghost,
                Size::Xs,
                None,
                &t("transactions:signatures.older"),
                ready,
            )
            .press_if(ready, older),
        );
    }
    Some(frame(a, tk, Some(rule(&s.data)), body))
}

fn frame(a: &App, tk: &Tk, rule: Option<String>, body: El) -> El {
    let title = text(t("connections:signers.title"))
        .font(tk.tsm(500.))
        .color(tk.fg);
    let rule = rule.map(|r| text(r).font(tk.txs(450.)).color(tk.muted_fg));
    ui::card(tk)
        .key("wd-signers")
        .child(
            ui::strip(tk)
                .child(title)
                .child(rune::el().grow(1.))
                .children(rule)
                .children(roster::entry(a, tk)),
        )
        .child(body)
}

/// SYNTHETIC: a 2-of-3 wallet with one checked payment.
pub(super) fn scene(a: &mut App) {
    let keys = json!([
        {"fingerprint": "ad9b6af1", "name": "Finance"},
        {"fingerprint": "c7d82f40", "name": "Alice"},
        {"fingerprint": "f129ca60", "name": ""}
    ]);
    let signed = [keys[0].clone(), keys[1].clone()];
    a.wallets.detail.tab = Tab::Details;
    a.wallets.detail.signers = State {
        wallet: a.wallets.detail.wallet.clone(),
        generation: a.book_generation,
        data: json!({"supported": true, "wallet": a.wallets.detail.wallet, "policy": "scene",
            "revision": 3, "required": 2, "total": 3, "signers": keys, "next": null,
            "payments": [{"source": "witness", "txid": "8843deda792b165b".repeat(4),
                "time": "2026-11-03T16:32:00Z", "keys": signed, "count": 1, "row": null}]}),
        ..State::default()
    };
}

#[cfg(test)]
mod tests;
