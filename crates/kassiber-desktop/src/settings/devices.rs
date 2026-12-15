//! Manual book and signing queue exchanges. Only invite or join opens a session.
use super::{
    controls::{PressIf, copy_row, desc, group, input, srow},
    model::format_bytes,
    *,
};
use crate::reports::diag::activity::transfer::{self, Payload};
use crate::{
    app::Ticket,
    txdetail::graph::sources::offline,
    ui::button::{Size, Variant, button},
};
use rune::{FileDialogOptions, TextEdit};
use std::time::Duration;

pub(super) const TAG: &str = "settings.devices";
const RECEIVE: &str = "ui.onboarding.receive";
const PEER: &str = "ui.wallets.peer";
const KIND: &str = "ui.books.exchange";
#[derive(Default)]
pub(super) struct State {
    data: Value,
    queue_scope: Option<Value>,
    queue_page: usize,
    welcome: bool,
    setup: bool,
    omit: u8,
    customize: bool,
    update: bool,
    resume: Option<String>,
    mode: Option<&'static str>,
    address: TextEdit,
    scan: Option<crate::wallets::DeviceScanner>,
    pending: Option<Ticket>,
    polling: bool,
    next: f64,
    pass: TextEdit,
    repeat: TextEdit,
    invitation: TextEdit,
    alias: TextEdit,
    show_all: bool,
    path: Option<String>,
    error: Option<&'static str>,
}
impl State {
    fn kind(&self) -> &'static str {
        if self.queue_scope.is_some() {
            PEER
        } else if self.welcome {
            RECEIVE
        } else {
            KIND
        }
    }
    fn mode(&self) -> &'static str {
        self.mode.unwrap_or("lan")
    }
    fn phase(&self) -> &str {
        self.data["state"].as_str().unwrap_or("idle")
    }
    fn live(&self) -> bool {
        self.data["session"].is_string() && !matches!(self.phase(), "sent" | "applied")
    }
    fn busy(&self) -> bool {
        self.pending.is_some() && !self.polling
    }
}
fn sharing(a: &App) -> bool {
    a.prefs.experimental_pro && a.prefs.experimental_sharing
}
fn queue_enabled(a: &App) -> bool {
    sharing(a)
        && !a.locked
        && !a.prefs.hide_sensitive()
        && a.shell.book.is_some()
        && !crate::wallets::detail::pro_busy(a)
}
pub(crate) fn open_queue(a: &mut App) {
    if queue_enabled(a) && super::open_index(a, SYNC) {
        leave(a);
        a.settings.devices = State {
            queue_scope: Some(a.expected_scope()),
            data: json!({"state":"queue"}),
            ..Default::default()
        };
    }
}
fn active(a: &App) -> bool {
    !a.locked
        && if welcome_open(a) {
            crate::onboarding::shows(a)
                && !a.onboarding.importing
                && a.onboarding.import_selection.is_none()
        } else if let Some(scope) = &a.settings.devices.queue_scope {
            queue_enabled(a)
                && a.expected_scope() == *scope
                && a.shell.settings_open
                && super::current(a) == SYNC
        } else {
            a.prefs.experimental_sync && a.shell.settings_open && super::current(a) == SYNC
        }
}
fn call(a: &mut App, action: &str, mut args: Value) {
    let s = &a.settings.devices;
    if !active(a)
        || (s.queue_scope.is_none() && !a.prefs.experimental_sync)
        || s.busy()
        || (offline(a) && action != "install")
    {
        return;
    }
    if s.live() {
        args["session"] = s.data["session"].clone()
    }
    if s.queue_scope.is_some() {
        args["purpose"] = json!("queue");
    }
    args["action"] = json!(action);
    let ticket = a.send_ticket(s.kind(), args, TAG);
    let s = &mut a.settings.devices;
    s.pending = Some(ticket);
    s.polling = action == "poll";
    if !s.polling {
        s.error = None
    }
}
pub(super) fn leave(a: &mut App) {
    let s = std::mem::take(&mut a.settings.devices);
    if let Some(session) = s.data["session"]
        .as_str()
        .filter(|_| s.live())
        .or(s.resume.as_deref())
        && !a.locked
        && (if s.queue_scope.is_some() {
            sharing(a)
        } else {
            a.prefs.experimental_sync
        })
    {
        let mut args = json!({"action":"cancel","session":session});
        if s.queue_scope.is_some() {
            args["purpose"] = json!("queue");
        }
        a.send_ticket(s.kind(), args, TAG);
    }
}
pub(super) fn poll(a: &mut App, tx: &mut Tx) -> bool {
    let s = &a.settings.devices;
    if !active(a) || (offline(a) && s.live() && s.phase() != "preview") {
        if s.phase() != "idle" || s.pending.is_some() {
            leave(a);
            return true;
        }
    } else if s.scan.is_some() {
        let s = &mut a.settings.devices;
        let (changed, bytes) = s.scan.as_mut().unwrap().poll(if s.queue_scope.is_some() {
            crate::wallets::ScanPurpose::Queue
        } else {
            crate::wallets::ScanPurpose::Books
        });
        tx.wake_after(Duration::from_millis(100));
        if let Some(value) = bytes.and_then(|v| String::from_utf8(v).ok()) {
            s.invitation = TextEdit::new(value);
            s.scan = None;
        }
        return changed;
    } else if s.live() && !matches!(s.phase(), "preview" | "interrupted") {
        tx.wake_after(Duration::from_millis(450));
        if s.pending.is_none() && a.clock >= s.next {
            call(a, "poll", json!({}));
        }
    }
    false
}
pub(super) fn reply(a: &mut App, r: &Reply) {
    if !active(a)
        || !a
            .settings
            .devices
            .pending
            .as_ref()
            .is_some_and(|t| t.answers(a))
    {
        return;
    }
    let s = &mut a.settings.devices;
    s.pending = None;
    s.polling = false;
    s.next = a.clock + 0.4;
    if r.kind != s.kind()
        || r.error.is_some()
        || (s.live() && s.data["session"] != r.data["session"])
    {
        let key = if s.queue_scope.is_some() {
            match r.error_detail["code"].as_str() {
                Some("queue_too_large") => "queueLarge",
                Some("draft_stale") => "queueChanged",
                _ => "queueFailed",
            }
        } else {
            match r.error_detail["code"].as_str() {
                Some("invalid_backup") => "invalid",
                Some("single_set_required") => "oneSet",
                Some("plaintext_database") => "encrypt",
                Some("exchange_too_large") => "large",
                Some("backup_passphrase_required") => "different",
                Some("invalid_backup_destination") => {
                    s.error = Some(if s.welcome {
                        "installError"
                    } else {
                        "destination"
                    });
                    return;
                }
                _ => "failed",
            }
        };
        let welcome = s.welcome;
        leave(a);
        if welcome {
            begin_welcome(a)
        }
        a.settings.devices.error = Some(key);
        return;
    }
    if s.queue_scope.is_some() {
        if s.phase() != r.data["state"] {
            s.queue_page = 0;
        }
        let event = Payload::Queue.completed(
            s.phase(),
            r.data["state"].as_str().unwrap_or_default(),
            &s.alias.text,
        );
        s.data = r.data.clone();
        if let Some(event) = event {
            transfer::record(a, event);
        }
        if r.data["state"] == "applied" {
            a.wallets.inbox.applied(&r.data["ready"]);
            crate::txdetail::proposal_changed(a);
            a.refresh_reads();
        }
        return;
    }
    s.resume = None;
    if s.welcome {
        s.data = r.data.clone();
        if s.phase() == "installed"
            && let Some(path) = s.data["path"].as_str().map(std::path::PathBuf::from)
        {
            a.settings.devices = State::default();
            crate::onboarding::picked(a, &path);
        }
        return;
    }
    if s.update && r.data["state"] == "update_preview" {
        let mut preview = r.data["preview"].clone();
        preview["device_update"] = json!(true);
        a.settings.devices = State::default();
        super::open_section(a, "data#backup");
        a.settings.backup = data::Backup {
            mode: Some("restore"),
            preview: Some(preview),
            ..Default::default()
        };
        return;
    }
    let event = Payload::Book.completed(
        s.phase(),
        if s.update && s.phase() != "update_received" && r.data["state"] == "update_received" {
            "received"
        } else {
            r.data["state"].as_str().unwrap_or_default()
        },
        &s.alias.text,
    );
    s.data = r.data.clone();
    if let Some(event) = event {
        transfer::record(a, event);
    } else if s.phase() == "saved" {
        let path = s.path.take();
        a.settings.devices = State::default();
        super::open_section(a, "data#backup");
        a.settings.backup = data::Backup {
            mode: Some("restore"),
            received_path: path,
            ..Default::default()
        };
    }
}
fn invite(a: &mut App, local: &str) {
    let s = &mut a.settings.devices;
    if s.queue_scope.is_some() {
        if s.phase() == "networks" {
            let args = json!({"mode":s.mode(),"local":local});
            call(a, "invite", args)
        }
        return;
    }
    if s.busy()
        || s.phase() != "networks"
        || (!s.setup && (s.pass.text.trim().is_empty() || s.pass.text != s.repeat.text))
    {
        return;
    }
    let pass = std::mem::take(&mut s.pass);
    s.repeat = TextEdit::default();
    let mut args = json!({"local":local,"mode":s.mode(),"setup":s.setup});
    if s.setup {
        args["options"] = json!(15 ^ s.omit);
    } else {
        args["backup_passphrase_secret"] = json!(pass.text)
    }
    call(a, "invite", args);
}
fn save(a: &mut App, tx: &mut Tx) {
    let session = a.settings.devices.data["session"].clone();
    let opts = FileDialogOptions {
        title: msg("save"),
        file_name: Some("Kassiber.kassiber".into()),
        ..Default::default()
    }
    .filter("Kassiber", &["kassiber"]);
    tx.save_file(
        opts,
        move |a: &mut App, result: rune::FileDialogResult, _: &mut Tx| {
            let s = &a.settings.devices;
            if s.phase() == "received"
                && s.data["session"] == session
                && !s.busy()
                && let Ok(Some(path)) = result
                && let Some(path) = path.to_str()
            {
                a.settings.devices.path = Some(path.to_owned());
                call(a, "save", json!({"path":path}));
            }
        },
    );
}
fn msg(key: &str) -> String {
    t(&format!("settings:devices.{key}"))
}
pub(crate) fn welcome_open(a: &App) -> bool {
    a.settings.devices.welcome
}
pub(crate) fn begin_welcome(a: &mut App) {
    if crate::onboarding::shows(a) && !a.locked && !a.onboarding.importing {
        a.settings.devices = State {
            welcome: true,
            setup: true,
            data: json!({"state":"join"}),
            ..Default::default()
        };
    }
}
pub(crate) fn welcome(a: &App, tk: &Tk, height: f32, width: f32) -> El {
    let s = &a.settings.devices;
    let (title, subtitle) = match s.phase() {
        "join" => ("connectDevice", "welcomeHelp"),
        "compare" => ("verifyTitle", "verifyHelp"),
        "preview" => ("newCopy", "newCopyHelp"),
        _ => ("waiting", "activeHelp"),
    };
    let mut panel = col()
        .w((width - tk.r(3.)).clamp(tk.r(15.), tk.r(40.)))
        .gap(tk.r(1.1))
        .padding(tk.r(1.6))
        .fill(tk.background.alpha(0.98))
        .border(1., tk.border)
        .border_layout()
        .radius(tk.r(1.));
    panel = panel
        .child(
            row()
                .gap(tk.r(0.65))
                .center_y()
                .child(ic(&I::NETWORK, tk.r(1.15), tk.fg))
                .child(
                    text(t("settings:nav.section.sync.label"))
                        .font(tk.tsm(600.))
                        .color(tk.fg),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(tk.r(0.5))
                .child(
                    text(msg(title))
                        .font(rune::TextStyle::new(tk.r(1.85), 600.).lh(tk.r(2.15)))
                        .color(tk.fg)
                        .wrap()
                        .role("heading")
                        .level(1),
                )
                .child(controls::muted(tk, msg(subtitle))),
        )
        .child(view(a, tk));
    col()
        .w_full()
        .h(height)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(
            col()
                .w_full()
                .min_h(height)
                .items_center()
                .justify_center()
                .py(tk.r(2.5))
                .child(panel),
        )
}

fn install(a: &mut App, tx: &mut Tx) {
    let session = a.settings.devices.data["session"].clone();
    tx.open_folder(
        FileDialogOptions {
            title: msg("folder"),
            ..Default::default()
        },
        move |a: &mut App, r: rune::FileDialogResult, _: &mut Tx| {
            let valid = active(a);
            let s = &mut a.settings.devices;
            if !valid
                || !s.welcome
                || s.phase() != "preview"
                || s.busy()
                || s.data["session"] != session
                || s.pass.text.trim().chars().count() < 12
                || s.pass.text != s.repeat.text
            {
                return;
            }
            if let Ok(Some(path)) = r
                && let Some(path) = path.to_str()
            {
                let pass = std::mem::take(&mut s.pass);
                s.repeat = TextEdit::default();
                let device = s.alias.text.trim().to_owned();
                call(
                    a,
                    "install",
                    json!({"path":path,"database_passphrase_secret":pass.text,"device":device}),
                );
            }
        },
    )
}

fn invite_mode(s: &State) -> Option<&'static str> {
    let raw = s.invitation.text.trim();
    if raw.len() > 512 || !raw.is_ascii() {
        return None;
    }
    let body = raw.strip_prefix(if s.queue_scope.is_some() {
        "kassiber-queue:1:"
    } else if s.welcome || s.update {
        "kassiber-setup:2:"
    } else {
        "kassiber-books:1:"
    })?;
    let (endpoint, id) = body.rsplit_once('/')?;
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match endpoint.strip_prefix("remote:") {
        Some(raw) if raw.starts_with("direct:") => Some("direct"),
        Some(raw) if raw.starts_with("custom:") => Some("custom"),
        Some(raw) if raw.starts_with("auto:") => Some("auto"),
        Some(_) => None,
        None => Some("lan"),
    }
}

fn connect(a: &mut App) {
    let s = &a.settings.devices;
    if !active(a) || s.phase() != "join" || s.busy() || offline(a) || s.scan.is_some() {
        return;
    }
    let Some(mode) = invite_mode(s) else { return };
    let mut args =
        json!({"mode":mode,"invitation":s.invitation.text.trim(),"local":s.address.text.trim()});
    if let Some(id) = &s.resume {
        args["resume"] = json!(id);
    }
    if s.update {
        args["update"] = json!(true);
    }
    if s.welcome && !a.prefs.experimental_sync {
        crate::persist::set_sync(a, true)
    }
    if a.prefs.experimental_sync || a.settings.devices.queue_scope.is_some() {
        call(a, "join", args)
    }
}

fn route_row(tk: &Tk, key: &'static str, selected: Option<bool>, enabled: bool) -> El {
    let icon = match key {
        "lan" => &I::NETWORK,
        "auto" => &I::GLOBE,
        "direct" => &I::ARROW_RIGHT_LEFT,
        _ => &I::SERVER,
    };
    let label = msg(key);
    let help = msg(&format!("{key}Help"));
    let ink = tk.fg;
    let mut line = row()
        .w_full()
        .gap(tk.r(0.85))
        .center_y()
        .px(tk.r(1.))
        .py(tk.r(0.68))
        .child(ic(icon, tk.r(1.12), ink))
        .child(
            col()
                .w(0.)
                .grow(1.)
                .gap(tk.r(0.14))
                .child(text(label.clone()).font(tk.tsm(550.)).color(ink))
                .child(
                    text(help.clone())
                        .font(tk.txs(400.))
                        .color(tk.muted_fg)
                        .wrap(),
                ),
        );
    if let Some(on) = selected {
        line = line
            .key(format!("set-device-mode-{key}"))
            .role("radio")
            .checked(on)
            .label(label)
            .help(help)
            .focusable(enabled)
            .fill(if on { tk.fg.alpha(0.07) } else { tk.background })
            .child(
                row()
                    .size(tk.r(1.), tk.r(1.))
                    .radius(tk.r(0.5))
                    .center()
                    .border(1., if on { ink } else { tk.muted_fg })
                    .children(on.then(|| {
                        el().size(tk.r(0.56), tk.r(0.56))
                            .radius(tk.r(0.28))
                            .fill(ink)
                    })),
            );
        if enabled {
            line = line
                .hover(tk.row_hover)
                .focus_highlight(tk.row_hover)
                .on_press(move |a: &mut App| {
                    let s = &mut a.settings.devices;
                    if !s.busy() && s.phase() == "networks" && s.mode() != key {
                        s.mode = Some(key);
                        s.address = TextEdit::default();
                    }
                });
        }
    }
    line
}

fn relay_privacy(tk: &Tk) -> El {
    col()
        .w_full()
        .px(tk.r(1.))
        .py(tk.r(0.7))
        .gap(tk.r(0.3))
        .child(
            text(msg("relayPrivacy"))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        )
        .child(row().child(controls::link(
            tk,
            "set-device-iroh-privacy",
            msg("relayDocs"),
            "https://docs.iroh.computer/concepts/security-privacy#what-can-a-relay-see",
        )))
}

fn address_field(tk: &Tk, s: &State, mode: &str, ok: bool) -> El {
    let (label, hint) = if mode == "direct" {
        ("public", "IPv4:UDP")
    } else {
        ("relay", "https://relay.example.org")
    };
    col()
        .w_full()
        .px(tk.r(1.))
        .py(tk.r(0.85))
        .child(controls::labelled(
            tk,
            &msg(label),
            input(
                tk,
                &s.address,
                "set-device-address",
                &msg(label),
                hint,
                false,
                ok,
                tk.r(2.25),
                true,
                |a| &mut a.settings.devices.address,
            )
            .w_full(),
        ))
}

fn password_fields(tk: &Tk, s: &State, ok: bool) -> El {
    let mut form = col().w_full().gap(tk.r(0.8)).padding(tk.r(1.));
    for repeat in [false, true] {
        let label = if s.welcome {
            msg(if repeat { "repeat" } else { "pass" })
        } else {
            t(if repeat {
                "settings:backup.confirmPassphrase"
            } else {
                "settings:backup.passphrase"
            })
        };
        form = form.child(controls::labelled(
            tk,
            &label,
            input(
                tk,
                if repeat { &s.repeat } else { &s.pass },
                if repeat {
                    "set-device-repeat"
                } else {
                    "set-device-pass"
                },
                &label,
                "",
                true,
                ok,
                tk.r(2.25),
                false,
                move |a| {
                    if repeat {
                        &mut a.settings.devices.repeat
                    } else {
                        &mut a.settings.devices.pass
                    }
                },
            )
            .w_full(),
        ));
    }
    if s.welcome {
        let label = msg("deviceName");
        form = form
            .child(controls::labelled(
                tk,
                &label,
                input(
                    tk,
                    &s.alias,
                    "setup-device",
                    &label,
                    &t("review:versions.example"),
                    false,
                    ok,
                    tk.r(2.25),
                    false,
                    |a| &mut a.settings.devices.alias,
                )
                .w_full(),
            ))
            .child(
                text(msg(if s.alias.text.trim().chars().count() > 48 {
                    "nameLong"
                } else {
                    "enrollHelp"
                }))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
            );
    }
    if !s.repeat.text.is_empty() && s.repeat.text != s.pass.text {
        form = form.child(
            text(msg("mismatch"))
                .font(tk.txs(500.))
                .color(tk.destructive),
        );
    }
    form
}

fn comparison(tk: &Tk, code: &str) -> El {
    let mut cells = row()
        .w_full()
        .justify_center()
        .center_y()
        .gap(tk.r(0.65))
        .py(tk.r(1.25))
        .label(code.to_string())
        .role("group");
    for part in code.split_whitespace() {
        cells = cells.child(
            row()
                .px(tk.r(0.8))
                .py(tk.r(0.52))
                .radius(tk.r(0.48))
                .fill(tk.muted)
                .child(
                    text(part.to_string())
                        .font(tk.txl(600.).mono().tracking(1.5))
                        .color(tk.fg),
                ),
        )
    }
    cells
}

fn queue_items(a: &App, tk: &Tk, plan: &Value, page: usize, preview: bool) -> El {
    const PAGE: usize = 4;
    let items = plan["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let pages = items.len().div_ceil(PAGE);
    let mut list = col().w_full().gap(tk.r(0.65)).padding(tk.r(1.));
    let mut heading = row().w_full().center_y().gap(tk.r(0.35)).child(
        text(format!(
            "{} · {}",
            msg(if preview {
                "queueIncoming"
            } else {
                "queueOutgoing"
            }),
            items.len()
        ))
        .font(tk.tsm(600.))
        .color(tk.fg)
        .grow(1.),
    );
    if pages > 1 {
        for (next, icon, key) in [
            (false, &I::CHEVRON_LEFT, "common:actions.back"),
            (true, &I::CHEVRON_RIGHT, "common:actions.next"),
        ] {
            if next {
                heading = heading.child(
                    text(format!("{} / {pages}", page + 1))
                        .font(tk.txs(500.))
                        .color(tk.muted_fg),
                )
            }
            let enabled = if next { page + 1 < pages } else { page > 0 };
            heading = heading.child(
                crate::ui::icon_button(tk, &format!("queue-page-{next}"), icon, &t(key))
                    .disabled(!enabled)
                    .press_if(enabled, move |a| {
                        a.settings.devices.queue_page = if next {
                            page + 1
                        } else {
                            page.saturating_sub(1)
                        }
                    }),
            );
        }
    }
    list = list.child(heading);
    for v in items.iter().skip(page * PAGE).take(PAGE) {
        let wallet = v["wallet"]
            .as_str()
            .and_then(|id| crate::wallets::conn::find(a, id))
            .map(|c| c.label)
            .unwrap_or_else(|| v["wallet"].as_str().unwrap_or_default().to_owned());
        let hash = v["txid"].as_str().unwrap_or_default();
        let short = if hash.len() == 64 && hash.is_ascii() {
            format!("{}…{}", &hash[..8], &hash[56..])
        } else {
            String::new()
        };
        if v["state"] == "skip" {
            list = list.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.65))
                    .child(ic(&I::TRIANGLE_ALERT, tk.r(1.05), tk.warn.text))
                    .child(
                        text(msg("queueSkip"))
                            .font(tk.tsm(450.))
                            .color(tk.warn.text)
                            .w(0.)
                            .grow(1.)
                            .wrap(),
                    )
                    .child(
                        text(short)
                            .font(tk.txs(400.).mono())
                            .help(hash.to_owned())
                            .color(tk.muted_fg),
                    ),
            );
            continue;
        }
        let progress = crate::i18n::tr(
            "chrome:signing.progress",
            &[
                ("n", &v["signed"].to_string()),
                ("k", &v["required"].to_string()),
            ],
        );
        let amount = v["amount_sat"]
            .as_u64()
            .map(crate::wallets::detail::sats)
            .unwrap_or_default();
        let state = match v["state"].as_str() {
            Some("new") => msg("queueNew"),
            Some("merge") => msg("queueMerge"),
            Some("complete") => msg("queueComplete"),
            Some("same") => msg("queueSame"),
            _ => String::new(),
        };
        let (icon, ink) = match v["state"].as_str() {
            Some("new") => (&I::PLUS, tk.chart_btc),
            Some("merge") => (&I::ARROW_RIGHT_LEFT, tk.chart_btc),
            Some("complete") => (&I::CIRCLE_CHECK, controls::emerald(tk)),
            Some("same") => (&I::CHECK, tk.muted_fg),
            _ => (&I::FILE_TEXT, tk.muted_fg),
        };
        list = list.child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.75))
                .child(
                    row()
                        .size(tk.r(1.85), tk.r(1.85))
                        .center()
                        .radius(tk.r(0.5))
                        .fill(ink.alpha(0.1))
                        .child(ic(icon, tk.r(1.05), ink).a11y_hidden()),
                )
                .child(
                    col()
                        .w(0.)
                        .grow(1.)
                        .gap(tk.r(0.12))
                        .child(text(wallet).font(tk.tsm(550.)).color(tk.fg).truncate())
                        .child(
                            text(short)
                                .font(tk.txs(400.).mono())
                                .help(hash.to_owned())
                                .color(tk.muted_fg),
                        ),
                )
                .child(
                    col()
                        .items_end()
                        .gap(tk.r(0.12))
                        .child(text(amount).font(tk.tsm(550.)).color(tk.fg))
                        .child(
                            text(if v["state"] == "complete" {
                                state
                            } else if preview {
                                format!("{state} · {progress}")
                            } else {
                                progress
                            })
                            .font(tk.txs(500.))
                            .color(ink),
                        ),
                ),
        );
    }
    if plan["skipped"].as_u64().unwrap_or_default() > 0 {
        list = list.child(
            text(format!("{} · {}", msg("queueSkip"), plan["skipped"]))
                .font(tk.txs(500.))
                .color(tk.warn.text)
                .wrap(),
        );
    }
    list
}

const EXTRAS: [(&str, u8); 4] = [("files", 1), ("rates", 2), ("graph", 4), ("scans", 8)];
fn extras(mask: u8) -> String {
    let labels = EXTRAS
        .iter()
        .filter(|(_, bit)| mask & bit != 0)
        .map(|(key, _)| msg(key))
        .collect::<Vec<_>>();
    if labels.is_empty() {
        msg("essentials")
    } else {
        labels.join(" · ")
    }
}
fn selected(mask: u8) -> String {
    crate::i18n::tr("settings:devices.includes", &[("list", &extras(mask))])
}
pub(super) fn view(a: &App, tk: &Tk) -> El {
    use crate::reports::diag::activity::versions;
    if versions::settings_open(a) {
        return versions::view(a, tk);
    }
    let s = &a.settings.devices;
    let data = &s.data;
    let queue = s.queue_scope.is_some();
    if queue && !active(a) {
        return col();
    }
    let ok = !s.busy() && !offline(a);
    let btn = |key: &str, v: Variant, enabled: bool| {
        button(
            tk,
            format!("set-device-{key}"),
            v,
            Size::Sm,
            None,
            &msg(key),
            enabled,
        )
    };
    let info = |title: &str, detail: &str, buttons: Vec<El>| {
        srow(a, tk, msg(title), desc(tk, msg(detail)), buttons)
    };
    let mut g = group();
    if !s.welcome {
        g = g.title(msg(if queue || !a.prefs.experimental_sync {
            "queueTitle"
        } else if s.phase() == "idle" && sharing(a) {
            "chooseTransfer"
        } else if s.setup {
            "addDevice"
        } else {
            "title"
        }));
    }
    if queue {
        let profiles = crate::reports::books::model::parse(
            a.read("ui.profiles.snapshot").unwrap_or(&Value::Null),
        );
        if let Some(book) = profiles.profile(&profiles.active_workspace, &profiles.active_profile) {
            g = g.action(
                text(book.name.clone())
                    .font(tk.tsm(500.))
                    .color(tk.muted_fg)
                    .truncate()
                    .max_w(tk.r(14.)),
            );
        }
    }
    if !s.welcome || s.phase() == "join" {
        g = g.footer(msg("note"));
    }
    match s.phase() {
        "queue" | "idle" if queue || !a.prefs.experimental_sync => {
            let ready = ok && queue_enabled(a);
            g = g
                .row(info(
                    "queueStart",
                    "queueHelp",
                    vec![
                        btn("prepare", Variant::Default, ready).press_if(ready, |a| {
                            a.settings.devices.queue_scope = Some(a.expected_scope());
                            a.settings.devices.data = json!({"state":"queue"});
                            call(a, "networks", json!({}))
                        }),
                    ],
                ))
                .row(info(
                    "queueJoin",
                    "queueJoinHelp",
                    vec![btn("enter", Variant::Outline, ready).press_if(ready, |a| {
                        a.settings.devices.queue_scope = Some(a.expected_scope());
                        a.settings.devices.data = json!({"state":"join"});
                    })],
                ));
        }
        "idle" => {
            if sharing(a) && a.prefs.experimental_sync {
                let enable = queue_enabled(a);
                g = g.row(info(
                    "queueTitle",
                    "queueHelp",
                    vec![btn("queueOpen", Variant::Outline, enable).press_if(enable, open_queue)],
                ));
            }
            if a.prefs.experimental_sync {
                g = g
                    .action(
                        button(
                            tk,
                            "set-device-versions",
                            Variant::Ghost,
                            Size::Sm,
                            Some(&I::GIT_BRANCH),
                            &t("review:versions.title"),
                            true,
                        )
                        .on_press(|a: &mut App| versions::open(a, true)),
                    )
                    .row(info(
                        "newDevice",
                        "newDeviceHelp",
                        vec![btn("addDevice", Variant::Default, ok).press_if(ok, |a| {
                            a.settings.devices.setup = true;
                            call(a, "networks", json!({}))
                        })],
                    ))
                    .row(info(
                        "update",
                        "updateHelp",
                        vec![btn("getUpdate", Variant::Outline, ok).press_if(ok, |a| {
                            let s = &mut a.settings.devices;
                            s.update = true;
                            s.data = json!({"state":"join"});
                        })],
                    ))
                    .row(info(
                        "send",
                        "sendHelp",
                        vec![btn("prepare", Variant::Outline, ok).press_if(ok, |a| {
                            a.settings.devices.setup = false;
                            call(a, "networks", json!({}))
                        })],
                    ))
                    .row(info(
                        "receive",
                        "receiveHelp",
                        vec![
                            btn("enter", Variant::Outline, ok).press_if(ok, |a| {
                                a.settings.devices.data = json!({"state":"join"})
                            }),
                        ],
                    ));
            }
        }
        "networks" => {
            let name = if a.prefs.hide_sensitive() {
                "••••"
            } else {
                data["label"].as_str().unwrap_or_default()
            };
            let count = data["count"].to_string();
            let ready = ok
                && (queue
                    || s.setup
                    || (!s.pass.text.trim().is_empty() && s.pass.text == s.repeat.text));
            if queue {
                g = g.row(controls::para(tk, msg("queueHelp"), tk.muted_fg));
            } else {
                g = g.row(srow(
                    a,
                    tk,
                    crate::i18n::tr(
                        if count == "1" {
                            "settings:devices.setOne"
                        } else {
                            "settings:devices.set"
                        },
                        &[("name", name), ("count", &count)],
                    ),
                    desc(tk, msg(if s.setup { "setupScope" } else { "scope" })),
                    vec![],
                ));
                if s.setup {
                    let edit = btn(
                        if s.customize { "collapse" } else { "choose" },
                        Variant::Outline,
                        ok,
                    )
                    .press_if(ok, |a| {
                        let s = &mut a.settings.devices;
                        s.customize = !s.customize;
                    });
                    g = g.row(srow(
                        a,
                        tk,
                        msg("optional"),
                        desc(tk, extras(15 ^ s.omit)),
                        vec![edit],
                    ));
                    if s.customize {
                        for (key, bit) in EXTRAS {
                            let label = msg(key);
                            let toggle = controls::switch(
                                tk,
                                format!("set-device-include-{key}"),
                                s.omit & bit == 0,
                                &label,
                                ok,
                                move |a, on| {
                                    let s = &mut a.settings.devices;
                                    if on {
                                        s.omit &= !bit;
                                    } else {
                                        s.omit |= bit;
                                    }
                                },
                            );
                            g = g.row(srow(
                                a,
                                tk,
                                label,
                                desc(tk, msg(&format!("{key}Help"))),
                                vec![toggle],
                            ));
                        }
                    }
                } else {
                    g = g.row(password_fields(tk, s, ok));
                }
            }
            for key in ["lan", "auto", "direct", "custom"] {
                g = g.row(route_row(tk, key, Some(s.mode() == key), ok));
            }
            if matches!(s.mode(), "auto" | "custom") {
                g = g.row(relay_privacy(tk));
            }
            if s.mode() == "lan" {
                if let Some(nets) = data["networks"].as_array().filter(|n| !n.is_empty()) {
                    for ip in nets.iter().filter_map(Value::as_str) {
                        let ip = ip.to_owned();
                        let b = button(
                            tk,
                            format!("set-invite-{ip}"),
                            Variant::Default,
                            Size::Sm,
                            None,
                            &msg("invite"),
                            ready,
                        );
                        g = g.row(srow(
                            a,
                            tk,
                            ip.clone(),
                            desc(tk, msg("interface")),
                            vec![b.press_if(ready, move |a| invite(a, &ip))],
                        ));
                    }
                } else {
                    g = g.row(controls::para(tk, msg("none"), tk.muted_fg))
                }
            } else {
                if s.mode() != "auto" {
                    g = g.row(address_field(tk, s, s.mode(), ok));
                }
                let ready = ready && (s.mode() == "auto" || !s.address.text.trim().is_empty());
                g = g.row(row().w_full().justify_end().padding(tk.r(0.85)).child(
                    btn("invite", Variant::Default, ready).press_if(ready, |a| {
                        let addr = a.settings.devices.address.text.trim().to_owned();
                        invite(a, &addr)
                    }),
                ));
            }
        }
        "join" => {
            let mode = invite_mode(s);
            let mut form = col().w_full().gap(tk.r(0.8)).padding(tk.r(1.));
            if let Some(scan) = &s.scan {
                form = form.child(scan.panel(tk)).child(
                    btn("stop", Variant::Outline, true)
                        .on_press(|a: &mut App| a.settings.devices.scan = None),
                );
            } else {
                let hint = if queue {
                    "kassiber-queue:1:…"
                } else if s.welcome || s.update {
                    "kassiber-setup:2:…"
                } else {
                    "kassiber-books:1:…"
                };
                form = form
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .center_y()
                            .child(text(msg("ticket")).font(tk.tsm(550.)).color(tk.fg))
                            .child(
                                button(
                                    tk,
                                    "set-device-scan",
                                    Variant::Ghost,
                                    Size::Sm,
                                    Some(&I::SCAN_LINE),
                                    &msg("scan"),
                                    ok,
                                )
                                .press_if(ok, |a| {
                                    a.settings.devices.scan =
                                        Some(crate::wallets::DeviceScanner::start())
                                }),
                            ),
                    )
                    .child(
                        input(
                            tk,
                            &s.invitation,
                            "set-device-code",
                            &msg("ticket"),
                            hint,
                            false,
                            ok,
                            tk.r(2.6),
                            true,
                            |a| &mut a.settings.devices.invitation,
                        )
                        .w_full(),
                    );
                if !s.invitation.text.trim().is_empty() && mode.is_none() {
                    form = form.child(
                        text(msg(if queue {
                            "queueWrong"
                        } else if s.welcome || s.update {
                            "wrongSetup"
                        } else {
                            "wrongCopy"
                        }))
                        .font(tk.txs(500.))
                        .color(tk.destructive)
                        .wrap(),
                    );
                }
            }
            g = g.row(form);
            if let Some(mode) = mode {
                g = g.row(route_row(tk, mode, None, false));
                if matches!(mode, "auto" | "custom") {
                    g = g.row(relay_privacy(tk));
                }
                if mode == "custom" {
                    g = g.row(address_field(tk, s, mode, ok))
                }
                if mode == "direct"
                    && let Some(endpoint) = s
                        .invitation
                        .text
                        .trim()
                        .split_once("remote:direct:")
                        .and_then(|v| v.1.split_once('/'))
                        .map(|v| v.0)
                {
                    g = g.row(controls::para(tk, endpoint, tk.fg));
                }
            }
            let ready = ok
                && mode.is_some()
                && (mode != Some("custom") || !s.address.text.trim().is_empty())
                && s.scan.is_none();
            let consent = s.welcome && !a.prefs.experimental_sync;
            g = g.row(srow(
                a,
                tk,
                msg(if consent { "consent" } else { "private" }),
                desc(
                    tk,
                    msg(if consent {
                        "consentHelp"
                    } else if s.update {
                        "updateConsent"
                    } else {
                        "joinHelp"
                    }),
                ),
                vec![btn("join", Variant::Default, ready).press_if(ready, connect)],
            ));
        }
        "preview" if s.welcome => {
            let summary = &data["summary"];
            let name = if a.prefs.hide_sensitive() {
                "••••"
            } else {
                summary["workspaces"][0].as_str().unwrap_or_default()
            };
            let count = summary["book_count"].to_string();
            let label = crate::i18n::tr(
                if count == "1" {
                    "settings:devices.setOne"
                } else {
                    "settings:devices.set"
                },
                &[("name", name), ("count", &count)],
            );
            let ready = !s.busy()
                && s.alias.text.trim().chars().count() <= 48
                && s.pass.text.trim().chars().count() >= 12
                && s.pass.text == s.repeat.text;
            let mut b = btn("folder", Variant::Default, ready);
            if ready {
                b = b.on_press(install)
            }
            g = g
                .row(srow(
                    a,
                    tk,
                    label,
                    desc(
                        tk,
                        format!(
                            "{} {}",
                            msg("checked"),
                            selected(data["options"].as_u64().unwrap_or(15) as u8)
                        ),
                    ),
                    vec![],
                ))
                .row(password_fields(tk, s, !s.busy()))
                .row(srow(
                    a,
                    tk,
                    msg("location"),
                    desc(tk, msg("locationHelp")),
                    vec![b],
                ));
        }
        "inviting" => {
            if !a.prefs.hide_sensitive()
                && let Some(qr) = data["invitation"]
                    .as_str()
                    .and_then(|s| crate::wallets::device_qr(tk, s))
            {
                g = g.row(row().w_full().center().py(tk.r(1.)).child(qr))
            }
            g = g
                .row(copy_row(
                    a,
                    tk,
                    "set-device-copy",
                    &msg("ticket"),
                    data["invitation"]
                        .as_str()
                        .filter(|_| !a.prefs.hide_sensitive())
                        .map(str::to_owned),
                    msg("copy"),
                    "••••",
                    None,
                ))
                .row(info(
                    "waiting",
                    if queue {
                        "queueTicket"
                    } else if s.setup {
                        "setupTicket"
                    } else {
                        "ticketHelp"
                    },
                    vec![],
                ));
        }
        "compare" => {
            let code = data["code"].as_str().unwrap_or_default().to_owned();
            g = g.row(comparison(tk, &code));
            if !a.prefs.hide_sensitive() && !s.welcome {
                let label = t("review:activity.deviceName");
                let field = input(
                    tk,
                    &s.alias,
                    "set-device-alias",
                    &label,
                    "",
                    false,
                    ok,
                    tk.r(2.),
                    false,
                    |a| &mut a.settings.devices.alias,
                )
                .w(tk.r(12.));
                g = g.row(srow(
                    a,
                    tk,
                    label,
                    desc(tk, t("review:activity.nameHint")),
                    vec![field],
                ));
            }
            let matches = btn("matches", Variant::Default, ok).press_if(ok, move |a| {
                if a.settings.devices.data["code"] == code {
                    call(a, "confirm", json!({"code":code}))
                }
            });
            if s.welcome {
                g = g.row(
                    row()
                        .w_full()
                        .justify_between()
                        .center_y()
                        .padding(tk.r(0.8))
                        .child(btn("disconnect", Variant::Ghost, true).on_press(leave))
                        .child(matches),
                );
            } else {
                g = g.row(srow(
                    a,
                    tk,
                    msg("verifyTitle"),
                    desc(tk, msg("compare")),
                    vec![matches],
                ));
            }
        }
        "ready" | "queue_preview" if queue => {
            let preview = s.phase() == "queue_preview";
            let plan = &data[if preview { "preview" } else { "offer" }];
            let has_changes = plan["changes"].as_u64().unwrap_or_default() > 0;
            let allowed = ok && (!preview || has_changes) && plan["token"].is_string();
            let token = plan["token"].clone();
            let session = data["session"].clone();
            let action = btn(
                if preview { "queueApply" } else { "queueShare" },
                Variant::Default,
                allowed,
            )
            .press_if(allowed, move |a| {
                if a.settings.devices.data["session"] == session {
                    call(
                        a,
                        if preview { "apply" } else { "share" },
                        json!({"token":token}),
                    )
                }
            });
            g = g
                .row(queue_items(a, tk, plan, s.queue_page, preview))
                .row(info(
                    if !preview {
                        "queueRelease"
                    } else if has_changes {
                        "queueCheck"
                    } else {
                        "queueUnchanged"
                    },
                    if !preview {
                        "queueReveal"
                    } else if plan["ready"].as_array().is_some_and(|r| !r.is_empty()) {
                        "queueRam"
                    } else {
                        "queueKeep"
                    },
                    if preview && !has_changes {
                        vec![]
                    } else {
                        vec![action]
                    },
                ));
        }
        "applied" if queue => {
            g = g.row(info(
                "queueApplied",
                if data["quorum"].as_array().is_some_and(|r| !r.is_empty()) {
                    "queueRam"
                } else {
                    "queueDone"
                },
                vec![],
            ))
        }
        "sending" if queue => g = g.row(info("waiting", "queueSending", vec![])),
        "ready" | "received" => {
            let size = format_bytes(data["bytes"].as_f64().unwrap_or_default());
            let (label, help, b) = if s.phase() == "ready" {
                (
                    format!(
                        "{} · {size}",
                        if a.prefs.hide_sensitive() {
                            "••••"
                        } else {
                            data["label"].as_str().unwrap_or_default()
                        }
                    ),
                    if s.setup { "releaseSetup" } else { "release" },
                    btn(
                        if s.setup { "sendCopy" } else { "send" },
                        Variant::Default,
                        ok,
                    )
                    .press_if(ok, |a| call(a, "share", json!({}))),
                )
            } else {
                (
                    format!("{} · {size}", msg("received")),
                    "preview",
                    btn("save", Variant::Default, ok).on_press(save),
                )
            };
            let mut body = msg(help);
            if s.setup {
                body.push(' ');
                body.push_str(&selected(15 ^ s.omit));
            }
            g = g.row(srow(a, tk, label, desc(tk, body), vec![b]));
        }
        "sending" if data["completed"].is_number() => {
            let bytes = |key: &str| format_bytes(data[key].as_f64().unwrap_or_default());
            g = g.row(srow(
                a,
                tk,
                msg("sending"),
                desc(tk, format!("{} / {}", bytes("completed"), bytes("bytes"))),
                vec![],
            ));
        }
        "interrupted" => {
            g = g.row(info(
                "paused",
                "resumeHelp",
                vec![btn("resume", Variant::Outline, ok).press_if(ok, |a| {
                    let s = &mut a.settings.devices;
                    s.resume = s.data["session"].as_str().map(str::to_owned);
                    s.data = json!({"state":"join"});
                    s.invitation = TextEdit::default();
                    s.address = TextEdit::default();
                })],
            ));
        }
        "update_received" => {
            let total = data["bytes"].as_f64().unwrap_or_default();
            let reused = data["reused"].as_f64().unwrap_or_default();
            let amounts = crate::i18n::tr(
                "settings:devices.delta",
                &[
                    ("reused", &format_bytes(reused)),
                    ("sent", &format_bytes(total - reused)),
                ],
            );
            g = g
                .row(srow(
                    a,
                    tk,
                    amounts,
                    desc(tk, selected(data["options"].as_u64().unwrap_or(15) as u8)),
                    vec![],
                ))
                .row(info(
                    "review",
                    "updateWarning",
                    vec![
                        btn("reviewBtn", Variant::Default, ok)
                            .press_if(ok, |a| call(a, "preview_update", json!({}))),
                    ],
                ));
        }
        "sent" => g = g.row(info("sent", "done", vec![])),
        "waiting" => g = g.row(info("waiting", "other", vec![])),
        _ => g = g.row(info("waiting", s.phase(), vec![])),
    }
    if offline(a) && s.phase() != "preview" {
        g = g.row(info("offline", "offlineHelp", vec![]).key("device-offline"))
    } else if let Some(key) = s.error {
        g = g.row(srow(a, tk, msg("error"), desc(tk, msg(key)), vec![]).key("device-error"))
    }
    if (s.phase() != "idle" || s.busy()) && !(s.welcome && s.phase() == "compare") {
        let label = if matches!(s.phase(), "sent" | "applied")
            || (s.phase() == "queue_preview" && s.data["preview"]["changes"] == 0)
        {
            "finish"
        } else if s.live() && s.phase() != "preview" {
            "disconnect"
        } else {
            "cancel"
        };
        let status = if s.busy() {
            t("settings:backup.working")
        } else if s.live() && !matches!(s.phase(), "preview" | "interrupted") {
            format!("{} s", data["seconds"])
        } else {
            String::new()
        };
        if s.welcome && s.phase() == "preview" && s.busy() {
            g = g.row(controls::para(tk, status, tk.muted_fg));
        } else {
            g = g.row(
                srow(
                    a,
                    tk,
                    status,
                    None,
                    vec![btn(label, Variant::Ghost, true).on_press(leave)],
                )
                .key("device-actions"),
            );
        }
    }
    let main = g.build(a, tk).key(format!("device-phase-{}", s.phase()));
    if s.phase() != "idle" || s.busy() {
        return main;
    }
    let entries = transfer::recent(a).collect::<Vec<_>>();
    if entries.is_empty() {
        return main;
    }
    let mut history = group()
        .title(t("review:activity.recent"))
        .footer(t("review:activity.localOnly"));
    if crate::shell::route_guard(a, "/activity").is_none() {
        history = history.action(
            button(
                tk,
                "set-device-activity",
                Variant::Ghost,
                Size::Sm,
                Some(&I::ARROW_UP_RIGHT),
                &t("review:activity.open"),
                true,
            )
            .on_press(|a: &mut App| {
                super::close(a);
                a.navigate("/activity");
            }),
        );
    }
    let count = if s.show_all { entries.len() } else { 3 };
    for e in entries.iter().take(count) {
        history = history.row(e.row(a, tk, true, true));
    }
    if entries.len() > 3 {
        history = history.row(
            button(
                tk,
                "set-device-all",
                Variant::Ghost,
                Size::Sm,
                None,
                &t(if s.show_all {
                    "review:activity.less"
                } else {
                    "review:activity.more"
                }),
                true,
            )
            .on_press(|a: &mut App| a.settings.devices.show_all = !a.settings.devices.show_all),
        );
    }
    col()
        .w_full()
        .gap(tk.r(1.5))
        .child(main)
        .child(history.build(a, tk))
}

#[cfg(feature = "tooling")]
pub(crate) fn sample(a: &mut App, phase: &str) {
    if phase == "queue_preview" {
        open_queue(a);
        let rows=["new","merge","complete","same","skip"].iter().enumerate().map(|(i,state)|json!({
            "wallet":(["Treasury","Reserve","Shop","Savings",""][i]),"state":state,"txid":format!("{i:08x}{}{:08x}","b".repeat(48),i+901),
            "amount_sat":([1250000,92400,135000,1200000,0][i]),"signed":([0,1,2,1,0][i]),"required":2
        })).collect::<Vec<_>>();
        a.settings.devices.data =
            json!({"state":phase,"preview":{"items":rows,"changes":3,"ready":["example"]}});
        return;
    }
    let s = &mut a.settings.devices;
    let phase = if phase == "options" {
        s.customize = true;
        s.omit = 12;
        "networks"
    } else {
        phase
    };
    s.welcome = !matches!(phase, "networks" | "inviting");
    s.setup = true;
    s.mode = Some("auto");
    s.data = json!({"state":phase,"code":"AB43 9D0C 71FE","label":"Bitcoin Austria","count":3,"summary":{"workspaces":["Bitcoin Austria"],"book_count":3},"networks":["192.168.1.3"]});
    let ticket = format!(
        "kassiber-setup:2:remote:auto:https://relay.example.org//{}",
        "a".repeat(64)
    );
    if phase == "join" {
        s.invitation = TextEdit::new(ticket.clone())
    }
    if phase == "inviting" {
        s.data["invitation"] = json!(ticket)
    }
    if phase == "preview" {
        s.alias = TextEdit::new("Bob ThinkPad")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_exchange_has_separate_consent_and_no_background_connect_or_late_replies() {
        use crate::app::tests::{inject_ticket, quiet_app};
        let mut a = quiet_app();
        a.locked = false;
        a.shell.book = Some("test".into());
        a.prefs.privacy = crate::app::Privacy::Normal;
        a.prefs.experimental_pro = true;
        open_queue(&mut a);
        assert!(!a.shell.settings_open);
        a.prefs.experimental_sharing = true;
        open_queue(&mut a);
        assert!(active(&a) && !a.prefs.experimental_sync);
        a.settings.devices.data = json!({"state":"join"});
        for (prefix, expected) in [
            ("kassiber-books:1:", None),
            ("kassiber-setup:2:", None),
            ("kassiber-psbt:1:", None),
            ("kassiber-queue:1:", Some("lan")),
            ("kassiber-queue:1:remote:direct:", Some("direct")),
        ] {
            a.settings.devices.invitation =
                TextEdit::new(format!("{prefix}10.0.0.1:2345/{}", "a".repeat(64)));
            assert_eq!(invite_mode(&a.settings.devices), expected);
            let _ = view(&a, &a.tk());
            assert!(a.pending.is_empty());
        }
        let (id, ticket) = inject_ticket(&mut a, PEER, TAG);
        a.settings.devices.pending = Some(ticket);
        let response = |phase: &str| Reply {
            kind: PEER.into(),
            data: json!({"state":phase,"session":"queue-a","ready":["rev"]}),
            error: None,
            error_detail: Value::Null,
            elapsed: Duration::ZERO,
        };
        a.deliver_as(TAG, &id, response("queue_preview"));
        assert_eq!(transfer::recent(&a).count(), 1);
        assert!(a.read(PEER).is_none() && !a.wallets.inbox.complete(&json!("rev")));
        let (id, ticket) = inject_ticket(&mut a, PEER, TAG);
        a.settings.devices.pending = Some(ticket);
        leave(&mut a);
        a.deliver_as(TAG, &id, response("applied"));
        assert!(!a.wallets.inbox.complete(&json!("rev")));
        open_queue(&mut a);
        a.prefs.privacy = crate::app::Privacy::HideAll;
        assert!(!active(&a));
        a.prefs.privacy = crate::app::Privacy::Normal;
        a.prefs.experimental_sharing = false;
        assert!(!active(&a));
    }

    #[test]
    fn only_a_current_save_can_handoff_to_restore_and_session_details_are_not_cached() {
        use crate::app::tests::{inject_ticket, quiet_app};
        let mut a = quiet_app();
        a.locked = false;
        a.prefs.experimental_sync = true;
        super::super::open_index(&mut a, SYNC);
        let response = |state: &str| Reply {
            kind: KIND.into(),
            data: json!({"state":state,"session":"one"}),
            error: None,
            error_detail: Value::Null,
            elapsed: Duration::ZERO,
        };
        let (id, t) = inject_ticket(&mut a, KIND, TAG);
        a.settings.devices.pending = Some(t);
        a.deliver_as(TAG, &id, response("received"));
        assert!(a.read(KIND).is_none());
        assert_eq!(a.settings.devices.phase(), "received");
        assert_eq!(transfer::recent(&a).count(), 1);
        let (id, t) = inject_ticket(&mut a, KIND, TAG);
        a.settings.devices.pending = Some(t);
        a.deliver_as(TAG, &id, response("received"));
        assert_eq!(transfer::recent(&a).count(), 1);
        let (old, t) = inject_ticket(&mut a, KIND, TAG);
        a.settings.devices.pending = Some(t);
        leave(&mut a);
        a.deliver_as(TAG, &old, response("saved"));
        assert_eq!(a.settings.backup.mode, None);
        let (id, t) = inject_ticket(&mut a, KIND, TAG);
        a.settings.devices.pending = Some(t);
        a.settings.devices.data = response("received").data;
        a.settings.devices.path = Some("test.kassiber".into());
        a.deliver_as(TAG, &id, response("saved"));
        assert_eq!(super::super::current(&a), DATA);
        assert_eq!(a.settings.backup.mode, Some("restore"));
        assert_eq!(transfer::recent(&a).count(), 1);
        assert_eq!(
            a.settings.backup.received_path.as_deref(),
            Some("test.kassiber")
        );
        assert!(a.settings.backup.preview.is_none() && a.settings.backup.confirm.text.is_empty());
    }
    #[test]
    fn navigation_does_not_start_a_session_and_hidden_routes_are_blocked() {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        assert!(super::super::open_index(&mut a, EXPERIMENTAL));
        assert!(!super::super::open_index(&mut a, SYNC));
        assert!(
            !super::super::search::results(&a)
                .iter()
                .any(|r| r.href == "/settings/sync")
        );
        a.prefs.experimental_sync = true;
        assert!(super::super::open_index(&mut a, SYNC));
        assert!(
            super::super::search::results(&a)
                .iter()
                .any(|r| r.href == "/settings/sync")
        );
        super::super::step(&mut a);
        assert_eq!(a.settings.devices.phase(), "idle");
        assert!(a.settings.devices.pending.is_none());
        assert!(!a.prefs.experimental_pro && !a.prefs.experimental_sharing);
        a.settings.devices.pass = TextEdit::new("temporary");
        a.prefs.experimental_sync = false;
        super::super::step(&mut a);
        assert!(a.settings.devices.pass.text.is_empty());
        assert_eq!(super::super::current(&a), APPEARANCE);
    }
}

#[cfg(test)]
mod setup_tests {
    use super::*;
    #[test]
    fn welcome_is_local_and_never_promotes_a_backup_or_psbt_to_onboarding() {
        let mut a = crate::app::tests::quiet_app();
        crate::onboarding::enter_welcome_with(&mut a, false);
        begin_welcome(&mut a);
        assert!(active(&a));
        let _ = welcome(&a, &a.tk(), 740., 920.);
        assert!(!a.prefs.experimental_sync && a.settings.devices.pending.is_none());
        for (prefix, mode) in [
            ("kassiber-psbt:1:", None),
            ("kassiber-books:1:", None),
            ("kassiber-setup:2:", Some("lan")),
            ("kassiber-setup:2:remote:auto:", Some("auto")),
            ("kassiber-setup:2:remote:custom:", Some("custom")),
            ("kassiber-setup:2:remote:direct:", Some("direct")),
        ] {
            a.settings.devices.invitation =
                TextEdit::new(format!("{prefix}10.0.0.1:2345/{}", "a".repeat(64)));
            assert_eq!(invite_mode(&a.settings.devices), mode);
            let _ = view(&a, &a.tk());
            assert!(a.settings.devices.pending.is_none());
        }
        assert!(!a.prefs.experimental_sync && !a.prefs.experimental_pro);
        assert!(!crate::kinds::is_book_mutation(RECEIVE));
        assert!(crate::kinds::check_request(RECEIVE, false, true, false, true).is_err());
        let (id, t) = crate::app::tests::inject_ticket(&mut a, RECEIVE, TAG);
        a.settings.devices.pending = Some(t);
        leave(&mut a);
        crate::app::tests::answer(
            &mut a,
            &id,
            RECEIVE,
            json!({"state":"preview","session":"stale"}),
        );
        assert!(!welcome_open(&a) && a.read(RECEIVE).is_none());
    }
}
