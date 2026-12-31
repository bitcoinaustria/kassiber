//! Lock & encryption (SecuritySettingsPanel.tsx): database encryption status and Lock now, the
//! passphrase change, app-lock policy, Touch ID.
//!
//! Touch ID (`crate::secrets`): its status is read when Settings opens on encrypted books on a
//! Mac (a local Keychain lookup, no prompt); Refresh reads it again, Set up opens the
//! enrollment page, Forget removes the saved passphrase. Off a Mac, or on unencrypted books, the
//! row says why Touch ID is unavailable and offers no button.

use rune::{El, col, text};

use super::controls::{PressIf, amber, desc, emerald, group, opt, select, srow, srow_a, switch};
use crate::app::App;
use crate::i18n::{t, tc};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};

const IDLE: [u32; 5] = [1, 5, 15, 30, 60];

/// `status.database_encrypted` (the identity's encryption flag in the web).
pub fn encrypted(app: &App) -> bool {
    app.read("status")
        .is_some_and(|s| s["database_encrypted"].as_bool() == Some(true))
}

/// Touch ID needs the desktop's Keychain commands (`canUseTouchIdPassphraseUnlock`): a Mac.
pub fn touch_id_supported() -> bool {
    crate::secrets::touch_id_supported()
}

pub fn protected(app: &App) -> bool {
    app.read("status")
        .is_some_and(|s| s["security_key"] == true)
}

pub(super) fn has_backup(app: &App) -> bool {
    protected(app) && app.read("status").is_some_and(|s| s["backup_key"] == true)
}

pub fn view(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let p = &app.settings.prefs;
    let enc = encrypted(app);
    let lock_now = button(
        tk,
        "set-lock-now",
        Variant::Outline,
        Size::Sm,
        None,
        &t("settings:security.lockNow"),
        true,
    )
    .on_press(|a: &mut App| {
        super::close(a);
        crate::shell::overlays::lock(a);
    });
    let encryption = group()
        .anchor("databaseEncryption")
        .title(t("settings:security.encryptionHeading"))
        .action(lock_now)
        .row(srow(
            app,
            tk,
            t("settings:security.encryptionStatus"),
            desc(
                tk,
                t(if enc {
                    "settings:security.encryptedDetail"
                } else {
                    "settings:security.notEncryptedDetail"
                }),
            ),
            vec![
                text(t(if enc {
                    "settings:security.encrypted"
                } else {
                    "settings:security.notEncrypted"
                }))
                .font(tk.tsm(400.0))
                .color(if enc { emerald(tk) } else { amber(tk) }),
            ],
        ))
        .row(srow_a(
            app,
            tk,
            t("settings:security.passphraseLabel"),
            desc(
                tk,
                t(if enc {
                    "settings:security.passphraseDescription"
                } else {
                    "settings:security.passphraseNeedsEncryption"
                }),
            ),
            // Without encryption there is no passphrase to change: the line says so, no
            // disabled button.
            if enc {
                vec![
                    button(
                        tk,
                        "set-change-pass",
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &t("settings:security.changePassphrase"),
                        true,
                    )
                    .on_press(super::dialogs::open_change_passphrase),
                ]
            } else {
                vec![]
            },
            Some("passphrase"),
        ));
    let keyed = protected(app);
    let encryption = if enc {
        let pair = has_backup(app);
        let actions = vec![
            button(
                tk,
                "set-security-key",
                Variant::Outline,
                Size::Sm,
                None,
                &t(if keyed {
                    "settings:fido.manage"
                } else {
                    "settings:security.setUp"
                }),
                true,
            )
            .on_press(super::fido::open),
        ];
        encryption.row(srow(
            app,
            tk,
            t(if pair {
                "settings:fido.pairTitle"
            } else {
                "settings:fido.title"
            }),
            desc(
                tk,
                t(if pair {
                    "settings:fido.pairOn"
                } else if keyed {
                    "settings:fido.on"
                } else {
                    "settings:fido.off"
                }),
            ),
            actions,
        ))
    } else {
        encryption
    };
    let mut lock = group()
        .title(t("settings:security.appLockHeading"))
        .row(srow_a(
            app,
            tk,
            t("settings:security.autoLockLabel"),
            desc(tk, t("settings:security.autoLockDescription")),
            vec![switch(
                tk,
                "set-auto-lock",
                p.auto_lock,
                &t("settings:security.autoLockLabel"),
                true,
                |a, v| a.settings.prefs.auto_lock = v,
            )],
            Some("autoLock"),
        ));
    if p.auto_lock {
        let mut mins: Vec<u32> = IDLE.to_vec();
        if !mins.contains(&p.idle_minutes) {
            mins.push(p.idle_minutes);
            mins.sort();
        }
        let sel = select(
            app,
            tk,
            layer,
            "set-lock-after",
            &t("settings:security.lockAfter"),
            &p.idle_minutes.to_string(),
            mins.iter()
                .map(|m| {
                    opt(
                        m.to_string(),
                        tc("settings:security.minutes", *m as usize, &[]),
                    )
                })
                .collect(),
            true,
            None,
            |a, v| {
                if let Ok(m) = v.parse() {
                    a.settings.prefs.idle_minutes = m;
                }
            },
        );
        lock = lock.row(srow(
            app,
            tk,
            t("settings:security.lockAfter"),
            None,
            vec![sel],
        ));
    }
    lock = lock
        .row(srow_a(
            app,
            tk,
            t("settings:security.requireOnLaunchLabel"),
            desc(
                tk,
                t(if enc {
                    "settings:security.requireOnLaunchEncrypted"
                } else {
                    "settings:security.requireOnLaunchPlaintext"
                }),
            ),
            vec![switch(
                tk,
                "set-require-launch",
                enc || p.require_on_launch,
                &t("settings:security.requireOnLaunchLabel"),
                !enc,
                |a, v| a.settings.prefs.require_on_launch = v,
            )],
            Some("lockOnLaunch"),
        ))
        .row(srow_a(
            app,
            tk,
            t("settings:security.lockOnCloseLabel"),
            None,
            vec![switch(
                tk,
                "set-lock-close",
                p.lock_on_close,
                &t("settings:security.lockOnCloseLabel"),
                true,
                |a, v| a.settings.prefs.lock_on_close = v,
            )],
            Some("lockOnClose"),
        ))
        .row(srow_a(
            app,
            tk,
            t("settings:security.lockOnSleepLabel"),
            if cfg!(target_os = "linux") {
                desc(tk, t("settings:security.lockOnSleepLinux"))
            } else {
                None
            },
            vec![switch(
                tk,
                "set-lock-sleep",
                p.lock_on_sleep,
                &t("settings:security.lockOnSleepLabel"),
                enc,
                |a, v| a.settings.prefs.lock_on_sleep = v,
            )],
            Some("lockOnSleep"),
        ));
    let supported = touch_id_supported();
    let actionable = enc && supported && !keyed;
    let st = app.secrets.status.as_ref();
    let configured = st.is_some_and(|s| s.configured);
    let held = st.is_some_and(|s| s.held);
    let stale = st.is_some_and(|s| s.stale);
    let available = st.is_some_and(|s| s.available);
    let reason = st
        .and_then(|s| s.reason.as_ref())
        .map(|r| r.text())
        .unwrap_or_default();
    let pending = app.secrets.status_pending;
    // Touch ID belongs to the open book: what is saved for it, or what stands in the way, the
    // blocker first.
    let detail = if keyed {
        t("settings:fido.biometric")
    } else if !enc {
        t("settings:security.biometricNeedsEncryption")
    } else if !supported {
        t(if crate::secrets::touch_id_signed_only() {
            "settings:security.biometricSignedOnly"
        } else {
            "settings:security.biometricAvailableMacos"
        })
    } else if !available && held {
        crate::i18n::tr(
            "settings:security.biometricSavedUnavailable",
            &[("reason", &reason)],
        )
    } else if !available && st.is_some() {
        crate::i18n::tr(
            "settings:security.biometricUnavailable",
            &[("reason", &reason)],
        )
    } else if stale && held {
        // A passphrase change arms the guard for every book; it means something only where a
        // passphrase was saved.
        t("settings:security.biometricStale")
    } else if configured {
        t("settings:security.biometricSavedProtected")
    } else if !reason.is_empty() {
        crate::i18n::tr(
            "settings:security.biometricNotSetUpReason",
            &[("reason", &reason)],
        )
    } else {
        t("settings:security.biometricVerifyHint")
    };
    // One action: save again a passphrase that went stale, Forget what is saved (the sensor
    // need not work for that), or Set up where Touch ID can be used. Nothing for a signed
    // build's item this build cannot touch. No standing "On": the description says it.
    let set_up = || {
        button(
            tk,
            "set-touchid-setup",
            Variant::Outline,
            Size::Sm,
            None,
            &t("settings:security.setUp"),
            true,
        )
        .on_press(super::dialogs::open_touch_id)
    };
    let action = if !actionable || pending {
        None
    } else if stale && available {
        Some(set_up())
    } else if held {
        Some(
            button(
                tk,
                "set-touchid-forget",
                Variant::Outline,
                Size::Sm,
                None,
                &t("settings:security.forget"),
                true,
            )
            .on_press(crate::secrets::settings_forget),
        )
    } else if available {
        Some(set_up())
    } else {
        None
    };
    let forget_busy = app.settings.is_busy("settings.forget_cli");
    // One action per row; "Checking…" only while the Keychain is read. Re-reading it and the
    // cleanup of every saved unlock method sit behind Advanced. Where Touch ID cannot be used
    // (no encryption, not a Mac, no sensor) the line says why; no disabled button.
    let mut controls = vec![];
    if actionable && pending {
        controls.push(
            text(t("settings:security.biometricChecking"))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg),
        );
    }
    controls.extend(action);
    let bio = group()
        .anchor("biometricUnlock")
        .title(t("settings:security.biometricHeading"))
        .row(srow(
            app,
            tk,
            t("settings:security.biometricLabel"),
            desc(tk, detail),
            controls,
        ));
    let mut more = group();
    if actionable {
        let label = t("settings:security.biometricRecheckLabel");
        more = more.row(srow(
            app,
            tk,
            label.clone(),
            None,
            vec![
                crate::ui::icon_button(
                    tk,
                    "set-touchid-refresh",
                    &crate::icons::REFRESH_CW,
                    &label,
                )
                .on_press(crate::secrets::settings_refresh),
            ],
        ));
    }
    let more = more.row(srow(
        app,
        tk,
        t("settings:security.savedUnlockLabel"),
        desc(tk, t("settings:security.forgetAllDescription")),
        vec![
            button(
                tk,
                "set-forget-all",
                Variant::Outline,
                Size::Sm,
                None,
                &t("settings:security.forgetAll"),
                !forget_busy,
            )
            .press_if(!forget_busy, |a| {
                super::dialogs::confirm(
                    a,
                    super::controls::Ask::t("settings:touchId.forgetAllConfirm"),
                    super::dialogs::Confirmed::ForgetAllUnlock,
                )
            }),
        ],
    ));
    col()
        .w_full()
        .gap(tk.r(1.5))
        .child(encryption.build(app, tk))
        .child(lock.build(app, tk))
        .child(bio.build(app, tk))
        .child(super::controls::advanced(
            app,
            tk,
            "set-adv-security",
            vec![more.build(app, tk)],
        ))
}
