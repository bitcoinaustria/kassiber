//! Data & storage (DataStorageSettingsPanel.tsx, BackupSettings.tsx): import tools, encrypted
//! backup export / restore, the local database paths and size, and the danger zone.
//!
//! Backups pick their file through the native dialogs, so a real path outside the disposable
//! book: wired, not exercised.

use rune::{El, FileDialogOptions, TextEdit, Tx, col, row, text};
use serde_json::{Value, json};

use super::controls::{PressIf, copy_row, desc, group, input, para, srow, srow_a};
use super::model::format_bytes;
use super::send;
use crate::app::{App, Reply};
use crate::i18n::{t, tc, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::error_line;

#[derive(Default)]
pub struct Backup {
    inventory: Option<Value>,
    inventory_ticket: Option<crate::app::Ticket>,
    remove_ticket: Option<crate::app::Ticket>,
    point: Option<String>,
    /// "export", "restore" or "checkpoint" while the passphrase step shows.
    pub mode: Option<&'static str>,
    pub pass: TextEdit,
    pub second: TextEdit,
    pub confirm: TextEdit,
    pub(super) acknowledged: bool,
    pub preview: Option<Value>,
    pub error: Option<String>,
    pub message: Option<String>,
    /// The path a save or open dialog chose for the request in flight.
    pub path: Option<String>,
    pub received_path: Option<String>,
    /// `toastopen`: Show in Finder for the backup just exported (beside its message).
    pub saved: Vec<crate::toastopen::ToastAction>,
}

#[cfg(feature = "pro")]
impl Backup {
    pub(super) fn received(received_path: Option<String>, preview: Option<Value>) -> Self {
        Self {
            mode: Some("restore"),
            received_path,
            preview,
            ..Default::default()
        }
    }
}

fn error_key(code: &str) -> Option<&'static str> {
    Some(match code {
        "checkpoint_unavailable" => "settings:backup.unavailable",
        "invalid_backup" | "missing_backup" => "settings:backup.errors.invalid",
        "backup_passphrase_required" => "settings:backup.errors.passphrase",
        "invalid_backup_destination" | "backup_export_failed" | "unsafe_restore_target" => {
            "settings:backup.errors.destination"
        }
        "plaintext_database" => "settings:backup.errors.encryption",
        "stale_backup_preview" => "settings:backup.errors.stale",
        "backup_confirmation_required" => "settings:backup.errors.confirmation",
        "project_in_use" => "settings:backup.errors.busy",
        "backup_target_locked" => "settings:backup.errors.locked",
        "restore_install_failed" => "settings:backup.errors.rolledBack",
        "restore_rollback_failed" => "settings:backup.errors.recovery",
        "restore_failed" => "settings:backup.errors.failedLocked",
        _ => return None,
    })
}

/// `reset()`: cancels a previewed restore and clears the form.
fn reset(app: &mut App) {
    if let Some(tok) = app
        .settings
        .backup
        .preview
        .as_ref()
        .and_then(|p| p["token"].as_str())
        .map(str::to_owned)
    {
        app.send(
            "ui.backup.cancel",
            json!({"token": tok}),
            "settings.backup_cancel",
        );
    }
    let b = &mut app.settings.backup;
    b.preview = None;
    b.acknowledged = false;
    b.point = None;
    b.pass = TextEdit::new("");
    b.second = TextEdit::new("");
    b.confirm = TextEdit::new("");
    b.mode = None;
    b.received_path = None;
    b.error = None;
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    let code = r.error_detail["code"]
        .as_str()
        .unwrap_or("backup_failed")
        .to_owned();
    let failure = |app: &mut App| {
        let locked = code == "backup_target_locked"
            || r.error_detail["details"]["locked"].as_bool() == Some(true);
        let text_ = error_key(&code)
            .map(t)
            .unwrap_or_else(|| t("settings:backup.failed"));
        if locked {
            reset(app);
            app.toast(
                crate::app::ToastTone::Error,
                &text_,
                r.error_detail["details"]["recovery_path"]
                    .as_str()
                    .map(|p| tr("settings:backup.recoverySaved", &[("path", p)])),
                Some("backup"),
            );
            super::close(app);
            crate::shell::overlays::lock(app);
        } else {
            app.settings.backup.error = Some(text_);
        }
    };
    match tag {
        "settings.points" => {
            if !app
                .settings
                .backup
                .inventory_ticket
                .as_ref()
                .is_some_and(|ticket| ticket.answers(app))
            {
                return;
            }
            app.settings.backup.inventory_ticket = None;
            if r.error.is_some() {
                app.settings.backup.inventory = None;
                app.settings.backup.error = Some(t("settings:backup.unavailable"));
            } else {
                if app.settings.backup.point.as_ref().is_some_and(|id| {
                    !r.data["checkpoints"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|p| p["id"].as_str() == Some(id.as_str()))
                }) {
                    reset(app);
                    app.settings.backup.error = Some(t("settings:backup.unavailable"));
                }
                app.settings.backup.inventory = Some(r.data.clone());
            }
        }
        "settings.point_remove" => {
            if !app
                .settings
                .backup
                .remove_ticket
                .as_ref()
                .is_some_and(|ticket| ticket.answers(app))
            {
                return;
            }
            app.settings.backup.remove_ticket = None;
            if r.error.is_some() {
                failure(app);
            } else {
                reset(app);
                if r.data["warning"] == "checkpoint_directory_sync_failed" {
                    app.settings.backup.error = Some(t("settings:backup.removalWarning"));
                }
            }
            load_points(app);
        }
        "settings.backup_export" => {
            app.settings.backup.pass = TextEdit::new("");
            app.settings.backup.second = TextEdit::new("");
            if r.error.is_some() {
                failure(app);
            } else {
                let path = app.settings.backup.path.take().unwrap_or_default();
                reset(app);
                app.settings.backup.saved = crate::toastopen::for_path(&path, false);
                app.settings.backup.message =
                    Some(tr("settings:backup.exported", &[("path", &path)]));
            }
        }
        "settings.backup_preview" => {
            app.settings.backup.pass = TextEdit::new("");
            app.settings.backup.second = TextEdit::new("");
            if r.error.is_some() {
                failure(app);
            } else {
                app.settings.backup.acknowledged = false;
                app.settings.backup.confirm = TextEdit::new("");
                app.settings.backup.preview = Some(r.data.clone());
            }
        }
        "settings.backup_apply" => {
            if r.error.is_some() {
                if code == "stale_backup_preview" {
                    app.settings.backup.preview = None;
                    app.settings.backup.confirm = TextEdit::new("");
                }
                failure(app);
            } else {
                app.settings.backup.preview = None;
                reset(app);
                if let Some(p) = r.data["pre_restore_backup"].as_str() {
                    app.shell.note(
                        &t("settings:data.backupHeading"),
                        Some(tr("settings:backup.recoverySaved", &[("path", p)])),
                        crate::app::ToastTone::Info,
                        app.clock,
                    );
                }
                super::close(app);
                crate::shell::overlays::lock(app);
            }
        }
        _ => {}
    }
}

fn export(app: &mut App, tx: &mut Tx) {
    app.settings.backup.error = None;
    app.settings.backup.message = None;
    app.settings.backup.saved = vec![];
    let opts = FileDialogOptions {
        title: t("settings:backup.export"),
        file_name: Some("backup.kassiber".into()),
        ..Default::default()
    }
    .filter("Kassiber", &["kassiber"]);
    tx.save_file(
        opts,
        |a: &mut App, r: rune::FileDialogResult, _: &mut Tx| {
            if let Ok(Some(p)) = r {
                let path = p.to_string_lossy().into_owned();
                a.settings.backup.path = Some(path.clone());
                let args =
                    json!({"path": path, "backup_passphrase_secret": a.settings.backup.pass.text});
                send(a, "ui.backup.export", args, "settings.backup_export");
            }
        },
    );
}

fn preview(app: &mut App, tx: &mut Tx) {
    app.settings.backup.error = None;
    app.settings.backup.message = None;
    if let Some(path) = &app.settings.backup.received_path {
        let args = json!({"path":path,"backup_passphrase_secret":app.settings.backup.pass.text,"database_passphrase_secret":app.settings.backup.second.text});
        send(app, "ui.backup.preview", args, "settings.backup_preview");
        return;
    }
    let opts = FileDialogOptions {
        title: t("settings:backup.choose"),
        ..Default::default()
    }
    .filter("Kassiber", &["kassiber"]);
    tx.open_file(opts, |a: &mut App, r: rune::FileDialogResult, _: &mut Tx| {
        if let Ok(Some(p)) = r {
            let args = json!({"path": p.to_string_lossy(), "backup_passphrase_secret": a.settings.backup.pass.text, "database_passphrase_secret": a.settings.backup.second.text});
            send(a, "ui.backup.preview", args, "settings.backup_preview");
        }
    });
}

pub(super) fn remove_point(app: &mut App, id: String) {
    app.settings.backup.remove_ticket = Some(app.send_ticket(
        "ui.backup.checkpoint_remove",
        json!({"checkpoint_id": id, "confirm":"DELETE"}),
        "settings.point_remove",
    ));
}

pub fn load_points(app: &mut App) {
    app.settings.backup.inventory_ticket =
        Some(app.send_ticket("ui.backup.checkpoints", Value::Null, "settings.points"));
}

/// Opening a point never applies it or submits credentials.
pub fn review_point(app: &mut App, id: &str) {
    if app.settings.is_busy("settings.backup_apply")
        || app.settings.backup.remove_ticket.is_some()
        || app.settings.is_busy("settings.backup_preview")
    {
        return;
    }
    super::open_section(app, "data#backup");
    if !super::showing(app) || super::current(app) != super::DATA {
        return;
    }
    reset(app);
    let b = &mut app.settings.backup;
    b.mode = Some("checkpoint");
    b.point = Some(id.to_owned());
    b.message = None;
}

fn point_time(id: &str) -> String {
    let Some(ms) = id
        .split_once('-')
        .and_then(|(stamp, _)| stamp.parse::<i64>().ok())
        .filter(|n| (0..10_000_000_000_000).contains(n))
    else {
        return t("settings:backup.unavailable");
    };
    let secs = ms / 1000;
    let date = crate::format::Day::from_epoch_days(secs / 86400).numeric_ui();
    format!(
        "{date} {:02}:{:02}:{:02} UTC",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60
    )
}

fn backup(app: &App, tk: &Tk) -> El {
    let b = &app.settings.backup;
    let busy = b.remove_ticket.is_some()
        || [
            "settings.backup_export",
            "settings.backup_preview",
            "settings.backup_apply",
        ]
        .iter()
        .any(|t| app.settings.is_busy(t));
    let mut g = group()
        .anchor("backup")
        .title(t("settings:data.backupHeading"))
        .footer(t("settings:backup.scope"));
    if let Some(path) = &b.received_path {
        g = g.row(srow(
            app,
            tk,
            t("settings:devices.received"),
            desc(tk, format!("{} · {path}", t("settings:devices.replace"))),
            vec![],
        ));
    }
    match (b.mode, &b.preview) {
        (None, _) => {
            if let Some(data) = &b.inventory {
                let size = |name: &str| format_bytes(data[name].as_f64().unwrap_or_default());
                for (field, key) in [
                    ("migration_copies", "settings:backup.migrationCopies"),
                    ("recovery_copies", "settings:backup.recoveryCopies"),
                ] {
                    if data[field] == true {
                        g = g.row(para(tk, t(key), super::controls::amber_soft(tk)));
                    }
                }
                let encrypted = app
                    .read("status")
                    .is_some_and(|s| s["database_encrypted"] == true);
                g = g.row(srow(
                    app,
                    tk,
                    tr(
                        "settings:backup.pointStorage",
                        &[("size", &size("checkpoint_bytes"))],
                    ),
                    desc(
                        tk,
                        t(if encrypted {
                            "settings:backup.pointDescription"
                        } else {
                            "settings:backup.pointsOff"
                        }),
                    ),
                    vec![],
                ));
                for (i, point) in data["checkpoints"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let Some(id) = point["id"].as_str() else {
                        continue;
                    };
                    let review = id.to_owned();
                    let remove = id.to_owned();
                    g = g.row(srow(
                        app,
                        tk,
                        point_time(id),
                        desc(
                            tk,
                            format_bytes(point["size_bytes"].as_f64().unwrap_or_default()),
                        ),
                        vec![
                            button(
                                tk,
                                format!("set-point-review-{i}"),
                                Variant::Outline,
                                Size::Sm,
                                None,
                                &t("settings:backup.reviewPoint"),
                                !busy,
                            )
                            .press_if(!busy, move |a| review_point(a, &review)),
                            button(
                                tk,
                                format!("set-point-remove-{i}"),
                                Variant::Outline,
                                Size::Sm,
                                None,
                                &t("settings:backup.deletePoint"),
                                !busy,
                            )
                            .press_if(!busy, move |a| {
                                super::dialogs::confirm(
                                    a,
                                    super::controls::Ask::t("settings:backup.deleteQuestion"),
                                    super::dialogs::Confirmed::DeletePoint(remove.clone()),
                                )
                            }),
                        ],
                    ));
                }
            }
            g = g
                .row(srow(
                    app,
                    tk,
                    t("settings:backup.exportLabel"),
                    desc(tk, t("settings:backup.exportDescription")),
                    vec![
                        button(
                            tk,
                            "set-backup-export",
                            Variant::Outline,
                            Size::Sm,
                            None,
                            &t("settings:backup.export"),
                            true,
                        )
                        .on_press(|a: &mut App| {
                            a.settings.backup.mode = Some("export");
                            a.settings.backup.message = None;
                        }),
                    ],
                ))
                .row(srow(
                    app,
                    tk,
                    t("settings:backup.restoreLabel"),
                    desc(tk, t("settings:backup.restoreDescription")),
                    vec![
                        button(
                            tk,
                            "set-backup-restore",
                            Variant::Outline,
                            Size::Sm,
                            None,
                            &t("settings:backup.restore"),
                            true,
                        )
                        .on_press(|a: &mut App| {
                            a.settings.backup.mode = Some("restore");
                            a.settings.backup.message = None;
                        }),
                    ],
                ));
        }
        (Some(mode), None) => {
            if mode == "export" {
                g = g.row(srow(
                    app,
                    tk,
                    t("settings:backup.exportScope"),
                    desc(tk, t("settings:backup.exportWarning")),
                    vec![],
                ));
            }
            let second_label = t(if mode == "export" {
                "settings:backup.confirmPassphrase"
            } else {
                "settings:backup.databasePassphrase"
            });
            if let Some(id) = &b.point {
                g = g.row(srow(
                    app,
                    tk,
                    point_time(id),
                    desc(tk, t("settings:backup.pointWarning")),
                    vec![],
                ));
            } else {
                g = g.row(srow(
                    app,
                    tk,
                    t("settings:backup.passphrase"),
                    None,
                    vec![
                        input(
                            tk,
                            &b.pass,
                            "set-backup-pass",
                            &t("settings:backup.passphrase"),
                            "",
                            true,
                            !busy,
                            tk.r(2.0),
                            false,
                            |a: &mut App| &mut a.settings.backup.pass,
                        )
                        .w(tk.r(12.0)),
                    ],
                ));
            }
            g = g.row(srow(
                app,
                tk,
                second_label.clone(),
                None,
                vec![
                    input(
                        tk,
                        &b.second,
                        "set-backup-second",
                        &second_label,
                        "",
                        true,
                        !busy,
                        tk.r(2.0),
                        false,
                        |a: &mut App| &mut a.settings.backup.second,
                    )
                    .w(tk.r(12.0)),
                ],
            ));
            let ok = !busy
                && (mode == "checkpoint" || !b.pass.text.is_empty())
                && !b.second.text.is_empty()
                && (mode != "export" || b.pass.text == b.second.text);
            let go_label = t(if busy {
                "settings:backup.working"
            } else if mode == "export" {
                "settings:backup.export"
            } else if mode == "checkpoint" {
                "settings:backup.reviewPoint"
            } else {
                "settings:backup.preview"
            });
            let go = button(
                tk,
                "set-backup-go",
                Variant::Outline,
                Size::Sm,
                None,
                &go_label,
                ok,
            );
            let go = if ok {
                go.on_press(move |a: &mut App, tx: &mut Tx| {
                    if mode == "export" {
                        export(a, tx)
                    } else if mode == "checkpoint" {
                        a.settings.backup.error = None;
                        let b = &a.settings.backup;
                        let args = json!({
                            "checkpoint_id": b.point,
                            "database_passphrase_secret": b.second.text
                        });
                        send(a, "ui.backup.preview", args, "settings.backup_preview");
                    } else {
                        preview(a, tx)
                    }
                })
            } else {
                go
            };
            g = g.row(
                row()
                    .w_full()
                    .py(tk.r(0.9375))
                    .gap(tk.r(0.5))
                    .justify_end()
                    .child(
                        button(
                            tk,
                            "set-backup-cancel",
                            Variant::Outline,
                            Size::Sm,
                            None,
                            &t("settings:backup.cancel"),
                            !busy,
                        )
                        .press_if(!busy, reset),
                    )
                    .child(go),
            );
        }
        (Some(_), Some(p)) => {
            let list = |v: &Value| {
                v.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let info = col()
                .w_full()
                .py(tk.r(0.9375))
                .gap(tk.r(0.25))
                .child(
                    text(tc(
                        "settings:backup.replaceTarget",
                        p["target"]["book_count"].as_u64().unwrap_or(0) as usize,
                        &[],
                    ))
                    .font(tk.tsm(500.0))
                    .color(tk.fg),
                )
                .child(
                    text(p["target_data_root"].as_str().unwrap_or("").to_owned())
                        .font(tk.txs(400.0).mono())
                        .color(tk.muted_fg)
                        .wrap_anywhere(),
                )
                .child(
                    text(list(&p["target"]["books"]))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap_anywhere(),
                )
                .child(
                    text(tc(
                        "settings:backup.incoming",
                        p["incoming"]["book_count"].as_u64().unwrap_or(0) as usize,
                        &[(
                            "attachments",
                            &p["attachments_files"].as_u64().unwrap_or(0).to_string(),
                        )],
                    ))
                    .font(tk.tsm(500.0))
                    .color(tk.fg)
                    .mt(tk.r(0.5)),
                )
                .child(
                    text(list(&p["incoming"]["books"]))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap_anywhere(),
                )
                .child(
                    text(tr(
                        "settings:backup.replaces",
                        &[("paths", &list(&p["replaces"]))],
                    ))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .wrap()
                    .mt(tk.r(0.5)),
                )
                .child(
                    text(t("settings:backup.recovery"))
                        .font(tk.tsm(400.0))
                        .color(tk.muted_fg)
                        .wrap(),
                );
            if p["device_update"] == true {
                g = g.row(para(
                    tk,
                    t("settings:devices.updateWarning"),
                    super::controls::amber_soft(tk),
                ));
            }
            if let Some(id) = &b.point {
                g = g.row(srow(
                    app,
                    tk,
                    point_time(id),
                    desc(tk, t("settings:backup.pointWarning")),
                    vec![],
                ));
                for (field, key) in [
                    ("wallets", "settings:backup.walletCount"),
                    ("transactions", "settings:backup.rowCount"),
                    ("attachments", "settings:backup.attachmentCount"),
                    ("quarantines", "settings:backup.holdCount"),
                ] {
                    let count = |side: &str| {
                        p[side]["counts"][field]
                            .as_u64()
                            .map(|n| n.to_string())
                            .unwrap_or_else(|| "–".into())
                    };
                    g = g.row(srow(
                        app,
                        tk,
                        t(key),
                        None,
                        vec![
                            text(tr(
                                "settings:backup.change",
                                &[("now", &count("target")), ("then", &count("incoming"))],
                            ))
                            .font(tk.tsm(500.0))
                            .color(tk.fg),
                        ],
                    ));
                }
            }
            g = g.row(info);
            for item in p["revision_comparison"].as_array().into_iter().flatten() {
                let n = |k: &str| item[k].as_u64().unwrap_or_default();
                let (local, incoming, common) = (n("local"), n("incoming"), n("common"));
                let label = if app.prefs.hide_sensitive() {
                    t("review:versions.hidden")
                } else {
                    item["label"].as_str().unwrap_or_default().to_owned()
                };
                let summary = tr(
                    "review:versions.compare",
                    &[
                        ("name", &label),
                        ("common", &common.to_string()),
                        ("local", &local.to_string()),
                        ("incoming", &incoming.to_string()),
                    ],
                );
                let status = match (local, incoming) {
                    (0, 0) => "same",
                    (0, _) => "newer",
                    (_, 0) => "olderCopy",
                    _ if common == 0 => "unrelated",
                    _ => "fork",
                };
                g = g.row(srow(
                    app,
                    tk,
                    summary,
                    desc(tk, t(&format!("review:versions.{status}"))),
                    vec![],
                ));
            }
            let risky = p["replaces_versions"] == true;
            if risky {
                let label = t("review:versions.ack");
                let warning = if p["unverified_local_history"] == true {
                    "review:versions.unverified"
                } else {
                    "review:versions.recovery"
                };
                g = g.row(para(tk, t(warning), super::controls::amber_soft(tk)));
                g = g.row(srow(
                    app,
                    tk,
                    label.clone(),
                    None,
                    vec![super::controls::switch(
                        tk,
                        "set-backup-versions",
                        b.acknowledged,
                        &label,
                        !busy,
                        |a, on| a.settings.backup.acknowledged = on,
                    )],
                ));
            }
            if p["unavailable_secrets"].as_bool() == Some(true) {
                g = g.row(para(
                    tk,
                    t("settings:backup.secretWarning"),
                    super::controls::amber_soft(tk),
                ));
            }
            g = g.row(srow(
                app,
                tk,
                t("settings:backup.confirmRestore"),
                None,
                vec![
                    input(
                        tk,
                        &b.confirm,
                        "set-backup-confirm",
                        &t("settings:backup.confirmRestore"),
                        "",
                        false,
                        !busy,
                        tk.r(2.0),
                        false,
                        |a: &mut App| &mut a.settings.backup.confirm,
                    )
                    .w(tk.r(12.0)),
                ],
            ));
            let ok = !busy && (!risky || b.acknowledged) && b.confirm.text == "RESTORE";
            g = g.row(
                row()
                    .w_full().py(tk.r(0.9375))
                    .gap(tk.r(0.5))
                    .justify_end()
                    .child(
                        button(
                            tk,
                            "set-backup-cancel2",
                            Variant::Outline,
                            Size::Sm,
                            None,
                            &t("settings:backup.cancel"),
                            !busy,
                        )
                        .press_if(!busy, reset),
                    )
                    .child(
                        button(
                            tk,
                            "set-backup-replace",
                            Variant::Destructive,
                            Size::Sm,
                            None,
                            &t(if busy {
                                "settings:backup.working"
                            } else {
                                "settings:backup.replace"
                            }),
                            ok,
                        )
                        .press_if(ok, |a| {
                            let tok = a
                                .settings
                                .backup
                                .preview
                                .as_ref()
                                .and_then(|p| p["token"].as_str())
                                .unwrap_or("")
                                .to_owned();
                            let args =
                                json!({"token": tok, "confirm": a.settings.backup.confirm.text,
                                    "acknowledge_local_versions":a.settings.backup.acknowledged});
                            send(a, "ui.backup.apply", args, "settings.backup_apply");
                        }),
                    ),
            );
        }
    }
    // Time Machine and synced folders for the open book (crate::osleaks::backup).
    g = g.rows(crate::osleaks::ui::data_rows(app, tk));
    if let Some(e) = &b.error {
        let row_ = col()
            .w_full()
            .py(tk.r(0.9375))
            .child(error_line(tk, e.clone()));
        g = g.row(super::controls::dismissable(
            tk,
            "set-backup-error-dismiss",
            row_,
            tk.destructive,
            |a| a.settings.backup.error = None,
        ));
    }
    if let Some(m) = &b.message {
        let mut content = para(tk, m.clone(), tk.fg).role("status");
        // `toastopen`: the backup's Show in Finder under its message (no Open: a backup is not
        // a document).
        if !b.saved.is_empty() {
            content = col().w_full().child(content).child(
                crate::toastopen::links(tk, &b.saved, |a| format!("set-backup-{}", a.id))
                    .pb(tk.r(0.75))
                    .mt(tk.r(-0.375)),
            );
        }
        g = g.row(super::controls::dismissable(
            tk,
            "set-backup-message-dismiss",
            content,
            tk.muted_fg,
            |a| a.settings.backup.message = None,
        ));
    }
    g.build(app, tk)
}

pub fn view(app: &App, tk: &Tk, _layer: &mut Vec<El>) -> El {
    let status = app.read("status");
    let storage = app.settings.storage.as_ref().filter(|s| !s.is_null());
    let loading = t("common:state.loading");
    let import = group()
        .title(t("settings:groups.imports"))
        .row(srow_a(
            app,
            tk,
            t("settings:data.importHeading"),
            desc(tk, t("settings:data.importDescription")),
            vec![
                button(
                    tk,
                    "set-open-imports",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("settings:data.openImportTools"),
                    true,
                )
                .on_press(|a: &mut App| {
                    super::close(a);
                    a.navigate("/imports");
                }),
            ],
            Some("importData"),
        ))
        .build(app, tk);
    let size = match storage {
        Some(s) => match s["database_bytes"].as_f64() {
            Some(b) => format_bytes(b),
            None => t("settings:data.databaseSizeUnknown"),
        },
        None => loading.clone(),
    };
    let wal = storage
        .and_then(|s| s["wal_bytes"].as_f64())
        .filter(|w| *w > 0.0)
        .map(|w| {
            tr(
                "settings:data.databaseSizeWal",
                &[("size", &format_bytes(w))],
            )
        });
    let copy = |label: &str| tr("settings:page.copy", &[("label", label)]);
    let mut local = group()
        .title(t("settings:data.localDatabaseHeading"))
        .row(copy_row(
            app,
            tk,
            "set-copy-root",
            &t("settings:data.dataRootLabel"),
            status
                .and_then(|s| s["data_root"].as_str())
                .map(str::to_owned),
            copy(&t("settings:data.dataRootLabel")),
            &loading,
            Some("dataRoot"),
        ))
        .row(copy_row(
            app,
            tk,
            "set-copy-db",
            &t("settings:data.databaseLabel"),
            status
                .and_then(|s| s["database"].as_str())
                .map(str::to_owned),
            copy(&t("settings:data.databaseLabel")),
            &loading,
            Some("databasePath"),
        ))
        .row(srow_a(
            app,
            tk,
            t("settings:data.databaseSizeLabel"),
            wal.and_then(|w| desc(tk, w)),
            vec![
                text(size)
                    .font(tk.tsm(400.0).features("'tnum' 1"))
                    .color(tk.muted_fg),
            ],
            Some("databaseSize"),
        ));
    if let Some(data) = &app.settings.backup.inventory {
        for (field, label, detail) in [
            (
                "attachments_bytes",
                "settings:backup.attachmentFiles",
                "settings:backup.attachmentSecurity",
            ),
            (
                "exports_bytes",
                "settings:backup.exportFiles",
                "settings:backup.exportSecurity",
            ),
        ] {
            local = local.row(srow(
                app,
                tk,
                t(label),
                desc(tk, t(detail)),
                vec![
                    text(
                        data[field]
                            .as_f64()
                            .map(format_bytes)
                            .unwrap_or_else(|| t("settings:data.databaseSizeUnknown")),
                    )
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg),
                ],
            ));
        }
    }
    let local = local.build(app, tk);
    let book = super::dialogs::book_label(app);
    let reset_enabled = !app.settings.is_busy("settings.reset_book") && book.is_some();
    let delete_enabled = !app.settings.is_busy("settings.delete_books");
    let danger = group()
        .title(t("settings:data.dangerHeading"))
        .row(srow_a(
            app,
            tk,
            t("settings:data.resetWelcomeTitle"),
            desc(tk, t("settings:data.resetWelcomeDescription")),
            vec![
                button(
                    tk,
                    "set-reset-welcome",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("settings:data.resetWelcomeButton"),
                    true,
                )
                .on_press(|a: &mut App| {
                    super::dialogs::confirm(
                        a,
                        super::controls::Ask::t("settings:resetWelcome.confirm"),
                        super::dialogs::Confirmed::ResetWelcome,
                    )
                }),
            ],
            Some("resetWelcome"),
        ))
        .row(srow_a(
            app,
            tk,
            t("settings:data.resetBookTitle"),
            desc(tk, t("settings:data.resetBookDescription")),
            vec![
                button(
                    tk,
                    "set-reset-book",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("settings:data.resetBookButton"),
                    reset_enabled,
                )
                .press_if(reset_enabled, super::dialogs::open_reset_book),
            ],
            Some("resetBook"),
        ))
        .row(srow_a(
            app,
            tk,
            t("settings:data.deleteBooksTitle"),
            desc(tk, t("settings:data.deleteBooksDescription")),
            vec![
                button(
                    tk,
                    "set-delete-books",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("settings:data.deleteBooksButton"),
                    delete_enabled,
                )
                .press_if(delete_enabled, super::dialogs::open_delete_books),
            ],
            Some("deleteBooks"),
        ))
        .build(app, tk);
    // The database paths and size are reference detail: behind Advanced, after the danger zone.
    col()
        .w_full()
        .gap(tk.r(1.5))
        .child(
            col()
                .w_full()
                .gap(tk.r(1.5))
                .child(import)
                .child(backup(app, tk)),
        )
        .child(danger)
        .child(super::controls::advanced(app, tk, ADVANCED, vec![local]))
}

/// The Advanced fold's open-state key (`search::reveal_key`).
pub const ADVANCED: &str = "set-adv-data";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::quiet_app;

    #[test]
    fn saved_chat_only_opens_a_review_and_expired_points_clear_the_form() {
        let id = "1700000000000-00000000000000000000000000000000";
        let action =
            json!({"tool":"ui.transactions.metadata.update","transaction":"tx","event":"event"});
        let messages = crate::assistant::model::stored_messages(&json!({"messages":[
            {"role":"assistant","content":"","provenance":{"restore_point":id,"write_actions":[action],"other":"discarded"}},
            {"role":"user","content":"Hello","provenance":{"restore_point":id}}
        ]}));
        assert_eq!(messages.len(), 2);
        assert!(messages[1].provenance.is_none());
        let p = messages[0].provenance.as_ref().unwrap();
        assert_eq!(p, &json!({"restore_point":id,"write_actions":[action]}));
        assert!(messages[0].tool_calls.is_empty());
        let mut app = quiet_app();
        app.onboarding.identity = Some(Default::default());
        app.locked = true;
        review_point(&mut app, id);
        assert!(app.settings.backup.point.is_none());
        app.locked = false;
        review_point(&mut app, id);
        assert_eq!(app.settings.backup.point.as_deref(), Some(id));
        assert!(app.settings.backup.preview.is_none());
        assert!(app.pending.is_empty());
        assert_eq!(point_time(id), "2023-11-14 22:13:20 UTC");
        crate::i18n::set_lang(crate::i18n::Lang::De);
        assert_eq!(point_time(id), "14.11.2023 22:13:20 UTC");
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let mut reply = Reply {
            kind: "ui.backup.checkpoints".into(),
            data: json!({"checkpoints":[]}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        let (old, _old_ticket) =
            crate::app::tests::inject_ticket(&mut app, &reply.kind, "settings.points");
        let (current, ticket) =
            crate::app::tests::inject_ticket(&mut app, &reply.kind, "settings.points");
        app.settings.backup.inventory_ticket = Some(ticket);
        crate::app::tests::answer(&mut app, &old, &reply.kind, reply.data.clone());
        app.pump();
        assert_eq!(app.settings.backup.point.as_deref(), Some(id));
        assert!(app.settings.backup.inventory.is_none());
        crate::app::tests::answer(&mut app, &current, &reply.kind, reply.data.clone());
        app.pump();
        assert!(app.settings.backup.point.is_none());
        assert!(app.settings.backup.error.is_some());

        review_point(&mut app, id);
        app.settings.backup.confirm = TextEdit::new("RESTORE");
        app.settings.backup.preview = Some(json!({"token":"old"}));
        reply.error = Some("expired".into());
        reply.error_detail = json!({"code":"stale_backup_preview"});
        on_reply(&mut app, "settings.backup_apply", &reply);
        assert!(app.settings.backup.preview.is_none());
        assert!(app.settings.backup.confirm.text.is_empty());

        let kind = "ui.backup.checkpoint_remove";
        let (old, ticket) =
            crate::app::tests::inject_ticket(&mut app, kind, "settings.point_remove");
        app.settings.backup.remove_ticket = Some(ticket);
        app.settings.backup = Backup::default();
        review_point(&mut app, id);
        crate::app::tests::answer(&mut app, &old, kind, json!({}));
        app.pump();
        assert_eq!(app.settings.backup.point.as_deref(), Some(id));
        assert!(app.settings.backup.inventory_ticket.is_none());
        let (current, ticket) =
            crate::app::tests::inject_ticket(&mut app, kind, "settings.point_remove");
        app.settings.backup.remove_ticket = Some(ticket);
        crate::app::tests::answer(&mut app, &current, kind, json!({}));
        app.pump();
        assert!(app.settings.backup.remove_ticket.is_none());
        assert!(app.settings.backup.inventory_ticket.is_some());
    }
}
