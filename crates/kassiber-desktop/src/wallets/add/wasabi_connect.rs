//! "Connect to Wasabi": reads one wallet's history from the Wasabi running on this computer
//! (`ui.backends.wasabi.find` and `.history`), each only on its press. The panel says before the
//! first press what is read. The answer goes through the same import as pasted responses.

use rune::{El, TextEdit, col, row};
use serde_json::{Value, json};

use super::btcpay::form::{notice, notice_with, setup_field, sm_medium, xs};
use super::btcpay::model::Tone;
use super::btcpay::radio_card;
use super::setup::{code_text, info_box};
use super::{Form, st, stm, submit};
use crate::app::{App, Reply};
use crate::i18n::{t, tc, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button_busy};

pub const FIND: &str = "wallets.add.wasabi_find";
pub const READ: &str = "wallets.add.wasabi_read";

/// Where Wasabi keeps its settings, as the user finds it.
const FOLDER: &str = if cfg!(windows) {
    "%APPDATA%\\WalletWasabi\\Client"
} else {
    "~/.walletwasabi/client"
};

#[derive(Default)]
pub struct State {
    pending: bool,
    req: Option<(u64, Option<submit::Sent>)>,
    /// Wasabi's wallet names, once it answered.
    wallets: Option<Vec<String>>,
    /// The wallet the user picked.
    chosen: Option<String>,
    /// The last answer that was not `ready`.
    blocked: Option<Value>,
    error: Option<String>,
}

fn key(k: &str) -> String {
    format!("connections:add.wasabi.connect.{k}")
}

/// Whether this form reads from Wasabi, and has no history yet to import.
pub fn waiting(app: &App) -> bool {
    let f = &st(app).form;
    f.wasabi_mode == "connect"
        && super::meta::meta(super::selected(app).id).source_format == Some("wasabi_bundle")
        && f.wasabi_read.as_ref().is_none_or(|read| {
            count(read, "transactions") == 0
                || (!super::history_uses_existing(app) && covered(read).is_some_and(|c| c.1))
        })
}

/// Whether `m` holds most of the history: the same wallet, not one it traded with.
fn most(read: &Value, m: &Value) -> bool {
    count(m, "known") * 2 >= count(read, "transactions")
}

/// A wallet with its own source that already has this history, and whether it has most of it.
/// Importing again would count its coins twice.
fn covered(read: &Value) -> Option<(&Value, bool)> {
    if matches(read).any(|m| m["update"] == true && most(read, m)) {
        return None;
    }
    matches(read)
        .filter(|m| m["update"] != true)
        .max_by_key(|m| count(m, "known"))
        .map(|m| (m, most(read, m)))
}

/// The existing wallet the user chose to update: id and label. Pasted responses and files
/// never go there: only the read history was compared with it.
pub fn target(f: &Form) -> Option<(String, String)> {
    if f.wasabi_mode != "connect" {
        return None;
    }
    let id = f.wasabi_target.as_deref()?;
    let read = f.wasabi_read.as_ref()?;
    matches(read)
        .find(|m| m["wallet_id"] == id)
        .map(|m| (id.to_owned(), text_of(m, "wallet")))
}

fn matches(read: &Value) -> impl Iterator<Item = &Value> {
    read["matches"].as_array().into_iter().flatten()
}
fn count(v: &Value, k: &str) -> usize {
    v[k].as_u64().unwrap_or(0) as usize
}
fn text_of(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_owned()
}

/// Drops the picked history: another search or wallet replaces it.
fn forget(app: &mut App) {
    super::inputs_changed(app);
    let f = &mut stm(app).form;
    f.wasabi_read = None;
    f.wasabi_target = None;
}

fn send(app: &mut App, kind: &str, args: Value, tag: &'static str) {
    let epoch = {
        let s = stm(app);
        s.errors.remove("wasabiConnect");
        s.wasabi_connect.pending = true;
        s.wasabi_connect.blocked = None;
        s.wasabi_connect.error = None;
        s.form_gen
    };
    let sent = app.send_ticket_id(kind, args, tag);
    stm(app).wasabi_connect.req = Some((epoch, Some(sent)));
}

/// "Find Wasabi" — only on its press.
fn find(app: &mut App) {
    forget(app);
    let s = &mut stm(app).wasabi_connect;
    s.wallets = None;
    s.chosen = None;
    send(app, "ui.backends.wasabi.find", json!({}), FIND);
}

/// Reads the wallet the user pressed, and no other.
fn read(app: &mut App, name: String) {
    if st(app).wasabi_connect.pending {
        return;
    }
    forget(app);
    stm(app).wasabi_connect.chosen = Some(name.clone());
    send(
        app,
        "ui.backends.wasabi.history",
        json!({ "wallet": name }),
        READ,
    );
}

fn again(app: &mut App) {
    match st(app).wasabi_connect.chosen.clone() {
        // A wallet Wasabi no longer has needs a fresh list.
        Some(name) if !blocked_by(app, "not_found") => read(app, name),
        _ => find(app),
    }
}
fn blocked_by(app: &App, state: &str) -> bool {
    st(app)
        .wasabi_connect
        .blocked
        .as_ref()
        .is_some_and(|v| v["state"] == state)
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if !submit::req_matches(&st(app).wasabi_connect.req, st(app).form_gen, app) {
        return;
    }
    let s = &mut stm(app).wasabi_connect;
    s.pending = false;
    s.req = None;
    if let Some(error) = &r.error {
        s.error = Some(error.clone());
        return;
    }
    if r.data["state"] != "ready" {
        s.blocked = Some(r.data.clone());
        return;
    }
    if tag == FIND {
        s.wallets = Some(
            r.data["wallets"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect(),
        );
        return;
    }
    answered(app, r.data.clone());
}

fn answered(app: &mut App, read: Value) {
    let default = super::selected(app).title();
    let s = stm(app);
    // A wallet that already holds most of this history is this wallet: offer to update it.
    s.form.wasabi_target = matches(&read)
        .find(|m| m["update"] == true)
        .filter(|m| most(&read, m))
        .and_then(|m| m["wallet_id"].as_str().map(str::to_owned));
    // The wallet's own name, unless the user already typed one.
    let typed = s.form.label.text.trim();
    let earlier = s
        .wasabi_connect
        .wallets
        .iter()
        .flatten()
        .any(|name| name == typed);
    if typed.is_empty() || typed == default || earlier {
        s.form.label = TextEdit::new(text_of(&read, "wallet"));
    }
    s.form.wasabi_read = Some(read);
}

// ---- View ------------------------------------------------------------------------------------

fn press(app: &App, tk: &Tk, id: &str, label: &str, f: fn(&mut App)) -> El {
    let busy = st(app).wasabi_connect.pending;
    let b = button_busy(
        tk,
        id,
        Variant::Outline,
        Size::Sm,
        busy,
        None,
        &t(&key(label)),
        !busy,
    );
    row().child(if busy { b } else { b.on_press(f) })
}

/// What stopped it, in the user's terms, and "Try again".
fn blocked(app: &App, tk: &Tk, v: &Value) -> El {
    let k = match v["state"].as_str().unwrap_or("") {
        "not_installed" => "notInstalled",
        "rpc_off" => "rpcOff",
        "not_running" => "notRunning",
        "busy" => "busy",
        "login_refused" => "loginRefused",
        "other_network" => "otherNetwork",
        "remote_address" => "remoteAddress",
        "not_loaded" => "notLoaded",
        "not_found" => "notFound",
        _ => "unexpected",
    };
    let network = text_of(v, "network");
    let wallet = st(app).wasabi_connect.chosen.clone().unwrap_or_default();
    let vars = [
        ("network", network.as_str()),
        ("wallet", &wallet),
        ("path", FOLDER),
        ("setting", "\"JsonRpcServerEnabled\": true"),
        ("file", "Config.json"),
    ];
    let line = |s: &str| code_text(tk, &tr(&key(s), &vars), tk.muted_fg);
    let mut children = vec![sm_medium(tk, tr(&key(&format!("{k}Title")), &vars))];
    if k == "rpcOff" {
        children.extend(["rpcOffStep1", "rpcOffStep2", "rpcOffStep3", "rpcOffNote"].map(line));
    } else {
        children.push(line(&format!("{k}Body")));
    }
    col()
        .w_full()
        .gap(tk.r(0.75))
        .child(info_box(tk, children))
        .child(press(app, tk, "add-wasabi-retry", "retry", again))
}

/// What is read, said before anything is.
fn intro(app: &App, tk: &Tk) -> El {
    col()
        .w_full()
        .gap(tk.r(0.75))
        .child(info_box(
            tk,
            vec![
                xs(tk, t(&key("intro")), tk.fg),
                xs(tk, t(&key("reads")), tk.muted_fg),
                xs(tk, t(&key("never")), tk.muted_fg),
            ],
        ))
        .child(press(app, tk, "add-wasabi-find", "find", find))
}

fn card(tk: &Tk, id: String, on: bool, title: String, help: Option<String>) -> El {
    let mut children = vec![sm_medium(tk, title.clone())];
    children.extend(help.map(|h| xs(tk, h, tk.muted_fg)));
    radio_card(tk, &id, &title, on, (tk.r(0.75), tk.r(0.625)), children)
}

/// The wallet names, one of them picked.
fn wallets(app: &App, tk: &Tk, names: &[String]) -> El {
    let s = &st(app).wasabi_connect;
    let mut list = col().w_full().gap(tk.r(0.5)).role("radiogroup");
    for (i, name) in names.iter().enumerate() {
        let on = s.chosen.as_ref() == Some(name);
        let help = (on && s.pending).then(|| t(&key("reading")));
        let n = name.clone();
        list = list.child(
            card(tk, format!("add-wasabi-wallet-{i}"), on, name.clone(), help)
                .on_press(move |a: &mut App| read(a, n.clone())),
        );
    }
    setup_field(tk, &t(&key("walletsLabel")), list, None, None)
}

/// What was read, for the user to recognise their wallet.
fn summary(tk: &Tk, read: &Value) -> El {
    let n = |k: &str, label: &str| tc(&key(label), count(read, k), &[]);
    let day = |k: &str| {
        read[k]
            .as_str()
            .map(super::btcpay::format_medium)
            // The day is enough to recognise a history.
            .map(|time| time.split(", ").next().unwrap_or_default().to_owned())
            .unwrap_or_default()
    };
    let mut facts = vec![];
    if read["first"].is_string() {
        facts.push(tr(
            &key("period"),
            &[("first", &day("first")), ("last", &day("last"))],
        ));
    }
    for (k, label) in [("coinjoins", "coinjoins"), ("unconfirmed", "unconfirmed")] {
        if count(read, k) > 0 {
            facts.push(n(k, label));
        }
    }
    let mut box_ = vec![sm_medium(tk, n("transactions", "transactions"))];
    if !facts.is_empty() {
        box_.push(xs(tk, facts.join(" · "), tk.muted_fg));
    }
    box_.push(xs(tk, t(&key("undo")), tk.muted_fg));
    let mut out = col().w_full().gap(tk.r(0.75)).child(info_box(tk, box_));
    if read["syncing"] == true {
        out = out.child(notice(tk, Tone::Warning, t(&key("syncing"))));
    }
    if read["coins_unavailable"] == true && read["syncing"] != true {
        out = out.child(notice(tk, Tone::Neutral, t(&key("coinsUnavailable"))));
    }
    out
}

/// Update the wallet that already holds this history, or make a new one.
fn targets(app: &App, tk: &Tk, read: &Value) -> El {
    let chosen = st(app).form.wasabi_target.as_deref();
    let total = count(read, "transactions");
    let mut list = col().w_full().gap(tk.r(0.5)).role("radiogroup");
    for (i, m) in matches(read)
        .filter(|m| m["update"] == true)
        .take(3)
        .enumerate()
    {
        let id = text_of(m, "wallet_id");
        let help = tc(
            &key("targetUpdateHelp"),
            total,
            &[("known", &crate::format::count(count(m, "known")))],
        );
        let on = chosen == Some(id.as_str());
        list = list.child(
            card(
                tk,
                format!("add-wasabi-target-{i}"),
                on,
                tr(&key("targetUpdate"), &[("wallet", &text_of(m, "wallet"))]),
                Some(help),
            )
            .on_press(move |a: &mut App| pick_target(a, Some(id.clone()))),
        );
    }
    list = list.child(
        card(
            tk,
            "add-wasabi-target-new".into(),
            chosen.is_none(),
            t(&key("targetNew")),
            Some(t(&key("targetNewHelp"))),
        )
        .on_press(|a: &mut App| pick_target(a, None)),
    );
    setup_field(tk, &t(&key("targetLabel")), list, None, None)
}
fn pick_target(app: &mut App, id: Option<String>) {
    super::inputs_changed(app);
    stm(app).form.wasabi_target = id;
}

/// The panel. `existing`: the dialog already imports into a named wallet.
pub fn fields(app: &App, tk: &Tk, existing: bool) -> Vec<El> {
    let s = &st(app).wasabi_connect;
    let mut out = vec![];
    if let Some(error) = &s.error {
        out.push(notice_with(
            tk,
            Tone::Danger,
            vec![xs(tk, error.clone(), tk.fg)],
        ));
    }
    match &s.wallets {
        None if s.blocked.is_none() => out.push(intro(app, tk)),
        None => {}
        Some(names) if names.is_empty() => {
            out.push(info_box(tk, vec![xs(tk, t(&key("none")), tk.muted_fg)]));
            out.push(press(app, tk, "add-wasabi-retry", "retry", again));
        }
        Some(names) => out.push(wallets(app, tk, names)),
    }
    if let Some(v) = &s.blocked {
        out.push(blocked(app, tk, v));
    }
    if let Some(read) = &st(app).form.wasabi_read {
        out.push(summary(tk, read));
        let covered = covered(read).filter(|_| !existing);
        if let Some((m, whole)) = covered {
            let k = if whole { "covered" } else { "coveredPart" };
            let known = crate::format::count(count(m, "known"));
            let vars = [("wallet", text_of(m, "wallet")), ("known", known)];
            let vars = vars.each_ref().map(|(k, v)| (*k, v.as_str()));
            let tone = if whole { Tone::Neutral } else { Tone::Warning };
            let text = tc(&key(k), count(read, "transactions"), &vars);
            out.push(notice(tk, tone, text));
        }
        let whole = covered.is_some_and(|c| c.1);
        if !existing && !whole && matches(read).any(|m| m["update"] == true) {
            out.push(targets(app, tk, read));
        }
    }
    out
}

/// SYNTHETIC: the panel after Wasabi answered (`daemon` replies as the tests give them).
#[cfg(any(test, feature = "tooling"))]
pub fn scene(app: &mut App, answers: &[(&'static str, Value)]) {
    for (tag, data) in answers {
        if *tag == READ {
            stm(app).wasabi_connect.chosen = data["wallet"].as_str().map(str::to_owned);
        }
        stm(app).wasabi_connect.req = Some((st(app).form_gen, None));
        let reply = Reply {
            kind: String::new(),
            data: data.clone(),
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        on_reply(app, tag, &reply);
    }
}

#[cfg(any(test, feature = "tooling"))]
pub fn sample(matches: Value) -> Vec<(&'static str, Value)> {
    vec![
        (
            FIND,
            json!({"state": "ready", "wallets": ["Alltag", "Sparen"]}),
        ),
        (
            READ,
            json!({"state": "ready", "wallet": "Alltag", "transactions": 142, "coinjoins": 18,
                "unconfirmed": 1, "first": "2021-03-12T09:20:00Z", "last": "2026-12-20T18:02:00Z",
                "syncing": false, "coins_unavailable": false, "matches": matches,
                "read": "fixture-read"}),
        ),
    ]
}
