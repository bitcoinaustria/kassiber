//! Only explicit user actions can request a device. Each response belongs
//! to this form and book. The daemon owns the sequence and the commit.
use super::controls::{desc, group, input, labelled, muted, srow};
use super::subpage::{self, Kind, Parts, cancel_button};
use crate::app::{App, Reply, Ticket};
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{
    button::{Size, Variant, button, button_busy, icon_button},
    error_line,
};
use rune::{El, TextEdit, col, row, text};
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

const KIND: &str = "ui.secrets.security_key";
#[derive(Default)]
pub(super) enum Stage {
    #[default]
    Loading,
    List,
    Auth,
    Rename,
    Retain(usize),
    Enroll,
    Test,
    Save(Zeroizing<String>),
    Confirm(usize),
    Review,
}

#[derive(Default)]
pub(super) struct Form {
    pub open: bool,
    pub ticket: Option<Ticket>,
    pub pass: TextEdit,
    pub factor: TextEdit,
    pub new: TextEdit,
    pub confirm: TextEdit,
    pub name: TextEdit,
    pub stage: Stage,
    pub(super) preview_windows: bool,
    scope: Value,
    revision: String,
    plan: Zeroizing<String>,
    entries: Vec<(String, String)>,
    change: &'static str,
    slot: usize,
    recovery: bool,
    error: Option<String>,
    notice: Option<String>,
}

fn clear(edit: &mut TextEdit) {
    edit.text.zeroize();
    *edit = TextEdit::new("");
}
impl Drop for Form {
    fn drop(&mut self) {
        for edit in [
            &mut self.pass,
            &mut self.factor,
            &mut self.new,
            &mut self.confirm,
            &mut self.name,
        ] {
            edit.text.zeroize();
        }
    }
}

impl Form {
    fn label(&self, i: usize) -> String {
        self.entries
            .get(i)
            .map(|(n, _)| n.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| tr("settings:fido.unnamed", &[("number", &(i + 1).to_string())]))
    }
    fn progress(&self, tk: &Tk) -> Option<El> {
        let keep = match self.change {
            "rotate" => self.entries.len(),
            "remove" => 1,
            "replace" => self.entries.len().saturating_sub(1),
            _ => 0,
        };
        let enroll = matches!(self.change, "enable" | "replace" | "recover" | "add");
        let save = !matches!(self.change, "disable" | "add");
        let total = 2 + keep + 2 * usize::from(enroll) + 2 * usize::from(save);
        let current = match self.stage {
            Stage::List | Stage::Loading | Stage::Rename => return None,
            Stage::Auth if matches!(self.change, "test" | "identify") => return None,
            Stage::Auth => 1,
            Stage::Retain(i) => 2 + if self.change == "rotate" { i } else { 0 },
            Stage::Enroll => 2 + keep,
            Stage::Test => 3 + keep,
            Stage::Save(_) => total - 2,
            Stage::Confirm(_) => total - 1,
            Stage::Review => total,
        };
        Some(
            muted(
                tk,
                tr(
                    "onboarding:stepper.position",
                    &[
                        ("current", &current.to_string()),
                        ("total", &total.to_string()),
                    ],
                ),
            )
            .role("status"),
        )
    }
    fn needed(&self) -> usize {
        if self.entries.len() == 2 && matches!(self.change, "replace" | "remove") {
            1 - self.slot
        } else {
            self.slot
        }
    }
    fn can_recover(&self) -> bool {
        !self.entries.is_empty()
            && (matches!(self.change, "add" | "disable")
                || self.change == "replace" && self.entries.len() == 1)
    }
    pub(super) fn focus(&self) -> &'static str {
        match self.stage {
            Stage::Auth => "set-key-password",
            Stage::Enroll | Stage::Rename => "set-key-name",
            Stage::Test | Stage::Retain(_) if !cfg!(windows) => "set-key-factor",
            Stage::Confirm(_) => "set-key-code",
            Stage::Loading | Stage::List => "set-page-back",
            _ => "set-key-submit",
        }
    }
}

pub(crate) fn committing_change(app: &App) -> Option<&'static str> {
    let f = &app.settings.dialog.fido;
    (matches!(f.stage, Stage::Review) && f.ticket.is_some()).then_some(f.change)
}

fn send(app: &mut App, mut args: Value) {
    args["expected_scope"] = app.settings.dialog.fido.scope.clone();
    let ticket = app.send_ticket(KIND, args, "settings.fido");
    app.settings.dialog.fido.ticket = Some(ticket);
}
pub(super) fn cancel(app: &mut App) {
    let f = &mut app.settings.dialog.fido;
    if !f.plan.is_empty() {
        let args =
            json!({"action":"cancel","plan_secret":f.plan.as_str(),"expected_scope":f.scope});
        f.plan.zeroize();
        app.send(KIND, args, "settings.fido.cancel");
    }
}
fn init(app: &mut App) {
    let mut f = Form::default();
    f.scope = app.expected_scope();
    f.open = true;
    app.settings.fx.secrets_concealed = app.settings.fx.window_focused == Some(false);
    app.settings.dialog.fido = f;
    subpage::opened(app, Kind::SecurityKey, Some("set-security-key".into()));
}
pub(super) fn open(app: &mut App) {
    init(app);
    send(app, json!({"action":"list"}));
}

fn start(app: &mut App, change: &'static str, i: usize) {
    let f = &mut app.settings.dialog.fido;
    f.change = change;
    f.slot = i;
    app.settings.select = None;
    f.error = None;
    f.notice = None;
    f.recovery = change == "recover" || change == "disable" && f.entries.is_empty();
    f.stage = if change == "rename" {
        f.name = TextEdit::new(f.label(i));
        Stage::Rename
    } else {
        Stage::Auth
    };
    subpage::rebase(app);
    if let Some(sub) = app.settings.sub.as_mut() {
        sub.focus_pending = true;
    }
}

fn submit(app: &mut App) {
    let f = &mut app.settings.dialog.fido;
    if f.ticket.is_some() {
        return;
    }
    let mut auth = json!({});
    let mut args = json!({"revision":f.revision,"slot":f.slot.to_string(),"change":f.change});
    if !f.plan.is_empty() {
        args["plan_secret"] = json!(f.plan.as_str());
    }
    let action = match &f.stage {
        Stage::List | Stage::Loading => return,
        Stage::Auth => {
            auth["passphrase_secret"] = json!(f.pass.text);
            if f.change != "enable" {
                crate::app::add_key_factor(&mut auth, f.recovery, &f.factor.text);
            }
            match f.change {
                "test" | "identify" => f.change,
                _ => "begin",
            }
        }
        Stage::Rename => {
            auth["name_secret"] = json!(f.name.text);
            "rename"
        }
        Stage::Enroll | Stage::Test | Stage::Retain(_) => {
            crate::app::add_key_factor(&mut auth, false, &f.factor.text);
            match f.stage {
                Stage::Enroll => {
                    auth["name_secret"] = json!(f.name.text);
                    "enroll"
                }
                Stage::Retain(0) => "retain_first",
                Stage::Retain(_) => "retain_second",
                _ => "test_new",
            }
        }
        Stage::Save(code) => {
            if !app.settings.fx.secrets_concealed {
                f.stage = Stage::Confirm(code.len());
                if let Some(sub) = app.settings.sub.as_mut() {
                    sub.focus_pending = true;
                }
            }
            return;
        }
        Stage::Confirm(len) => {
            if f.confirm.text.chars().count() != *len {
                return;
            }
            auth["recovery_secret"] = json!(f.confirm.text);
            "confirm_code"
        }
        Stage::Review => {
            if f.change == "disable" {
                if super::model::passphrase_issue(&f.new.text, &f.confirm.text).is_some() {
                    f.error = Some(t("settings:fido.newMismatch"));
                    return;
                }
                args["new_passphrase_secret"] = json!(f.new.text);
                clear(&mut f.new);
            }
            args["confirm"] = json!(true);
            "commit"
        }
    };
    args["action"] = json!(action);
    args["auth_response"] = auth;
    f.error = None;
    clear(&mut f.factor);
    clear(&mut f.pass);
    clear(&mut f.confirm);
    send(app, args);
}

pub(super) fn on_reply(app: &mut App, r: &Reply) {
    if !app
        .settings
        .dialog
        .fido
        .ticket
        .as_ref()
        .is_some_and(|t| t.answers(app))
    {
        return;
    }
    let protected = super::security::protected(app);
    let f = &mut app.settings.dialog.fido;
    f.ticket = None;
    if r.error.is_some() {
        let error = r.error_detail["code"].as_str();
        if matches!(f.stage, Stage::Review)
            && !matches!(
                error,
                Some("security_key_expired" | "security_key_changed" | "stale_context")
            )
        {
            // A post-rekey I/O error can mean either generation is live.
            // Never leave an unlocked-looking UI over a closed daemon.
            let change = f.change;
            app.lock_session(true);
            app.lock.interrupted_change(change);
            app.lock.rotating = r.error_detail["details"]["security_key_rotating"] == true;
            return;
        }
        f.error = Some(t(match error {
            Some("security_key_name") => "settings:fido.badName",
            Some("security_key_changed" | "stale_context") => "settings:fido.changed",
            Some("local_auth_denied") if !f.recovery => "chrome:lock.passphraseFailed",
            Some("local_auth_denied") => "settings:fido.denied",
            Some("security_key_invalid") if matches!(f.stage, Stage::Confirm(_)) => {
                "settings:fido.codeMismatch"
            }
            Some("secret_store_unavailable") => crate::app::key_unavailable(),
            Some("interaction_required") if matches!(f.stage, Stage::Enroll) => {
                "settings:fido.otherDevice"
            }
            Some("interaction_required") => "settings:fido.connect",
            Some("security_key_expired") => "settings:fido.expired",
            Some("local_auth_rate_limited") => "chrome:lock.retryLater",
            Some("project_in_use" | "database_busy") => "chrome:lock.setBusy",
            Some("unlock_failed") if cfg!(windows) => "settings:fido.windowsFailed",
            Some("unlock_failed" | "validation") if !f.recovery => "settings:fido.pinFailed",
            _ => "settings:fido.failed",
        }));
        return;
    }
    if let Some(enabled) = r.data["security_key"].as_bool() {
        f.plan.zeroize();
        subpage::close_page(app);
        super::close(app);
        app.lock_session(true);
        app.lock.set_protection(&json!({"security_key":enabled}));
        app.lock.sets = Default::default();
        return;
    }
    if let Some(entries) = r.data["keys_secret"].as_array() {
        f.revision = r.data["revision"].as_str().unwrap_or_default().into();
        f.entries = entries
            .iter()
            .map(|k| {
                (
                    k["name_secret"].as_str().unwrap_or_default().to_owned(),
                    k["date"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        if !protected {
            start(app, "enable", 0);
            return;
        }
        f.stage = Stage::List;
    } else if r.data["renamed"] == true {
        clear(&mut f.name);
        f.stage = Stage::Loading;
        send(app, json!({"action":"list"}));
        return;
    } else if let Some(slot) = r.data["verified"].as_str() {
        let name = f.label(usize::from(slot == "1"));
        f.notice = Some(tr("settings:fido.verified", &[("name", &name)]));
        f.stage = Stage::List;
    } else if let Some(token) = r.data["plan_secret"].as_str() {
        f.plan = Zeroizing::new(token.to_owned());
        f.recovery = false;
        f.stage = match r.data["step"].as_str() {
            Some("retain_first") => Stage::Retain(0),
            Some("retain_second") => Stage::Retain(1),
            Some("enroll") => Stage::Enroll,
            Some("test_new") => Stage::Test,
            Some("confirm_code") => {
                let Some(code) = r.data["recovery_secret"].as_str() else {
                    return;
                };
                app.settings.fx.secrets_concealed |= app.settings.fx.window_focused == Some(false);
                Stage::Save(Zeroizing::new(code.to_owned()))
            }
            Some("commit") => Stage::Review,
            _ => return,
        }
    }
    subpage::rebase(app);
    if let Some(sub) = app.settings.sub.as_mut() {
        sub.focus_pending = true;
    }
}
/// Group the hexadecimal digits visually. No separators are added to the code.
fn code_panel(tk: &Tk, code: &str) -> El {
    let mut panel = crate::ui::surface(tk)
        .key("set-key-recovery-code")
        .transition(rune::Transition::none())
        .mount_whole()
        .w_full()
        .padding(tk.card_pad())
        .gap(tk.r(0.5));
    let digits = |s: &str| text(s.to_owned()).font(tk.tbase(500.).mono()).color(tk.fg);
    let Some(hex) = code.strip_prefix("KSK1-").filter(|s| s.is_ascii()) else {
        return panel.child(digits(code).wrap_anywhere());
    };
    for (index, line) in hex.as_bytes().chunks(32).enumerate() {
        let mut groups = row().gap(tk.r(0.75)).flex_wrap().min_w(0.);
        for group in line.chunks(8) {
            groups = groups.child(digits(std::str::from_utf8(group).expect("ASCII")));
        }
        panel = panel.child(
            row()
                .w_full()
                .items_start()
                .child(digits(if index == 0 { "KSK1-" } else { "     " }))
                .child(groups),
        );
    }
    panel
}

fn listing(app: &App, tk: &Tk, f: &Form, layer: &mut Vec<El>) -> El {
    use crate::ui::{
        kit_menu::{self, Entry, Item},
        popup,
    };
    let pair = f.entries.len() == 2;
    let mut menu = |anchor: String, trigger: El, slot: Option<usize>| {
        let open = app.settings.select.as_deref() == Some(&anchor);
        if open {
            let action = move |change: &'static str, label: &str| {
                Entry::Item(
                    Item::new(t(label)).on_select(move |a| start(a, change, slot.unwrap_or(0))),
                )
            };
            let mut items = Vec::new();
            if slot.is_some() {
                items.push(action("test", "settings:fido.test"));
                items.push(action("rename", "settings:fido.rename"));
                items.push(action("replace", "settings:fido.replace"));
                if pair {
                    items.push(Entry::Sep);
                    items.push(action("remove", "settings:fido.removeOne"));
                }
            } else {
                if pair {
                    items.push(action("identify", "settings:fido.identify"));
                }
                if !f.entries.is_empty() {
                    items.push(action("rotate", "settings:fido.changeCode"));
                    items.push(Entry::Sep);
                }
                items.push(action("disable", "settings:fido.disable"));
            }
            kit_menu::mount(
                tk,
                layer,
                &anchor,
                &anchor,
                rune_kit::Placement::BottomEnd,
                tk.r(0.25),
                tk.r(10.),
                items,
                std::rc::Rc::new(|a| a.settings.select = None),
            );
        }
        popup::trigger(trigger, popup::Kind::Menu, open, move |a| {
            a.settings.select = (!open).then(|| anchor.clone());
        })
    };
    let mut body = col().w_full().gap(tk.r(1.));
    if let Some(msg) = &f.notice {
        body = body.child(muted(tk, msg.clone()).role("status"))
    }
    if f.entries.is_empty() {
        body = body.child(muted(tk, t("settings:fido.missingKeys")));
    } else {
        let mut keys = group().title(t("settings:fido.registered"));
        if !pair {
            keys = keys
                .action(
                    button(
                        tk,
                        "set-key-add-0",
                        Variant::Default,
                        Size::Sm,
                        None,
                        &t("settings:fido.addBackup"),
                        true,
                    )
                    .on_press(|a: &mut App| start(a, "add", 0)),
                )
                .footer(t("settings:fido.spareTip"));
        }
        for (i, (_, date)) in f.entries.iter().enumerate() {
            let name = f.label(i);
            let anchor = format!("set-key-more-{i}");
            let more = icon_button(
                tk,
                anchor.clone(),
                Variant::Ghost,
                tk.r(2.),
                &I::ELLIPSIS,
                tk.r(1.),
                tr("settings:fido.more", &[("name", &name)]),
            );
            let mut info = col()
                .grow(1.)
                .min_w(0.)
                .gap(tk.r(0.125))
                .child(text(name).font(tk.tsm(500.)).color(tk.fg).wrap());
            if !date.is_empty() {
                let formatted = crate::format::Day::parse(date).map(|d| d.numeric_ui());
                let date = formatted.as_deref().unwrap_or(date);
                info = info.child(
                    muted(tk, tr("settings:fido.added", &[("date", date)]))
                        .font(tk.txs(400.).lh(tk.r(1.125))),
                );
            }
            keys = keys.row(
                row()
                    .w_full()
                    .center_y()
                    .py(tk.r(0.875))
                    .gap(tk.r(0.75))
                    .child(info)
                    .child(menu(anchor, more, Some(i))),
            );
        }
        body = body.child(keys.build(app, tk));
    }
    let lost = if pair {
        "settings:fido.lostBoth"
    } else {
        "settings:fido.lost"
    };
    let options = button(
        tk,
        "set-key-options",
        Variant::Ghost,
        Size::Sm,
        Some(&I::CHEVRON_DOWN),
        &t("settings:fido.options"),
        true,
    );
    body.child(
        row()
            .w_full()
            .flex_wrap()
            .center_y()
            .justify_between()
            .gap(tk.r(0.75))
            .child(
                button(
                    tk,
                    "set-key-recover-0",
                    Variant::Link,
                    Size::Sm,
                    None,
                    &t(lost),
                    true,
                )
                .on_press(|a: &mut App| start(a, "recover", 0)),
            )
            .child(menu("set-key-options".into(), options, None)),
    )
}

fn review(app: &App, tk: &Tk, f: &Form) -> El {
    let mut summary = group();
    for i in 0..f.entries.len() {
        let retired = matches!(f.change, "disable" | "recover")
            || matches!(f.change, "replace" | "remove") && i == f.slot;
        summary = summary.row(srow(
            app,
            tk,
            f.label(i),
            desc(
                tk,
                t(if retired {
                    "settings:fido.retire"
                } else {
                    "settings:fido.keep"
                }),
            ),
            vec![],
        ));
    }
    if matches!(f.change, "enable" | "replace" | "recover" | "add") {
        summary = summary.row(srow(
            app,
            tk,
            f.name.text.trim(),
            desc(tk, t("settings:fido.newVerified")),
            vec![],
        ));
    }
    summary.build(app, tk)
}

fn auth_text(f: &Form) -> (String, String) {
    let named = |key: &str, i| tr(key, &[("name", &f.label(i))]);
    match f.change {
        "add" => (
            t("settings:fido.addBackup"),
            if f.recovery {
                t("settings:fido.addRecovery")
            } else {
                named("settings:fido.useFirst", 0)
            },
        ),
        "test" => (
            named("settings:fido.testTitle", f.slot),
            t("settings:fido.testHelp"),
        ),
        "identify" => (t("settings:fido.identify"), t("settings:fido.identifyHelp")),
        "rotate" => (
            t("settings:fido.changeCode"),
            named(
                if f.entries.len() == 2 {
                    "settings:fido.rotateBoth"
                } else {
                    "settings:fido.rotateOne"
                },
                0,
            ),
        ),
        "remove" => (
            named("settings:fido.removeTitle", f.slot),
            named("settings:fido.removeHelp", f.needed()),
        ),
        "replace" => (
            named("settings:fido.replaceTitle", f.slot),
            if f.entries.len() == 2 {
                named("settings:fido.keepHelp", f.needed())
            } else {
                t("settings:fido.replaceHelp")
            },
        ),
        "recover" => (
            t("settings:fido.recoverTitle"),
            t("settings:fido.recoverHelp"),
        ),
        "disable" => (t("settings:fido.disable"), t("settings:fido.disableHelp")),
        _ => (t("settings:fido.add"), t("settings:fido.prepare")),
    }
}
pub(super) fn page(app: &App, tk: &Tk, layer: &mut Vec<El>) -> Parts {
    let f = &app.settings.dialog.fido;
    let busy = f.ticket.is_some();
    let windows = cfg!(windows) || f.preview_windows;
    let named = |key: &str, name: &str| tr(key, &[("name", name)]);
    let (title, help, action) = match &f.stage {
        Stage::List | Stage::Loading => (
            t("settings:fido.pairTitle"),
            t(if f.entries.len() == 2 {
                "settings:fido.pairOn"
            } else {
                "settings:fido.on"
            }),
            "",
        ),
        Stage::Auth => {
            let (title, help) = auth_text(f);
            (title, help, "settings:fido.check")
        }
        Stage::Rename => (
            t("settings:fido.rename"),
            t("settings:fido.renameHelp"),
            "settings:fido.saveName",
        ),
        Stage::Retain(i) => (
            named("settings:fido.retain", &f.label(*i)),
            t(if *i == 1 && f.change == "rotate" {
                "settings:fido.secondHelp"
            } else {
                "settings:fido.retainHelp"
            }),
            "settings:fido.check",
        ),
        Stage::Enroll => (
            t("settings:fido.enroll"),
            t(if f.change == "enable" {
                "settings:fido.connectFirst"
            } else {
                "settings:fido.connectNew"
            }),
            "settings:fido.register",
        ),
        Stage::Test => (
            named("settings:fido.testTitle", f.name.text.trim()),
            t("settings:fido.testNew"),
            "settings:fido.test",
        ),
        Stage::Save(_) => (
            t("settings:fido.save"),
            t("settings:fido.writeDown"),
            "settings:fido.saved",
        ),
        Stage::Confirm(_) => (
            t("settings:fido.verify"),
            t("settings:fido.confirmHelp"),
            "settings:fido.confirmCode",
        ),
        Stage::Review => {
            let (help, action) = match f.change {
                "enable" => ("settings:fido.warning", "settings:fido.enable"),
                "add" => ("settings:fido.backupNote", "settings:fido.addAndLock"),
                "disable" => ("settings:fido.removing", "settings:fido.disableLock"),
                "remove" => ("settings:fido.rotated", "settings:fido.removeLock"),
                "rotate" => ("settings:fido.rotated", "settings:fido.rotateLock"),
                "recover" => ("settings:fido.rotated", "settings:fido.recoverLock"),
                _ => ("settings:fido.rotated", "settings:fido.replaceLock"),
            };
            (t("settings:fido.review"), t(help), action)
        }
    };
    let mut c = col()
        .key(format!("set-key-body-{}", f.focus()))
        .transition(rune::Transition::none())
        .mount_whole()
        .w_full()
        .gap(tk.r(1.));
    let mut enabled = !busy;
    macro_rules! field {
        ($member:ident,$id:literal,$label:expr,$secure:expr) => {{
            let label = t($label);
            enabled &= !f.$member.text.is_empty();
            c = c.child(labelled(
                tk,
                &label,
                input(
                    tk,
                    &f.$member,
                    $id,
                    &label,
                    "",
                    $secure,
                    !busy,
                    tk.r(2.25),
                    false,
                    |a| &mut a.settings.dialog.fido.$member,
                ),
            ));
        }};
    }
    let list = matches!(f.stage, Stage::List | Stage::Loading);
    if !list {
        c = c.max_w(tk.r(34.)).child(muted(tk, help.clone()));
    }
    match &f.stage {
        Stage::List => c = c.child(listing(app, tk, f, layer)),
        Stage::Loading => {}
        Stage::Auth => {
            field!(
                pass,
                "set-key-password",
                "settings:changePassphrase.currentLabel",
                true
            );
        }
        Stage::Rename | Stage::Enroll => {
            field!(name, "set-key-name", "settings:fido.name", false);
            enabled &= !f.name.text.trim().is_empty() && f.name.text.trim().chars().count() <= 32;
            c = c.child(muted(tk, t("settings:fido.nameHint")));
        }
        Stage::Save(code) => {
            if app.settings.fx.secrets_concealed {
                enabled = false;
                c = c.child(
                    button(
                        tk,
                        "set-key-show",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("settings:fido.reveal"),
                        true,
                    )
                    .on_press(|a: &mut App| a.settings.fx.secrets_concealed = false),
                );
            } else {
                c = c.child(code_panel(tk, code));
            }
            c = c.child(muted(tk, t("settings:fido.store")));
        }
        Stage::Confirm(len) => {
            field!(confirm, "set-key-code", "settings:fido.recovery", true);
            let count = f.confirm.text.chars().count();
            enabled &= count == *len;
            if count != 0 && count != *len {
                c = c.child(muted(
                    tk,
                    tr(
                        "settings:fido.codeLength",
                        &[("current", &count.to_string()), ("total", &len.to_string())],
                    ),
                ));
            }
        }
        Stage::Review => {
            c = c.child(review(app, tk, f));
            if f.change == "disable" {
                field!(
                    new,
                    "set-key-new",
                    "settings:changePassphrase.newLabel",
                    true
                );
                field!(
                    confirm,
                    "set-key-repeat",
                    "settings:changePassphrase.confirmLabel",
                    true
                );
            }
            if !matches!(f.change, "add" | "enable") {
                c = c.child(muted(tk, t("settings:fido.oldBackups")));
            }
        }
        _ => {}
    }
    let device = matches!(f.stage, Stage::Test | Stage::Enroll | Stage::Retain(_))
        || matches!(f.stage, Stage::Auth) && f.change != "enable";
    if device {
        if windows && !f.recovery {
            c = c.child(muted(tk, t("settings:fido.windowsPrompt")));
        } else {
            field!(
                factor,
                "set-key-factor",
                if f.recovery {
                    "settings:fido.recovery"
                } else {
                    "settings:fido.pin"
                },
                true
            );
        }
        if matches!(f.stage, Stage::Auth) && f.can_recover() {
            c = c.child(
                button(
                    tk,
                    "set-key-method",
                    Variant::Link,
                    Size::Sm,
                    None,
                    &t(if f.recovery {
                        "settings:fido.useKey"
                    } else {
                        "settings:fido.useRecovery"
                    }),
                    !busy,
                )
                .on_press(|a: &mut App| {
                    let f = &mut a.settings.dialog.fido;
                    if f.ticket.is_none() {
                        clear(&mut f.factor);
                        f.recovery = !f.recovery;
                        f.error = None;
                    }
                }),
            );
        }
    }
    if matches!(f.stage, Stage::Enroll) {
        c = c.child(super::controls::disclosure(
            app,
            tk,
            "set-key-compatible",
            super::controls::summary_title(tk, t("settings:fido.compatible")),
            false,
            vec![
                col()
                    .w_full()
                    .padding(tk.card_pad())
                    .child(muted(tk, t("settings:fido.requirements"))),
            ],
            None,
        ));
    }
    if let Some(err) = &f.error {
        c = c.child(error_line(tk, err.clone()));
    }
    let mut actions = vec![];
    if !list {
        let variant = if matches!(f.stage, Stage::Review)
            && matches!(f.change, "disable" | "remove" | "recover")
        {
            Variant::Destructive
        } else {
            Variant::Default
        };
        let b = if busy {
            button_busy(
                tk,
                "set-key-submit",
                variant,
                Size::Sm,
                true,
                None,
                &t(if !device || f.recovery {
                    "settings:fido.working"
                } else if windows {
                    "settings:fido.windowsWait"
                } else {
                    "settings:fido.wait"
                }),
                true,
            )
        } else {
            button(
                tk,
                "set-key-submit",
                variant,
                Size::Sm,
                None,
                &t(action),
                enabled,
            )
        };
        actions.push(cancel_button(tk, "set-key-cancel", !busy));
        actions.push(if enabled { b.on_press(submit) } else { b });
    }
    Parts {
        title,
        description: list.then_some(help),
        aside: None,
        side: vec![],
        head_extra: None,
        body: c,
        footer_left: f.progress(tk),
        actions,
        scroll_key: "set-key-scroll".into(),
    }
}

pub(super) fn scene(app: &mut App, change: &'static str, stage: Stage, pair: bool) {
    init(app);
    let f = &mut app.settings.dialog.fido;
    if change != "enable" {
        f.entries
            .push((t("settings:fido.daily"), "2026-02-12".into()));
        if pair {
            f.entries
                .push((t("settings:fido.spare"), "2026-02-18".into()));
        }
    }
    start(app, change, 0);
    let f = &mut app.settings.dialog.fido;
    f.stage = stage;
    if matches!(f.stage, Stage::Review | Stage::Test) {
        f.name = TextEdit::new(t("settings:fido.travel"));
    }
    if change == "actions" {
        app.settings.select = Some("set-key-more-0".into());
    } else if change == "options" {
        app.settings.select = Some("set-key-options".into());
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject_ticket, quiet_app, refuse};
    fn deliver(app: &mut App, data: Value) {
        let (id, ticket) = inject_ticket(app, KIND, "settings.fido");
        app.settings.dialog.fido.ticket = Some(ticket);
        answer(app, &id, KIND, data);
        app.pump();
    }
    #[test]
    fn key_menu_is_local_and_closes_before_authentication() {
        let mut a = quiet_app();
        a.locked = false;
        let before = a.sent.len();
        scene(&mut a, "manage", Stage::List, true);
        let tk = Tk::new(true, 1.);
        let mut layer = Vec::new();
        let _ = page(&a, &tk, &mut layer);
        assert!(layer.is_empty());
        a.settings.select = Some("set-key-more-1".into());
        let _ = page(&a, &tk, &mut layer);
        assert!(!layer.is_empty());
        start(&mut a, "replace", 1);
        assert!(a.settings.select.is_none());
        assert_eq!(a.settings.dialog.fido.slot, 1);
        assert!(matches!(a.settings.dialog.fido.stage, Stage::Auth));
        assert_eq!(a.sent.len(), before);
    }

    #[test]
    fn registration_uses_separate_prompts_and_drops_the_factor_after_submit() {
        let mut a = quiet_app();
        a.locked = false;
        let before = a.sent.len();
        scene(&mut a, "add", Stage::Auth, false);
        assert_eq!(a.sent.len(), before);
        let f = &mut a.settings.dialog.fido;
        f.recovery = true;
        f.pass = TextEdit::new("synthetic passphrase");
        f.factor = TextEdit::new("synthetic recovery");
        submit(&mut a);
        submit(&mut a);
        assert_eq!(a.sent.len(), before + 1);
        let (_, args) = a.sent.last().unwrap();
        assert_eq!(args["action"], "begin");
        assert_eq!(
            args["auth_response"]["recovery_secret"],
            "synthetic recovery"
        );
        assert!(args["auth_response"].get("pin_secret").is_none());
        assert!(a.settings.dialog.fido.pass.text.is_empty());
        assert!(a.settings.dialog.fido.factor.text.is_empty());
        scene(&mut a, "add", Stage::Enroll, false);
        let f = &mut a.settings.dialog.fido;
        f.name = TextEdit::new("Spare");
        f.factor = TextEdit::new("synthetic pin");
        f.plan = Zeroizing::new("opaque".into());
        submit(&mut a);
        let (_, args) = a.sent.last().unwrap();
        assert_eq!(args["action"], "enroll");
        assert_eq!(args["plan_secret"], "opaque");
        assert_eq!(args["auth_response"]["name_secret"], "Spare");
        assert!(args["auth_response"].get("passphrase_secret").is_none());
        assert_eq!(
            args["auth_response"].get("windows_security").is_some(),
            cfg!(windows)
        );
        assert_eq!(
            args["auth_response"].get("pin_secret").is_some(),
            !cfg!(windows)
        );
        assert!(a.settings.dialog.fido.factor.text.is_empty());
    }
    #[test]
    fn concealed_code_and_failed_confirmation_never_commit() {
        let mut a = quiet_app();
        a.locked = false;
        scene(&mut a, "replace", Stage::Test, true);
        crate::settings::effects::window_focus(&mut a, false);
        crate::settings::effects::window_focus(&mut a, true);
        deliver(
            &mut a,
            json!({"step":"confirm_code","plan_secret":"opaque","recovery_secret":"synthetic"}),
        );
        submit(&mut a);
        assert!(matches!(a.settings.dialog.fido.stage, Stage::Save(_)));
        a.settings.fx.secrets_concealed = false;
        submit(&mut a);
        assert!(matches!(a.settings.dialog.fido.stage, Stage::Confirm(9)));
        a.settings.dialog.fido.confirm = TextEdit::new("short");
        submit(&mut a);
        assert!(a.settings.dialog.fido.ticket.is_none());
        let (id, ticket) = inject_ticket(&mut a, KIND, "settings.fido");
        a.settings.dialog.fido.ticket = Some(ticket);
        refuse(&mut a, &id, "security_key_invalid");
        a.pump();
        assert!(matches!(a.settings.dialog.fido.stage, Stage::Confirm(9)));
        assert!(a.read(KIND).is_none());
        subpage::close_page(&mut a);
        assert_eq!(a.sent.last().unwrap().1["action"], "cancel");
    }
    #[test]
    fn sleep_during_commit_reconciles_only_the_current_lock() {
        for (change, keyed, rotating) in [
            ("disable", false, false),
            ("rotate", true, true),
            ("enable", true, false),
        ] {
            let mut app = quiet_app();
            app.locked = false;
            app.encrypted = true;
            scene(&mut app, change, Stage::Review, true);
            let (id, ticket) = inject_ticket(&mut app, KIND, "settings.fido");
            app.settings.dialog.fido.ticket = Some(ticket);
            app.lock_session(true);
            assert_eq!(app.sent.last().unwrap().1["protection"], true);
            let lock = app
                .pending
                .iter()
                .find(|(_, (tag, _, _))| *tag == "app.lock")
                .unwrap()
                .0
                .clone();
            crate::app::tests::drop_answers(&mut app);
            answer(&mut app, &id, KIND, json!({"security_key":!keyed}));
            answer(
                &mut app,
                &lock,
                "daemon.lock",
                json!({"locked":true, "security_key":keyed, "security_key_rotating":rotating}),
            );
            app.pump();
            assert!(app.locked);
            assert_eq!(app.lock.security_key, keyed);
            assert_eq!(app.lock.rotating, rotating);
            assert!(!app.lock.key_interrupted);
            assert!(app.read(KIND).is_none());
        }
    }

    #[test]
    fn commit_failure_identifies_the_credentials_to_keep() {
        for (change, message) in [
            ("replace", "settings:fido.interruptedRotation"),
            ("remove", "settings:fido.interruptedRotation"),
            ("rotate", "settings:fido.interruptedRotation"),
            ("recover", "settings:fido.interruptedRotation"),
            ("add", "settings:fido.interruptedAdd"),
            ("disable", "settings:fido.interruptedDisable"),
            ("enable", "settings:fido.interruptedEnable"),
        ] {
            let mut app = quiet_app();
            app.locked = false;
            scene(&mut app, change, Stage::Review, true);
            let (id, ticket) = inject_ticket(&mut app, KIND, "settings.fido");
            app.settings.dialog.fido.ticket = Some(ticket);
            refuse(&mut app, &id, "storage_failure");
            app.pump();
            assert!(app.locked);
            assert_eq!(app.lock.error, Some(t(message)));
            assert_eq!(
                app.lock.key_interrupted,
                matches!(change, "enable" | "disable")
            );
        }
    }

    #[test]
    fn discarded_reply_cannot_reopen_or_lock_another_form() {
        let mut a = quiet_app();
        a.locked = false;
        scene(&mut a, "replace", Stage::Review, true);
        let (id, ticket) = inject_ticket(&mut a, KIND, "settings.fido");
        a.settings.dialog.fido.ticket = Some(ticket);
        subpage::close_page(&mut a);
        init(&mut a);
        answer(&mut a, &id, KIND, json!({"security_key":true}));
        a.pump();
        assert!(!a.locked);
        assert!(matches!(a.settings.dialog.fido.stage, Stage::Loading));
        deliver(&mut a, json!({"security_key":true}));
        assert!(a.locked && a.lock.security_key);
        assert!(!a.settings.dialog.fido.open);
        assert!(a.read(KIND).is_none());
    }
}
