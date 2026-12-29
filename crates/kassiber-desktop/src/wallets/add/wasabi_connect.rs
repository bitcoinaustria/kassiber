//! "Connect to Wasabi": reads one wallet's history from the Wasabi running on this computer
//! (`ui.backends.wasabi.find` and `.history`), each only on its press, which looks again for a
//! while when Wasabi is not ready. The panel says before the
//! first press what is read. The keys of the wallet's accounts are a third read, only after a
//! yes of their own (`.keys`, after the import). The history goes through the same import as pasted responses.

use rune::{El, TextEdit, Tx, col, row};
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

/// Seconds between two looks, and how long Kassiber keeps looking after a press.
const LOOK: f64 = 5.0;
const PATIENCE: f64 = 300.0;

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
    /// The pressed request, sent again while Wasabi is not ready.
    asked: Option<(&'static str, Value, &'static str)>,
    /// When to look next, and when to stop.
    look: Option<(f64, f64)>,
}

fn key(k: &str) -> String {
    format!("connections:add.wasabi.connect.{k}")
}

/// Whether this form reads from Wasabi, and has nothing to import yet, or at all.
pub fn waiting(app: &App) -> bool {
    let f = &st(app).form;
    f.wasabi_mode == "connect"
        && super::meta::meta(super::selected(app).id).source_format == Some("wasabi_bundle")
        && f.wasabi_read.as_ref().is_none_or(|read| {
            count(read, "transactions") == 0
                || matches!(place(app, read), Place::Covered | Place::Other)
        })
}

/// Where the read history goes. The daemon recognised the wallet; nobody has to choose.
#[derive(PartialEq)]
enum Place {
    /// A new wallet, or the existing one this dialog was opened for.
    Here,
    /// The wallet in the book that has this history gets what is missing.
    Update,
    /// That wallet watches single addresses or has another source, and gains nothing.
    Covered,
    /// The dialog was opened for a wallet, and the history is another one's.
    Other,
}
fn place(app: &App, read: &Value) -> Place {
    let same = &read["same"];
    if !same.is_object() {
        return Place::Here;
    }
    if super::history_uses_existing(app) {
        return match super::history_target(app) {
            Some(wallet) if wallet["id"] == same["wallet_id"] => Place::Here,
            _ => Place::Other,
        };
    }
    if same["update"] == true {
        Place::Update
    } else {
        Place::Covered
    }
}

/// Whether the read history goes into a new wallet, which needs a name.
pub fn names_wallet(app: &App) -> bool {
    !waiting(app) && target(&st(app).form).is_none()
}

/// The wallet in the book this history belongs to: id and label. Pasted responses and files
/// never go there: only the read history was compared with it.
pub fn target(f: &Form) -> Option<(String, String)> {
    let same = &f.wasabi_read.as_ref()?["same"];
    (f.wasabi_mode == "connect" && same["update"] == true)
        .then(|| (text_of(same, "wallet_id"), text_of(same, "wallet")))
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
    // The yes was for the wallet read before.
    f.wasabi_keys = false;
}

fn send(app: &mut App, kind: &'static str, args: Value, tag: &'static str) {
    let s = stm(app);
    s.errors.remove("wasabiConnect");
    s.wasabi_connect.blocked = None;
    s.wasabi_connect.error = None;
    s.wasabi_connect.look = None;
    s.wasabi_connect.asked = Some((kind, args, tag));
    ask(app);
}

fn ask(app: &mut App) {
    let s = stm(app);
    let epoch = s.form_gen;
    let Some((kind, args, tag)) = s.wasabi_connect.asked.clone() else {
        return;
    };
    s.wasabi_connect.pending = true;
    let sent = app.send_ticket_id(kind, args, tag);
    stm(app).wasabi_connect.req = Some((epoch, Some(sent)));
}

/// What the user ends in Wasabi: starting it, loading it, opening the wallet.
fn passes(state: &str) -> bool {
    matches!(
        state,
        "not_running" | "busy" | "not_loaded" | "rpc_off" | "login_refused"
    )
}

/// Repeats the pressed request while its panel is on screen and Wasabi is not ready.
pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let s = st(app);
    let Some((next, end)) = s.wasabi_connect.look else {
        return false;
    };
    if s.wasabi_connect.pending
        || app.locked
        || app.prefs.hide_sensitive()
        || !app.ov.add_open
        || s.step != super::Step::Setup
        || !waiting(app)
        || importing(app)
    {
        return false;
    }
    if app.clock >= end {
        stm(app).wasabi_connect.look = None;
        return true;
    }
    if app.clock >= next {
        ask(app);
        return true;
    }
    tx.wake_after(std::time::Duration::from_secs_f64(next - app.clock));
    false
}

/// The daemon holds one history: a second read would take it from an import on its way.
fn importing(app: &App) -> bool {
    let s = st(app);
    let mut jobs = s.job.iter().chain(&s.background_jobs);
    jobs.any(|job| job.form.wasabi_mode == "connect" && job.form.wasabi_read.is_some())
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
    if st(app).wasabi_connect.pending || importing(app) {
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
    let clock = app.clock;
    let s = &mut stm(app).wasabi_connect;
    s.pending = false;
    s.req = None;
    s.blocked = None;
    let end = s.look.take().map_or(clock + PATIENCE, |(_, end)| end);
    if r.error_detail["code"] == "project_operation_in_progress" && clock < end {
        // A refresh has the book.
        s.look = Some((clock + LOOK, end));
        return;
    }
    if let Some(error) = &r.error {
        s.error = Some(match r.error_detail["code"].as_str() {
            Some("network_egress_disabled") => t(&key("errorOffline")),
            Some("validation") => t(&key("errorSettings")),
            _ => error.clone(),
        });
        return;
    }
    if r.data["state"] != "ready" {
        s.blocked = Some(r.data.clone());
        let state = r.data["state"].as_str().unwrap_or("");
        // Building a long history can take Wasabi longer than the time it gets. Asking for it
        // again and again would only keep it busy, so that stays the user's press.
        if passes(state) && !(tag == READ && state == "busy") && clock < end {
            s.look = Some((clock + LOOK, end));
        }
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
    // The wallet's own name, unless the user already typed one.
    let typed = s.form.label.text.trim();
    let earlier = s
        .wasabi_connect
        .wallets
        .iter()
        .flatten()
        .any(|name| name == typed);
    // Another tab has its own name by now.
    let here = s.form.wasabi_mode == "connect";
    if here && (typed.is_empty() || typed == default || earlier) {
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

/// What stopped it, in the user's terms, and "Try again" once Kassiber stopped looking.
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
    let next = if st(app).wasabi_connect.look.is_some() {
        row()
            .center_y()
            .gap(tk.r(0.5))
            .child(crate::ui::loading(tk.r(1.0), tk.muted_fg))
            .child(xs(tk, t(&key("looking")), tk.muted_fg).role("status"))
    } else {
        press(app, tk, "add-wasabi-retry", "retry", again)
    };
    col()
        .w_full()
        .gap(tk.r(0.75))
        .child(info_box(tk, children))
        .child(next)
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
        let help = (on && s.pending && s.look.is_none()).then(|| t(&key("reading")));
        let n = name.clone();
        list = list.child(
            card(tk, format!("add-wasabi-wallet-{i}"), on, name.clone(), help)
                .on_press(move |a: &mut App| read(a, n.clone())),
        );
    }
    setup_field(tk, &t(&key("walletsLabel")), list, None, None)
}

/// The day of `time` without its hour: enough to recognise a history.
fn date(time: &str) -> String {
    let text = super::btcpay::format_medium(time);
    text.rsplit_once(", ")
        .map_or(text.clone(), |(day, _)| day.to_owned())
}

/// What was read, for the user to recognise their wallet.
fn summary(tk: &Tk, read: &Value) -> El {
    let n = |k: &str, label: &str| tc(&key(label), count(read, k), &[]);
    let day = |k: &str| read[k].as_str().map(date).unwrap_or_default();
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

/// What Kassiber does with the history, where it is not a new wallet.
fn recognised(app: &App, tk: &Tk, read: &Value) -> Option<El> {
    let k = match place(app, read) {
        Place::Here => return None,
        Place::Update => "sameUpdate",
        Place::Covered => "sameCovered",
        Place::Other => "sameOther",
    };
    let wallet = text_of(&read["same"], "wallet");
    let text = tr(&key(k), &[("wallet", &wallet)]);
    Some(notice(tk, Tone::Neutral, text))
}

/// The extra yes for the keys. The daemon reads and stores them; the app never sees one.
fn keys_offer(app: &App, tk: &Tk) -> El {
    let on = st(app).form.wasabi_keys;
    let toggle = |a: &mut App| {
        let f = &mut stm(a).form;
        f.wasabi_keys = !f.wasabi_keys;
    };
    col()
        .w_full()
        .gap(tk.r(0.25))
        .child(super::setup::checkbox(
            tk,
            "add-wasabi-keys",
            on,
            &t(&key("keys")),
            false,
            toggle,
        ))
        .child(xs(tk, t(&key("keysHelp")), tk.muted_fg).pl(tk.r(1.5)))
}

/// The request for the keys after the import, when the user said yes: Wasabi's name of the
/// wallet, and the wallet they go into.
pub fn keys_request(f: &Form, into: &Value) -> Option<Value> {
    let read = f.wasabi_read.as_ref()?;
    (f.wasabi_mode == "connect" && f.wasabi_keys)
        .then(|| json!({"wallet": read["wallet"], "into": into}))
}

/// The panel.
pub fn fields(app: &App, tk: &Tk) -> Vec<El> {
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
        out.extend(recognised(app, tk, read));
        if matches!(place(app, read), Place::Here | Place::Update) {
            out.push(keys_offer(app, tk));
        }
    }
    out
}

/// SYNTHETIC: the panel after Wasabi answered (`daemon` replies as the tests give them).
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

#[cfg(test)]
pub fn pick(app: &mut App, name: &str) {
    read(app, name.to_owned());
}

pub fn sample(same: Value) -> Vec<(&'static str, Value)> {
    vec![
        (
            FIND,
            json!({"state": "ready", "wallets": ["Alltag", "Sparen"]}),
        ),
        (
            READ,
            json!({"state": "ready", "wallet": "Alltag", "transactions": 142, "coinjoins": 18,
                "unconfirmed": 1, "first": "2021-03-12T09:20:00Z", "last": "2026-12-20T18:02:00Z",
                "syncing": false, "coins_unavailable": false, "same": same,
                "read": "fixture-read"}),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use crate::i18n::{Lang, lang, set_lang};

    #[test]
    fn the_period_keeps_its_year_in_both_languages() {
        let before = lang();
        for lang in [Lang::En, Lang::De] {
            set_lang(lang);
            let day = super::date("2021-03-12T09:20:00Z");
            assert!(day.contains("2021") && !day.contains(':'), "{day}");
        }
        set_lang(before);
    }
}
