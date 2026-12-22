//! What fills this wallet: its imported histories and the public keys of its accounts
//! (docs/reference/chain-observers.md#several-keys-in-one-wallet). They all belong to the one
//! wallet on this page. The Details tab lists them; the Status card says when a key is missing
//! or when the book holds this wallet a second time.
//!
//! The read is local and contains no key. A key typed here is dropped with its dialog.
use super::{App, El, I, Reply, Tab, TextEdit, Tk, Value, col, json, row, t, text, tr, ui};
use crate::{
    app::{Ticket, ToastTone},
    i18n::tc,
    settings::controls::PressIf,
    ui::button::{Size, Variant, button},
    wallets::conn::Conn,
};

pub(super) const TAG: &str = "wallets.detail.keys";
const KIND: &str = "ui.wallets.keys";
const ADD: &str = "ui.wallets.add_key";
const REMOVE: &str = "ui.wallets.remove_key";
const MERGE: &str = "ui.wallets.merge";
/// Wallet kinds that can hold keys; the daemon's `takes_keys` decides.
const KINDS: [&str; 5] = ["wasabi", "custom", "ledgerlive", "descriptor", "xpub"];

#[derive(Default)]
pub(super) struct State {
    /// The wallet and book generation the data was read for.
    wallet: String,
    generation: u64,
    pending: Option<Ticket>,
    data: Value,
    dialog: Option<Dialog>,
    spare: TextEdit,
}

struct Dialog {
    ask: Ask,
    pending: Option<Ticket>,
    error: Option<String>,
}

/// A change on its way. Kept apart from the dialog, which may close or reopen meanwhile, so the
/// answer still refreshes the wallet it changed.
pub(super) struct InFlight {
    ticket: Ticket,
    wallet: String,
    /// The texts of its toast.
    done: &'static str,
    adds: bool,
}

enum Ask {
    Add(Box<TextEdit>),
    /// One key by its id, or all of them.
    Remove(Option<String>),
    /// The other wallet that is this one: its id and name.
    Merge(String, String),
}

fn k(name: &str) -> String {
    format!("connections:detail.sources.{name}")
}

fn shown(a: &App) -> bool {
    super::current(a)
        .is_some_and(|c| KINDS.contains(&c.kind.as_str()) && super::wallet_chain(a, &c) != "liquid")
}

fn current(a: &App) -> Option<&State> {
    let s = &a.wallets.detail.keys;
    (shown(a) && s.wallet == a.wallets.detail.wallet).then_some(s)
}

/// Reads once per wallet and book state.
pub(super) fn poll(a: &mut App) -> bool {
    if !shown(a) {
        let left = !a.wallets.detail.keys.wallet.is_empty();
        a.wallets.detail.keys = State::default();
        return left;
    }
    let generation = a.book_generation;
    if current(a).is_some_and(|s| s.generation == generation) {
        return false;
    }
    let wallet = a.wallets.detail.wallet.clone();
    let args = json!({"wallet": wallet, "expected_scope": a.expected_scope()});
    let ticket = a.send_ticket(KIND, args, TAG);
    let s = &mut a.wallets.detail.keys;
    if s.wallet != wallet {
        *s = State::default();
    }
    s.wallet = wallet;
    s.generation = generation;
    s.pending = Some(ticket);
    true
}

fn answers(ticket: &Option<Ticket>, a: &App) -> bool {
    ticket.as_ref().is_some_and(|ticket| ticket.answers(a))
}

pub(super) fn reply(a: &mut App, r: &Reply) {
    let s = &a.wallets.detail.keys;
    if answers(&s.pending, a) {
        let live = current(a).is_some();
        let s = &mut a.wallets.detail.keys;
        s.pending = None;
        // A failed read leaves the card away: nothing on the page depends on it.
        if live {
            s.data = r.data["sources"].clone();
        }
        return;
    }
    let changes = &a.wallets.detail.source_changes;
    let Some(at) = changes.iter().position(|c| c.ticket.answers(a)) else {
        return;
    };
    let change = a.wallets.detail.source_changes.swap_remove(at);
    // Only the dialog that sent this request takes its answer.
    let dialog = &mut a.wallets.detail.keys.dialog;
    let mine = dialog
        .as_ref()
        .is_some_and(|d| d.pending.as_ref() == Some(&change.ticket));
    if let Some(error) = &r.error {
        let code = r.error_detail["code"].as_str().unwrap_or_default();
        let error = match code {
            "wallet_in_review" => t(&k("inReview")),
            "validation" if change.adds => t(&k("badKey")),
            _ => error.clone(),
        };
        match dialog.as_mut().filter(|_| mine) {
            Some(d) => {
                d.pending = None;
                d.error = Some(error);
            }
            None => a.toast(ToastTone::Error, &error, None, None),
        }
        return;
    }
    if mine {
        *dialog = None;
    }
    let label = r.data["wallet"]["label"].as_str().unwrap_or_default();
    a.toast(
        ToastTone::Success,
        &t(&k(&format!("{}Title", change.done))),
        Some(tr(
            &k(&format!("{}Body", change.done)),
            &[("wallet", label)],
        )),
        Some("wallet-sources"),
    );
    let kept = r.data["wallet"]["id"].as_str().unwrap_or_default();
    let shown = a.route.path() == format!("/connections/{}", change.wallet);
    if shown && !kept.is_empty() && kept != change.wallet {
        // The older of two merged wallets stays; this page showed the other.
        a.refresh_reads();
        a.navigate(&format!("/connections/{kept}"));
    } else if a.wallets.detail.wallet == change.wallet {
        super::reload(a);
    } else {
        a.refresh_reads();
    }
}

fn open(a: &mut App, ask: Ask) {
    if current(a).is_some() {
        a.wallets.detail.keys.dialog = Some(Dialog {
            ask,
            pending: None,
            error: None,
        });
    }
}

pub(super) fn open_add(a: &mut App) {
    let mut text = TextEdit::new("");
    text.focused = true;
    open(a, Ask::Add(Box::new(text)));
}

/// The dialog for the other wallet that is this one.
pub(super) fn open_merge(a: &mut App) {
    let Some(twice) = current(a).map(|s| s.data["twice"].clone()) else {
        return;
    };
    if let (Some(id), Some(name)) = (twice["wallet_id"].as_str(), twice["wallet"].as_str()) {
        open(a, Ask::Merge(id.to_owned(), name.to_owned()));
    }
}

/// Closes the dialog; true when one was open.
pub(super) fn close(a: &mut App) -> bool {
    a.wallets.detail.keys.dialog.take().is_some()
}

fn submit(a: &mut App) {
    let Some(s) = current(a) else { return };
    let Some(d) = s.dialog.as_ref().filter(|d| d.pending.is_none()) else {
        return;
    };
    let mut args = json!({"wallet": s.wallet, "expected_wallet_id": s.wallet,
        "expected_scope": a.expected_scope()});
    let (kind, done) = match &d.ask {
        Ask::Add(key) if key.text.trim().is_empty() => {
            let error = Some(t(&k("empty")));
            if let Some(d) = &mut a.wallets.detail.keys.dialog {
                d.error = error;
            }
            return;
        }
        Ask::Add(key) => {
            args["wallet_material"] = json!(key.text.trim());
            (ADD, "added")
        }
        Ask::Remove(Some(id)) => {
            args["key"] = json!(id);
            (REMOVE, "removed")
        }
        Ask::Remove(None) => {
            args["all"] = json!(true);
            (REMOVE, "removed")
        }
        Ask::Merge(id, _) => {
            args["into"] = json!(id);
            (MERGE, "merged")
        }
    };
    let wallet = s.wallet.clone();
    let ticket = a.send_ticket(kind, args, TAG);
    a.wallets.detail.source_changes.push(InFlight {
        ticket: ticket.clone(),
        wallet,
        done,
        adds: kind == ADD,
    });
    if let Some(d) = &mut a.wallets.detail.keys.dialog {
        d.pending = Some(ticket);
        d.error = None;
    }
}

// ---- View ------------------------------------------------------------------------------------

/// Whether another entry of the book is this wallet. Its coins are then not all counted here.
pub(super) fn twice(a: &App) -> bool {
    current(a).is_some_and(|s| s.data["twice"]["certain"] == true)
}

/// The Status card's rows: a missing key, and the same wallet a second time.
pub(super) fn status_rows(a: &App, tk: &Tk) -> Vec<El> {
    let Some(s) = current(a) else {
        return vec![];
    };
    let (_, _, amber) = ui::amber(tk);
    let line = |key: &str, glyph, ink, title: String, body: String, action: El| {
        ui::status_row(
            tk,
            key,
            glyph,
            ink,
            text(title).font(tk.tsm(500.)).color(ink).wrap().w_full(),
            vec![ui::status_detail(tk, body, tk.muted_fg)],
            vec![action],
        )
    };
    let action = |key: &str, label: &str| {
        button(
            tk,
            key,
            Variant::Outline,
            Size::Xs,
            None,
            &t(&k(label)),
            true,
        )
    };
    let mut rows = vec![];
    if let Some(n) = s.data["unexplained"].as_u64().filter(|n| *n > 0) {
        rows.push(line(
            "wd-status-key-missing",
            &I::KEY_ROUND,
            amber,
            t(&k("missingTitle")),
            tc(&k("missingBody"), n as usize, &[]),
            action("wd-key-missing-add", "add").on_press(open_add),
        ));
    }
    if let Some(name) = s.data["twice"]["wallet"].as_str() {
        // An offer, not a problem: shared transactions count once either way.
        let (title, body) = if twice(a) {
            ("twiceTitle", "twiceBody")
        } else {
            ("maybeTitle", "maybeBody")
        };
        rows.push(line(
            "wd-status-twice",
            &I::LINK_2,
            tk.fg,
            t(&k(title)),
            tr(&k(body), &[("wallet", name)]),
            action("wd-merge", "merge").on_press(open_merge),
        ));
    }
    rows
}

/// "Wasabi" for `wasabi_bundle`; the stored format where no source of the catalog has it.
fn format_name(format: &str) -> String {
    crate::overview::catalog::SOURCES
        .iter()
        .find(|s| crate::wallets::add::meta::meta(s.id).source_format == Some(format))
        .map_or_else(|| format.to_owned(), |s| s.title())
}

fn types(key: &Value) -> String {
    let types: Vec<&str> = key["script_types"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    match types.as_slice() {
        [one] => super::actions::script_type_label(one),
        _ => t(&k("allTypes")),
    }
}

fn source(tk: &Tk, key: String, glyph: &'static rune::Icon, title: String, note: String) -> El {
    row()
        .key(key)
        .w_full()
        .min_w(0.)
        .center_y()
        .gap(tk.r(0.75))
        .child(crate::ui::ic(glyph, tk.r(1.), tk.muted_fg))
        .child(
            col()
                .w(0.)
                .grow(1.)
                .gap(tk.r(0.125))
                .child(text(title).font(tk.tsm(500.)).color(tk.fg).wrap().w_full())
                .child(
                    text(note)
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap()
                        .w_full(),
                ),
        )
}

/// The Details tab's Sources card.
pub(super) fn card(a: &App, tk: &Tk) -> Option<El> {
    let s = current(a)?;
    if s.data["takes_keys"] != true {
        return None;
    }
    let keys = s.data["keys"].as_array()?;
    let histories = s.data["histories"].as_array()?;
    let mut body = col().w_full().px(tk.r(1.)).py(tk.r(0.75)).gap(tk.r(0.75));
    for (n, format) in histories.iter().filter_map(Value::as_str).enumerate() {
        let name = format_name(format);
        body = body.child(source(
            tk,
            format!("wd-source-{n}"),
            &I::FILE_TEXT,
            tr(&k("history"), &[("source", &name)]),
            t(&k("historyNote")),
        ));
    }
    for (n, key) in keys.iter().enumerate() {
        let note = if key["used"] == true {
            "used"
        } else {
            "unused"
        };
        let line = source(
            tk,
            format!("wd-key-{n}"),
            &I::KEY_ROUND,
            tr(&k("key"), &[("type", &types(key))]),
            t(&k(note)),
        );
        let id = key["id"].as_str().unwrap_or_default().to_owned();
        body = body.child(line.children((key["removable"] == true).then(|| {
            button(
                tk,
                format!("wd-key-remove-{n}"),
                Variant::Outline,
                Size::Xs,
                None,
                &t(&k("remove")),
                true,
            )
            .on_press(move |a: &mut App| open(a, Ask::Remove(Some(id.clone()))))
        })));
    }
    if keys.is_empty() && histories.is_empty() {
        body = body.child(ui::helper(tk, &t(&k("none"))));
    }
    // With a history the keys only go together: one alone would misstate the payments between
    // the accounts.
    if keys.len() > 1 && !histories.is_empty() {
        body = body.child(
            row().child(
                button(
                    tk,
                    "wd-keys-remove",
                    Variant::Ghost,
                    Size::Xs,
                    None,
                    &t(&k("removeAll")),
                    true,
                )
                .ml(-tk.r(0.625))
                .on_press(|a: &mut App| open(a, Ask::Remove(None))),
            ),
        );
    }
    let title = text(t(&k("title"))).font(tk.tsm(500.)).color(tk.fg);
    let add = button(
        tk,
        "wd-key-add",
        Variant::Ghost,
        Size::Xs,
        Some(&I::PLUS),
        &t(&k("add")),
        true,
    )
    .on_press(open_add)
    .my(-tk.r(0.25));
    Some(
        ui::card(tk)
            .key("wd-sources")
            .child(ui::strip(tk).justify_between().child(title).child(add))
            .child(body),
    )
}

pub(super) fn mount(a: &App, tk: &Tk, layer: &mut Vec<El>, c: &Conn) {
    let Some(d) = current(a).and_then(|s| s.dialog.as_ref()) else {
        return;
    };
    let vars = |wallet: &str| [("wallet", c.label.clone()), ("other", wallet.to_owned())];
    let say = |key: &str, other: &str| {
        let vars = vars(other);
        tr(&k(key), &vars.each_ref().map(|(k, v)| (*k, v.as_str())))
    };
    let (title, desc, confirm, variant) = match &d.ask {
        Ask::Add(_) => ("addTitle", say("addBody", ""), "add", Variant::Default),
        Ask::Remove(Some(_)) => (
            "removeTitle",
            say("removeBody", ""),
            "remove",
            Variant::Destructive,
        ),
        Ask::Remove(None) => (
            "removeAllTitle",
            say("removeAllBody", ""),
            "remove",
            Variant::Destructive,
        ),
        Ask::Merge(_, other) => (
            "mergeTitle",
            say("mergeBody", other),
            "merge",
            Variant::Default,
        ),
    };
    let title = t(&k(title));
    let mut items = vec![ui::dialog_header(tk, &title, &desc)];
    if let Ask::Add(key) = &d.ask {
        items.push(ui::textarea(
            tk,
            "wd-key-text",
            key,
            &t(&k("field")),
            "xpub…",
            tk.tsm(400.).mono(),
            tk.r(5.),
            |a| match &mut a.wallets.detail.keys.dialog {
                Some(Dialog {
                    ask: Ask::Add(key), ..
                }) => key,
                // The dialog closed while its field still had the focus.
                _ => &mut a.wallets.detail.keys.spare,
            },
        ));
    }
    if let Some(error) = &d.error {
        items.push(crate::ui::error_line(tk, error.clone()));
    }
    let busy = d.pending.is_some();
    items.push(ui::dialog_footer(
        tk,
        vec![
            button(
                tk,
                "wd-sources-cancel",
                Variant::Outline,
                Size::Sm,
                None,
                &t("common:actions.cancel"),
                true,
            )
            .on_press(|a: &mut App| {
                close(a);
            }),
            button(
                tk,
                "wd-sources-confirm",
                variant,
                Size::Sm,
                None,
                &t(&k(confirm)),
                !busy,
            )
            .busy(busy)
            .press_if(!busy, submit),
        ],
    ));
    ui::dialog(
        a,
        tk,
        layer,
        "wd-sources-dialog",
        tk.r(30.),
        &title,
        col().w_full().gap(tk.r(1.)).children(items),
        |a| {
            close(a);
        },
    );
}

/// SYNTHETIC: a Wasabi wallet with its history and both keys, or one of them missing.
pub(super) fn scene(a: &mut App, missing: bool, twice: bool) {
    let key = |id: &str, kind: &str| json!({"id": id, "script_types": [kind], "used": true, "removable": false});
    let mut keys = vec![key("a1", "p2wpkh")];
    if !missing {
        keys.push(key("b2", "p2tr"));
    }
    a.wallets.detail.tab = Tab::Details;
    a.wallets.detail.keys = State {
        wallet: a.wallets.detail.wallet.clone(),
        generation: a.book_generation,
        data: json!({"takes_keys": true, "keys": keys, "histories": ["wasabi_bundle"],
            "unexplained": if missing { 18 } else { 0 },
            "twice": twice.then(|| json!({"wallet_id": "other", "wallet": "Wasabi alt", "certain": true}))}),
        ..State::default()
    };
}

#[cfg(test)]
mod tests;
