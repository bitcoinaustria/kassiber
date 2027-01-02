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
    pub(super) inventory: Option<Value>,
    pub(super) inventory_ticket: Option<crate::app::Ticket>,
    remove_ticket: Option<crate::app::Ticket>,
    point: Option<String>,
    /// "export", "restore" or "checkpoint" while the passphrase step shows.
    pub mode: Option<&'static str>,
    pub pass: TextEdit,
    pub second: TextEdit,
    pub recovery: TextEdit,
    pub confirm: TextEdit,
    confirm_protection: bool,
    pub preview: Option<Value>,
    pub error: Option<String>,
    pub message: Option<String>,
    /// The path a save or open dialog chose for the request in flight.
    pub path: Option<String>,
    /// `toastopen`: Show in Finder for the backup just exported (beside its message).
    pub saved: Vec<crate::toastopen::ToastAction>,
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
    b.point = None;
    b.pass = TextEdit::new("");
    b.second = TextEdit::new("");
    b.recovery = TextEdit::new("");
    b.confirm = TextEdit::new("");
    b.confirm_protection = false;
    b.mode = None;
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
            app.settings.backup.confirm = TextEdit::new("");
            app.settings.backup.confirm_protection = false;
            app.settings.backup.preview = None;
            app.settings.backup.recovery = TextEdit::new("");
            app.settings.backup.pass = TextEdit::new("");
            app.settings.backup.second = TextEdit::new("");
            if r.error.is_some() {
                failure(app);
            } else {
                app.settings.backup.preview = Some(r.data.clone());
            }
        }
        "settings.backup_apply" => {
            if r.error.is_some() {
                if code == "stale_backup_preview" {
                    app.settings.backup.preview = None;
                    app.settings.backup.confirm = TextEdit::new("");
                    app.settings.backup.confirm_protection = false;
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
                // The verified restore can replace a plaintext book with an encrypted one.
                app.encrypted = r.data["database_encrypted"] == true;
                app.lock.set_protection(&r.data);
                app.lock.security_key &= app.encrypted;
                app.lock.sets = Default::default();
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
    let opts = FileDialogOptions {
        title: t("settings:backup.choose"),
        ..Default::default()
    }
    .filter("Kassiber", &["kassiber"]);
    tx.open_file(opts, |a: &mut App, r: rune::FileDialogResult, _: &mut Tx| {
        if let Ok(Some(p)) = r {
            let args = json!({"path": p.to_string_lossy(), "backup_passphrase_secret": a.settings.backup.pass.text, "database_passphrase_secret": a.settings.backup.second.text,"recovery_secret":a.settings.backup.recovery.text});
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
    if is_plain(id) {
        send(
            app,
            "ui.backup.preview",
            json!({"checkpoint_id":id}),
            "settings.backup_preview",
        );
    }
}

fn is_plain(id: &str) -> bool {
    id.ends_with("-plain-upgrade")
}

fn point_warning(id: &str) -> String {
    t(if is_plain(id) {
        "settings:backup.plainWarning"
    } else if id.ends_with("-upgrade") {
        "settings:backup.upgradeWarning"
    } else {
        "settings:backup.pointWarning"
    })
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
    let time = format!(
        "{date} {:02}:{:02}:{:02} UTC",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60
    );
    if is_plain(id) {
        tr("settings:backup.plainTime", &[("time", &time)])
    } else if id.ends_with("-upgrade") {
        tr("settings:backup.upgradeTime", &[("time", &time)])
    } else {
        time
    }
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
    match (b.mode, &b.preview) {
        (None, _) => {
            if let Some(data) = &b.inventory {
                let size = |name: &str| format_bytes(data[name].as_f64().unwrap_or_default());
                for (field, key) in [
                    ("migration_copies", "settings:backup.migrationCopies"),
                    ("recovery_copies", "settings:backup.recoveryCopies"),
                ] {
                    if data[field] == true {
                        g = g.row(para(tk, t(key), super::controls::amber_soft(tk)).key(field));
                    }
                }
                let encrypted = data["database_encrypted"]
                    .as_bool()
                    .unwrap_or_else(|| super::effects::encrypted(app));
                let points = data["checkpoints"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let has_plain = points
                    .iter()
                    .any(|point| point["id"].as_str().is_some_and(is_plain));
                if data["restore_bytes"].as_u64().unwrap_or_default() > 0 {
                    g = g.row(
                        srow(
                            app,
                            tk,
                            tr("settings:backup.total", &[("size", &size("restore_bytes"))]),
                            desc(tk, t("settings:backup.shared")),
                            vec![],
                        )
                        .key("restore_bytes"),
                    );
                }
                for upgrade in [true, false] {
                    let rows = points.iter().enumerate().filter(|(_, point)| {
                        point["id"]
                            .as_str()
                            .is_some_and(|id| id.ends_with("-upgrade") == upgrade)
                    });
                    let (title, key, description) = if upgrade {
                        (
                            "settings:backup.upgradeStorage",
                            "upgrade_bytes",
                            if encrypted && has_plain {
                                "settings:backup.previousPlain"
                            } else if !encrypted {
                                "settings:backup.plainDescription"
                            } else {
                                "settings:backup.upgradeDescription"
                            },
                        )
                    } else {
                        (
                            "settings:backup.pointStorage",
                            "checkpoint_bytes",
                            if encrypted {
                                "settings:backup.pointDescription"
                            } else {
                                "settings:backup.pointsOff"
                            },
                        )
                    };
                    g = g.row(
                        srow(
                            app,
                            tk,
                            tr(title, &[("number", &rows.clone().count().to_string())]),
                            desc(tk, t(description)),
                            vec![],
                        )
                        .key(key),
                    );
                    for (i, point) in rows {
                        let Some(id) = point["id"].as_str() else {
                            continue;
                        };
                        let can_review = !(busy || encrypted && is_plain(id));
                        let review = id.to_owned();
                        let remove = id.to_owned();
                        g = g.row(
                            srow(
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
                                        can_review,
                                    )
                                    .press_if(can_review, move |a| review_point(a, &review)),
                                    button(
                                        tk,
                                        format!("set-point-remove-{i}"),
                                        Variant::Outline,
                                        Size::Sm,
                                        None,
                                        &t("settings:backup.deletePoint"),
                                        !busy,
                                    )
                                    .press_if(
                                        !busy,
                                        move |a| {
                                            super::dialogs::confirm(
                                                a,
                                                super::controls::Ask::t(
                                                    "settings:backup.deleteQuestion",
                                                ),
                                                super::dialogs::Confirmed::DeletePoint(
                                                    remove.clone(),
                                                ),
                                            )
                                        },
                                    ),
                                ],
                            )
                            .key(format!("set-point-{id}")),
                        );
                    }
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
                g = g.row(
                    srow(app, tk, point_time(id), desc(tk, point_warning(id)), vec![])
                        .key("set-point-password-info"),
                );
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
            let plain = b.point.as_deref().is_some_and(is_plain);
            if !plain {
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
            }
            if !plain && mode != "export" {
                let label = t("settings:fido.recovery");
                g = g.row(srow(
                    app,
                    tk,
                    label.clone(),
                    desc(tk, t("settings:fido.backup")),
                    vec![
                        input(
                            tk,
                            &b.recovery,
                            "set-backup-recovery",
                            &label,
                            "",
                            true,
                            !busy,
                            tk.r(2.0),
                            false,
                            |a| &mut a.settings.backup.recovery,
                        )
                        .w(tk.r(12.0)),
                    ],
                ));
            }
            let ok = !busy
                && (mode == "checkpoint" || !b.pass.text.is_empty())
                && (plain || !b.second.text.is_empty())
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
                        let mut args = json!({"checkpoint_id": b.point});
                        if !plain {
                            args["database_passphrase_secret"] = json!(b.second.text);
                            args["recovery_secret"] = json!(b.recovery.text);
                        }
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
                    .py(tk.r(0.875))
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
                .py(tk.r(0.875))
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
            if let Some(id) = &b.point {
                g = g.row(
                    srow(app, tk, point_time(id), desc(tk, point_warning(id)), vec![])
                        .key("set-point-preview-info"),
                );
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
            if p["unavailable_secrets"].as_bool() == Some(true) {
                g = g.row(para(
                    tk,
                    t("settings:backup.secretWarning"),
                    super::controls::amber_soft(tk),
                ));
            }
            let needs_confirmation = p["requires_protection_confirmation"] == true;
            if needs_confirmation {
                let keyed = p["incoming_protection"] == "security_key";
                let title = t(if keyed {
                    "settings:backup.restoreKeys"
                } else {
                    "settings:backup.removeKeys"
                });
                let warning = t(if keyed {
                    "settings:backup.restoreKeysWarning"
                } else {
                    "settings:backup.removeKeysWarning"
                });
                let ack = crate::ui::checkbox(
                    tk,
                    "set-backup-protection",
                    b.confirm_protection,
                    !busy,
                    title.clone(),
                )
                .press_if(!busy, |a| {
                    let b = &mut a.settings.backup;
                    b.confirm_protection = !b.confirm_protection;
                });
                g = g.row(srow(
                    app,
                    tk,
                    title,
                    Some(
                        text(warning)
                            .font(tk.tsm(400.0))
                            .color(super::controls::amber_soft(tk))
                            .wrap(),
                    ),
                    vec![ack],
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
            let ok = !busy
                && b.confirm.text == "RESTORE"
                && (!needs_confirmation || b.confirm_protection);
            g = g.row(
                row()
                    .w_full()
                    .py(tk.r(0.875))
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
                                json!({"token": tok, "confirm": a.settings.backup.confirm.text, "confirm_protection":a.settings.backup.confirm_protection});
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
            .py(tk.r(0.875))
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
    fn a_new_restore_preview_requires_fresh_confirmation() {
        let mut app = quiet_app();
        app.settings.backup.confirm = TextEdit::new("RESTORE");
        app.settings.backup.confirm_protection = true;
        let reply = Reply {
            kind: "ui.backup.preview".into(),
            data: json!({"token":"new","requires_protection_confirmation":true}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        on_reply(&mut app, "settings.backup_preview", &reply);
        assert!(app.settings.backup.confirm.text.is_empty());
        assert!(!app.settings.backup.confirm_protection);
    }

    #[test]
    fn restored_encryption_replaces_the_old_books_lock_state() {
        for (encrypted, keyed) in [(true, true), (true, false), (false, false)] {
            let mut app = quiet_app();
            app.locked = false;
            app.encrypted = !encrypted;
            app.daemon_auth_required = false;
            app.onboarding.identity = Some(Default::default());
            let reply = Reply {
                kind: "ui.backup.apply".into(),
                data: json!({"database_encrypted": encrypted, "security_key": keyed}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            };
            on_reply(&mut app, "settings.backup_apply", &reply);
            assert!(app.locked);
            assert_eq!(app.passphrase_required(), encrypted);
            assert_eq!(app.lock.security_key, keyed);
        }
    }

    #[test]
    fn plain_points_label_the_risk_and_skip_the_password_form() {
        let id = "1700000000000-00000000000000000000000000000000-plain-upgrade";
        let mut app = quiet_app();
        app.onboarding.identity = Some(Default::default());
        app.locked = false;
        review_point(&mut app, id);
        assert!(point_time(id).contains("Unencrypted"));
        assert!(!point_warning(id).contains("password"));
        assert_eq!(app.settings.backup.point.as_deref(), Some(id));
        assert!(app.settings.backup.preview.is_none());
        assert!(app.settings.backup.confirm.text.is_empty());
    }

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
