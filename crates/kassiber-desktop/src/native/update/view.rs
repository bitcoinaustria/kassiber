//! Download progress belongs to the clicked transfer, even when automatic
//! update checks are off. Hiding the dialog leaves it in the sidebar.
use super::transfer::{self, Phase, Transfer};
use super::{Dialog, app_icon, changes, close_dialog};
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{
    button::{Size, Variant, button},
    ic, outline_button, primary_button, progress_ring,
};
use kassiber_paths::desktop_package::{self, APP_IMAGE, DEB, DMG, EXE, MSI, RPM};
use rune::{El, Tx, col, row, text};
use std::path::Path;

pub(super) fn note(tk: &Tk, label: String) -> El {
    text(label)
        .font(tk.tsm(400.0))
        .color(tk.muted_fg)
        .wrap_anywhere()
        .w_full()
}

fn package_name(name: &str) -> String {
    t(match name {
        DEB => "chrome:shell.transfer.deb",
        RPM => "chrome:shell.transfer.rpm",
        EXE => "chrome:shell.transfer.exe",
        MSI => "chrome:shell.transfer.msi",
        DMG => "chrome:shell.transfer.dmg",
        _ => "chrome:shell.transfer.portable",
    })
}

pub(super) fn choose(app: &mut App, name: Option<&'static str>) {
    if let Some(Dialog::Available { package, .. }) = &mut app.native.update.dialog {
        *package = name;
    }
}

fn link(tk: &Tk, key: &str, label: &str) -> El {
    button(tk, key, Variant::Link, Size::Xs, None, &t(label), true)
}

pub(super) fn github(tk: &Tk, url: &str) -> El {
    let url = url.to_owned();
    link(tk, "native-update-open", "chrome:shell.transfer.release").on_press(
        move |_: &mut App, tx: &mut Tx| {
            let _ = tx.open_url(&url);
        },
    )
}

/// A quiet line about the release: a glyph and one short sentence.
fn fact(tk: &Tk, icon: &'static rune::Icon, label: String) -> El {
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .child(ic(icon, tk.r(1.0), tk.muted_fg).a11y_hidden())
        .child(note(tk, label).grow(1.0).min_w(0.0))
}

pub(super) fn offer(app: &App, tk: &Tk, card: El, dialog: &Dialog) -> El {
    let Dialog::Available {
        current,
        latest,
        url,
        package,
        changelog,
        warning,
        reading,
        ..
    } = dialog
    else {
        unreachable!()
    };
    if *reading {
        return changes::render(app, tk, card, latest, url, changelog);
    }
    let package = *package;
    let title = t("chrome:shell.version.availableTitle");
    let mut versions = row().w_full().center_y().gap(tk.r(0.5)).child(
        text(format!("v{current} → v{latest}"))
            .font(tk.txs(400.0).mono())
            .color(tk.muted_fg)
            .wrap_anywhere()
            .grow(1.0)
            .min_w(0.0),
    );
    if !changelog.is_empty() {
        versions = versions.child(
            button(
                tk,
                "update-notes",
                Variant::Outline,
                Size::Xs,
                None,
                &t("chrome:shell.changes.open"),
                true,
            )
            .on_press(|a: &mut App| changes::read_changes(a, true)),
        );
    }
    let mut card = card
        .w(tk.r(30.0))
        .role("dialog")
        .label(title.clone())
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.875))
                .child(app_icon(app, tk, tk.r(3.5)))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(tk.r(0.25))
                        .child(text(title).font(tk.tlg(600.0)).color(tk.fg).wrap().w_full())
                        .child(versions),
                ),
        );
    // Grey: the release is signed, but no file is here yet. Green is for a checked download.
    let mut facts = col().w_full().gap(tk.r(0.5)).child(
        fact(tk, &I::SHIELD_CHECK, t("chrome:shell.version.signed"))
            .help(t("chrome:shell.version.signedHelp"))
            // Without an excerpt to open here, the full notes stay one press away.
            .children(changelog.is_empty().then(|| github(tk, url))),
    );
    match warning {
        Some(super::UpgradeWarning::Backup) => {
            let mut message = t("chrome:shell.version.backup");
            // Say so only when the open project is known to be unencrypted.
            if app
                .read("status")
                .is_some_and(|s| s["database_encrypted"] == false)
            {
                message = format!("{message} {}", t("chrome:shell.version.backupPlain"));
            }
            facts = facts.child(fact(tk, &I::HISTORY, message).key("update-warning"));
        }
        Some(warning) => {
            let message = match warning {
                super::UpgradeWarning::Notice(text) => text.clone(),
                _ => t("chrome:shell.version.notesUnavailable"),
            };
            facts = facts.child(
                row()
                    .key("update-warning")
                    .w_full()
                    .center_y()
                    .gap(tk.r(0.5))
                    .child(
                        ic(
                            &I::SHIELD_ALERT,
                            tk.r(1.0),
                            crate::custody::kit::amber_icon(tk),
                        )
                        .a11y_hidden(),
                    )
                    .child(
                        text(message)
                            .font(tk.tsm(500.0))
                            .color(tk.fg)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap_anywhere(),
                    ),
            );
        }
        None => {}
    }
    card = card.child(facts);
    let choices: &[&'static str] = if cfg!(target_os = "linux") {
        &[DEB, RPM, APP_IMAGE]
    } else {
        desktop_package::installers()
    };
    if let Some(file) = package {
        let mut line = row().w_full().center_y().gap(tk.r(0.5)).child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(tk.r(0.25))
                .child(
                    text(package_name(file))
                        .font(tk.tsm(600.0))
                        .color(tk.fg)
                        .wrap()
                        .w_full(),
                )
                .child(
                    text(file)
                        .font(tk.txs(400.0).mono())
                        .color(tk.muted_fg)
                        .wrap_anywhere()
                        .w_full(),
                ),
        );
        if choices.len() > 1 {
            line = line.child(
                link(tk, "update-change", "chrome:shell.transfer.change")
                    .on_press(|a: &mut App| choose(a, None)),
            );
        }
        card = card.child(line.key("update-selection"));
    } else if desktop_package::installers().is_empty() {
        card = card.child(note(tk, t("chrome:shell.transfer.unsupported")));
    } else {
        let mut select = col()
            .gap(tk.r(0.5))
            .w_full()
            .child(note(tk, t("chrome:shell.transfer.choose")));
        for &file in choices {
            select = select.child(
                outline_button(
                    tk,
                    &format!("update-pick-{file}"),
                    None,
                    &package_name(file),
                )
                .on_press(move |a: &mut App| choose(a, Some(file))),
            );
        }
        card = card.child(select.key("update-choices"))
    }
    let mut footer = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .child(
            link(
                tk,
                "native-update-verify",
                "chrome:shell.version.checkDownload",
            )
            .on_press(|app: &mut App| {
                close_dialog(app);
                super::super::verify::open(app);
            }),
        )
        .child(row().grow(1.0))
        .child(
            outline_button(
                tk,
                "native-update-close",
                None,
                &t("chrome:shell.version.notNow"),
            )
            .on_press(close_dialog),
        );
    if package.is_some() {
        footer = footer.child(
            primary_button(
                tk,
                "native-update-download",
                Some(&I::DOWNLOAD),
                &t("chrome:shell.version.download"),
            )
            .on_press(transfer::start),
        );
    }
    card.child(footer.key("update-actions"))
}

fn fraction(phase: &Phase) -> Option<f64> {
    match phase {
        Phase::Receiving {
            received,
            total: Some(n),
            ..
        } => Some(*received as f64 / *n as f64),
        Phase::Verifying | Phase::Ready(..) => Some(1.0),
        _ => None,
    }
}

fn title(phase: &Phase) -> String {
    let key = match phase {
        Phase::Connecting => "chrome:shell.transfer.connecting",
        Phase::Receiving { .. } => "chrome:shell.transfer.downloading",
        Phase::Verifying => "chrome:shell.transfer.verifying",
        Phase::Ready(..) => "chrome:shell.transfer.ready",
        Phase::Failed(_) => "chrome:shell.transfer.failed",
    };
    if let Phase::Receiving { .. } = phase
        && let Some(n) = fraction(phase)
    {
        format!(
            "{} · {}",
            t(key),
            crate::overview::percent((n * 100.0).floor(), 0)
        )
    } else {
        t(key)
    }
}

fn indicator(tk: &Tk, phase: &Phase, size: f32) -> El {
    match phase {
        Phase::Ready(..) => ic(
            &I::SHIELD_CHECK,
            size,
            crate::custody::kit::emerald_icon(tk),
        )
        .a11y_hidden(),
        Phase::Failed(_) => ic(&I::CIRCLE_ALERT, size, tk.destructive).a11y_hidden(),
        _ => progress_ring(tk, size, fraction(phase), tk.fg),
    }
}

pub(super) fn pill(tk: &Tk, transfer: &Transfer, folded: bool) -> El {
    let label = title(&transfer.phase);
    let h = tk.r(if folded { 2.0 } else { 1.75 });
    let dismissible = !folded && matches!(transfer.phase, Phase::Ready(..));
    let base = row().key("sh-transfer").h(h).center_y();
    let base = if folded {
        base.w(h).center()
    } else {
        let base = base.px(tk.r(0.625)).gap(tk.r(0.5));
        if dismissible {
            base.grow(1.0).min_w(0.0)
        } else {
            base.w_full()
        }
    };
    let variant = if dismissible {
        Variant::Ghost
    } else {
        Variant::Outline
    };
    let main = crate::ui::button::sized_surface(tk, base, variant, h)
        .role("button")
        .label(label.clone())
        .help(label.clone())
        .focusable(true)
        .child(indicator(tk, &transfer.phase, tk.r(1.0)))
        .children((!folded).then(|| text(label).font(tk.txs(500.0)).color(tk.fg).truncate()))
        .on_press(|a: &mut App| a.native.update.dialog = Some(Dialog::Transfer));
    if dismissible {
        super::dismissible_pill(tk, main, h)
    } else {
        main
    }
}

fn dismiss(app: &mut App) {
    app.native.update.transfer = None;
    close_dialog(app);
}

pub(super) fn back_to_offer(app: &mut App) {
    if let Some(job) = app.native.update.transfer.take() {
        app.native.update.dialog = Some(job.offer);
    }
}

fn amount(n: u64) -> String {
    crate::format::decimal_input(&format!("{:.1}", n as f64 / 1_000_000.0))
}

pub(super) fn progress(tk: &Tk, card: El, transfer: &Transfer) -> El {
    let phase = &transfer.phase;
    let label = title(phase);
    let Dialog::Available { latest, .. } = &transfer.offer else {
        unreachable!()
    };
    let mut card = card
        .w(tk.r(30.0))
        .role("dialog")
        .label(label.clone())
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.875))
                .child(indicator(tk, phase, tk.r(2.0)))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(tk.r(0.25))
                        .child(text(label).font(tk.tlg(600.0)).color(tk.fg).wrap().w_full())
                        .child(
                            text(format!("v{latest} · {}", transfer.package))
                                .font(tk.txs(400.0).mono())
                                .color(tk.muted_fg)
                                .wrap_anywhere()
                                .w_full(),
                        ),
                ),
        );
    let mut footer = row().w_full().gap(tk.r(0.5)).center_y().justify_end();
    match phase {
        Phase::Ready(file, _) => {
            let portable = transfer.package == APP_IMAGE;
            let (body, action) = if portable {
                (
                    "chrome:shell.transfer.folder",
                    "chrome:shell.verify.showFolder",
                )
            } else if cfg!(target_os = "linux") {
                (
                    "chrome:shell.verify.installConfirmBodyLinux",
                    "chrome:shell.verify.installConfirmLinux",
                )
            } else {
                (
                    "chrome:shell.verify.installConfirmBody",
                    "chrome:shell.verify.installConfirm",
                )
            };
            let folder = file.parent().map(Path::to_owned);
            card = card.child(note(tk, t(body)));
            footer = footer
                .child(
                    link(tk, "transfer-details", "chrome:shell.transfer.details")
                        .on_press(|a: &mut App| transfer::details(a, false)),
                )
                .child(row().grow(1.0))
                .child(
                    outline_button(
                        tk,
                        "transfer-later",
                        None,
                        &t("chrome:shell.transfer.later"),
                    )
                    .on_press(close_dialog),
                )
                .child(
                    primary_button(tk, "transfer-install", None, &t(action)).on_press(
                        move |a: &mut App| {
                            if portable {
                                if !crate::persist::file::tooling_run()
                                    && let Some(folder) = &folder
                                {
                                    crate::txdetail::open_external(folder);
                                }
                            } else {
                                transfer::details(a, true)
                            }
                        },
                    ),
                );
        }
        Phase::Failed(reason) => {
            card = card.child(note(tk, t(reason)));
            footer = footer
                .child(
                    outline_button(tk, "transfer-close", None, &t("chrome:shell.verify.close"))
                        .on_press(dismiss),
                )
                .child(if transfer::retryable(reason) {
                    primary_button(
                        tk,
                        "transfer-retry",
                        None,
                        &t("chrome:shell.transfer.retry"),
                    )
                    .on_press(|a: &mut App| {
                        back_to_offer(a);
                        transfer::start(a);
                    })
                } else {
                    primary_button(tk, "transfer-back", None, &t("chrome:shell.changes.back"))
                        .on_press(back_to_offer)
                });
        }
        _ => {
            if let Phase::Receiving {
                received,
                total,
                rate,
            } = phase
            {
                let mut status = if let Some(n) = total {
                    tr(
                        "chrome:shell.transfer.bytes",
                        &[("done", &amount(*received)), ("total", &amount(*n))],
                    )
                } else {
                    tr(
                        "chrome:shell.transfer.received",
                        &[("done", &amount(*received))],
                    )
                };
                if *rate > 0.0 {
                    status.push_str(&tr(
                        "chrome:shell.transfer.rate",
                        &[("speed", &amount(*rate as u64))],
                    ));
                    if let Some(n) = total
                        && n > received
                    {
                        let seconds = ((*n - *received) as f64 / *rate).ceil() as u64;
                        status.push_str(&tr(
                            "chrome:shell.transfer.remaining",
                            &[("time", &format!("{}:{:02}", seconds / 60, seconds % 60))],
                        ));
                    }
                }
                card = card.child(note(tk, status));
            }
            card = card.child(note(tk, t("chrome:shell.transfer.working")));
            footer = footer
                .child(
                    outline_button(
                        tk,
                        "transfer-cancel",
                        None,
                        &t("chrome:shell.verify.cancel"),
                    )
                    .on_press(back_to_offer),
                )
                .child(
                    outline_button(tk, "transfer-hide", None, &t("chrome:shell.transfer.hide"))
                        .on_press(close_dialog),
                );
        }
    }
    card.child(footer)
}
