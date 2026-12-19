//! The wallet's attention items, in the web's order: backend required, the sync error, the
//! balance reconciliation (only when the books and the chain differ) and the review / unpriced
//! attention line. All but the reconciliation are rows of the page's Status card.

use rune::{Color, El, col, el, row, text};
use serde_json::Value;

use super::ui::{self, amber, h, red};
use super::{btc, s};
use crate::app::App;
use crate::i18n::{t, tc};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::{ic, sensitive};
use crate::wallets::conn::Conn;

/// `buildBalanceReconciliation`: (available, imported sat, utxo sat).
pub fn reconciliation(balance_btc: f64, inv: Option<&Value>) -> Option<(i64, i64)> {
    let inv = inv?;
    if inv
        .get("support")
        .and_then(|s| s.get("supported"))
        .and_then(Value::as_bool)
        == Some(false)
    {
        return None;
    }
    let imported = (balance_btc * 1e8).round() as i64;
    let utxo: i64 = inv
        .get("totals")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|t| {
                    matches!(
                        s(t, "asset").unwrap_or("").to_uppercase().as_str(),
                        "BTC" | "LBTC" | "L-BTC"
                    )
                })
                .map(|t| t.get("amount_sat").and_then(Value::as_f64).unwrap_or(0.0) as i64)
                .sum()
        })
        .unwrap_or(0);
    Some((imported, utxo))
}

fn counts(app: &App) -> (f64, f64, f64) {
    // The review queue count the Transactions page links to, and the unpriced count.
    let summary = app
        .wallets
        .detail
        .dash
        .ready()
        .and_then(|d| d.get("summary"));
    let n = |k: &str| {
        summary
            .and_then(|s| s.get(k))
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    };
    // Pending (no confirmation time yet) is not a review item and blocks no report: it gets its
    // own quiet row instead of counting as "needs review".
    let waiting = n("awaitingConfirmation").min(n("review"));
    let review = n("review") - waiting + n("failed");
    let pending = n("pending") + waiting;
    let missing: f64 = ["incoming", "outgoing", "transfers", "swaps"]
        .iter()
        .map(|k| {
            summary
                .and_then(|s| s.get(*k))
                .and_then(|x| x.get("missingPrice"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
        })
        .sum();

    (review, missing, pending)
}

fn mismatch(app: &App, c: &Conn) -> Option<(i64, i64)> {
    reconciliation(c.balance, app.wallets.detail.utxos.ready())
        .filter(|(book, chain)| book.abs_diff(*chain) > 1)
}

/// Only project local results for the wallet currently being inspected.
/// No labels, amounts, error text or new reads in the notification center.
pub(crate) fn wallet_issues(app: &App) -> Vec<String> {
    let mut issues = Vec::new();
    if !super::signers::visible(app) || crate::wallets::focused(app) {
        return issues;
    }
    let Some(c) = super::current(app).filter(super::overview::active) else {
        return issues;
    };
    if app.wallets.detail.sync_error.is_some()
        && !app
            .read("ui.freshness.status")
            .and_then(|v| v["sources"].as_array())
            .is_some_and(|sources| {
                sources
                    .iter()
                    .any(|s| s["source_label"] == c.label && s["status"] == "failed")
            })
    {
        issues.push(t("connections:detail.sync.failedFallback"));
    }
    if mismatch(app, &c).is_some() && !crate::wallets::checks::differs(app, &c.id) {
        issues.push(t("connections:workspace.balanceGap"));
    }
    let (review, missing, _) = counts(app);
    if review > 0. && !app.badges.as_ref().is_some_and(|b| b.total() > 0.) {
        issues.push(tc(
            "connections:detail.attention.review",
            review as usize,
            &[],
        ));
    }
    if missing > 0. {
        issues.push(tc(
            "connections:detail.attention.prices",
            missing as usize,
            &[],
        ));
    }
    issues
}

pub(super) fn balance_hint(app: &App, c: &Conn) -> Option<String> {
    let d = &app.wallets.detail;
    if d.wallet != c.id || d.generation != app.book_generation || !super::overview::active(c) {
        return None;
    }
    if mismatch(app, c).is_some() {
        return Some(t("connections:workspace.balanceGap"));
    }
    let card = &app.wallets.checks.card;
    if card.wallet != c.id || card.generation != app.book_generation {
        return None;
    }
    let rows = crate::wallets::checks::attention_rows(card);
    if rows.is_empty() {
        return None;
    }
    Some(t(if rows.iter().any(|r| r["status"] == "differs") {
        "connections:balanceChecks.notice.differsTitle"
    } else {
        "connections:balanceChecks.notice.waitsTitle"
    }))
}

/// The wallet's attention items, split by where the page shows them: `rows` go into the Status
/// card (no backend, the sync error, the review / unpriced line), `cards` stand on their own
/// (the reconciliation's figures).
pub struct Notices {
    /// No backend: the Status card offers Add backend instead of Sync now.
    pub backend_missing: bool,
    pub sync_rows: Vec<El>,
    pub attention_rows: Vec<El>,
    pub pending: Option<String>,
    pub cards: Vec<El>,
}

/// `retired`: an archived wallet Refresh all skips (it has synced) is not asked for a backend
/// (the title flag explains the archive state).
pub fn all(app: &App, tk: &Tk, c: &Conn, retired: bool, width: f32) -> Notices {
    let mut out = Notices {
        backend_missing: super::backend_required(app, c),
        sync_rows: vec![],
        attention_rows: vec![],
        pending: None,
        cards: vec![],
    };
    let hide = app.prefs.hide_sensitive();
    if out.backend_missing && !retired {
        let (_, _, ink) = amber(tk);
        let route = if super::wallet_chain(app, c) == "liquid" {
            "/settings/liquid"
        } else {
            "/settings/bitcoin"
        };
        out.sync_rows.push(ui::status_row(
            tk,
            "wd-status-backend",
            &I::WIFI_OFF,
            ink,
            text(t("connections:detail.sync.backendRequiredTitle"))
                .font(tk.tsm(500.0))
                .color(ink),
            vec![ui::status_detail(
                tk,
                t("connections:detail.sync.backendRequiredBody"),
                tk.muted_fg,
            )],
            vec![
                button(
                    tk,
                    "wd-add-backend",
                    Variant::Outline,
                    Size::Xs,
                    Some(&I::PLUS),
                    &t("connections:detail.sync.addBackend"),
                    true,
                )
                .role("link")
                .on_press(move |a: &mut App| a.navigate(route)),
            ],
        ));
    }
    if let Some(msg) = &app.wallets.detail.sync_error {
        let (_, _, ink) = red(tk);
        // "Check certificate…" beside an error an untrusted or changed certificate caused.
        let backend = super::wallet_detail(app, c).and_then(|w| w.get("backend"));
        let named = backend.and_then(|b| s(b, "name").zip(Some(s(b, "kind").unwrap_or(""))));
        let offer = crate::settings::certtrust::offer(
            tk,
            &super::CERT_HOST,
            app.wallets.detail.cert_problem,
            named,
        );
        out.sync_rows.push(
            ui::status_row(
                tk,
                "wd-status-sync-error",
                &I::TRIANGLE_ALERT,
                ink,
                text(msg.clone())
                    .font(tk.tsm(400.0))
                    .color(ink)
                    .wrap()
                    .w_full(),
                offer.into_iter().collect(),
                vec![],
            )
            .role("status"),
        );
    }
    if let Some((imported, utxo)) = mismatch(app, c) {
        out.cards.push(reconcile_card(
            tk,
            imported,
            utxo,
            hide,
            width,
            app.wallets.detail.tab == super::Tab::Addresses,
        ));
    }
    let (review, missing, pending) = counts(app);
    if review > 0.0 || missing > 0.0 {
        let (_, _, ink) = amber(tk);
        let mut parts = vec![];
        if review > 0.0 {
            parts.push(tc(
                "connections:detail.attention.review",
                review as usize,
                &[],
            ));
        }
        if missing > 0.0 {
            parts.push(tc(
                "connections:detail.attention.prices",
                missing as usize,
                &[],
            ));
        }
        let label = c.label.clone();
        let mut actions = vec![];
        let small = |key: &str, l: String, quick: &'static str, label: String| {
            // Plain row actions: the row's amber stays on its icon and text, not the buttons.
            button(tk, key, Variant::Outline, Size::Xs, None, &l, true)
                .role("link")
                .on_press(move |a: &mut App| {
                    a.navigate(&format!(
                        "/transactions?wallet={}&quick={quick}",
                        enc(&label)
                    ))
                })
        };
        if review > 0.0 {
            actions.push(small(
                "wd-open-review",
                t("connections:detail.attention.openReview"),
                "review_queue",
                label.clone(),
            ));
        }
        if missing > 0.0 {
            actions.push(small(
                "wd-open-prices",
                t("connections:detail.attention.openPrices"),
                "missing_price",
                label.clone(),
            ));
        }
        out.attention_rows.push(
            ui::status_row(
                tk,
                "wd-status-attention",
                &I::TRIANGLE_ALERT,
                ink,
                text(parts.join(" · "))
                    .font(tk.tsm(400.0))
                    .color(ink)
                    .wrap(),
                vec![],
                actions,
            )
            .role("status"),
        );
    }
    if pending > 0.0 {
        out.pending = Some(tc(
            "connections:detail.attention.pending",
            pending as usize,
            &[],
        ));
    }
    out
}

pub(super) fn pending_row(tk: &Tk, label: String) -> El {
    ui::status_row(
        tk,
        "wd-status-pending",
        &I::CLOCK,
        tk.muted_fg,
        text(label).font(tk.tsm(400.0)).color(tk.fg).wrap(),
        vec![],
        vec![],
    )
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|c| match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (c as char).to_string()
            }
            _ => format!("%{c:02X}"),
        })
        .collect()
}

/// The reconciliation card (`Card border-amber-300 py-3`): the on-chain inventory ≠ the books,
/// and the signed gap with its likely cause.
fn reconcile_card(tk: &Tk, imported: i64, utxo: i64, hide: bool, width: f32, expanded: bool) -> El {
    let delta = imported - utxo;
    let narrow = width < tk.r(45.);
    let warn_ink = if tk.dark { h("#fbbf24") } else { h("#d97706") };
    let figure = |title: &str, sat: i64, sub: &str| {
        col()
            .child(
                text(title.to_uppercase())
                    .font(tk.t2xs(500.0).tracking(0.25))
                    .color(tk.muted_fg),
            )
            .child(sensitive(
                btc(sat as f64 / 1e8, 8, false),
                tk.tbase(600.0).mono().features("'tnum' 1"),
                tk.fg,
                hide,
            ))
            .children(
                (!narrow).then(|| text(sub.to_owned()).font(tk.t2xs(400.0)).color(tk.muted_fg)),
            )
    };
    // The difference itself can reveal the whole wallet balance.
    let gap = if hide {
        t("common:privacy.hiddenAmount")
    } else {
        btc(delta.unsigned_abs() as f64 / 1e8, 8, false)
    };
    let (pill, hint) = if delta < 0 {
        (
            crate::i18n::tr(
                "connections:detail.reconcile.onChainNotInBooks",
                &[("amount", &gap)],
            ),
            t("connections:detail.reconcile.inboundExcluded"),
        )
    } else {
        (
            crate::i18n::tr(
                "connections:detail.reconcile.inBooksNotOnChain",
                &[("amount", &gap)],
            ),
            t("connections:detail.reconcile.manualOrDuplicate"),
        )
    };
    let pill_ink = if tk.dark { h("#fcd34d") } else { h("#b45309") };
    let border = if tk.dark {
        h("#78350f").alpha(0.6)
    } else {
        h("#fcd34d")
    };
    // Keep the discrepancy visible above the address list. At narrow
    // widths let the explanation use the entire line below the balances.
    let warning = || {
        row()
            .w_full()
            .gap(tk.r(0.5))
            .items_start()
            .child(ic(&I::TRIANGLE_ALERT, tk.r(0.875), pill_ink).a11y_hidden())
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(tk.r(0.125))
                    .child(text(pill.clone()).font(tk.txs(500.)).color(pill_ink).wrap())
                    .child(
                        text(hint.clone())
                            .font(tk.txs(400.))
                            .color(tk.muted_fg)
                            .wrap(),
                    ),
            )
    };
    if expanded {
        return warning();
    }
    let body = if narrow {
        col().gap(tk.r(0.5))
    } else {
        row().gap(tk.r(1.)).center_y().justify_between()
    };
    let body = body.w_full().px(tk.r(1.0)).py(tk.r(0.75)).child(
        row()
            .flex_wrap()
            .gap(tk.r(1.0))
            .center_y()
            .children((!narrow).then(|| {
                row()
                    .size(tk.r(2.25), tk.r(2.25))
                    .center()
                    .radius(tk.r(0.375))
                    .border(1.0, tk.border)
                    .fill(tk.muted.alpha(0.4))
                    .a11y_hidden()
                    .child(ic(&I::SCALE, tk.r(1.0), tk.muted_fg))
            }))
            .child(
                row()
                    .gap(tk.r(1.0))
                    .items_start()
                    .flex_wrap()
                    .child(figure(
                        &t("connections:detail.reconcile.onChainInventory"),
                        utxo,
                        &t("connections:detail.reconcile.watchOnlyTruth"),
                    ))
                    .child(
                        text("≠")
                            .font(tk.tbase(600.0).mono())
                            .color(warn_ink)
                            .pt(tk.r(1.0))
                            .a11y_hidden(),
                    )
                    .child(figure(
                        &t("connections:detail.reconcile.recordedInBooks"),
                        imported,
                        &t("connections:detail.reconcile.feedsTaxReports"),
                    )),
            ),
    );
    let card = ui::card(tk).border(1.0, border);
    if narrow {
        return card.child(body.child(warning()));
    }
    card.child(
        body.child(
            col()
                .items_end()
                .shrink()
                .child(
                    row()
                        .shrink()
                        .gap(tk.r(0.375))
                        .px(tk.r(0.625))
                        .py(tk.r(0.25))
                        .radius(tk.r(5.0))
                        .fill(h("#f59e0b").alpha(0.1))
                        .border(1.0, h("#d97706").alpha(0.2))
                        .center_y()
                        .child(ic(&I::TRIANGLE_ALERT, tk.r(0.875), pill_ink))
                        .child(
                            text(pill)
                                .font(tk.txs(500.0))
                                .color(pill_ink)
                                .wrap()
                                .shrink(),
                        ),
                )
                .child(
                    text(hint)
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .mt(tk.r(0.25))
                        .wrap(),
                ),
        ),
    )
}

#[allow(dead_code)]
fn _unused(_: Color) -> El {
    el()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_masks_wallet_figures_and_the_difference_at_every_width() {
        for (width, expanded) in [(980., false), (500., false), (980., true)] {
            let size = (width, 320.);
            let spec = rune::AppSpec::new(
                "Balance",
                size,
                crate::app::tests::quiet_app,
                |app: &App, _| {
                    reconcile_card(
                        &app.tk(),
                        1_000_000,
                        3_750_000,
                        app.prefs.hide_sensitive(),
                        app.shell.window_w,
                        app.wallets.detail.tab == super::super::Tab::Addresses,
                    )
                },
            );
            let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
            rt.update(|a, _| {
                a.shell.window_w = width;
                if expanded {
                    a.wallets.detail.tab = super::super::Tab::Addresses;
                }
            });
            rt.frame(1. / 60.);
            assert!(rt.accessibility_json().to_string().contains("0.02750000"));
            rt.update(|a, _| a.prefs.privacy = crate::app::Privacy::HideAll);
            rt.frame(1. / 60.);
            let masked = rt.accessibility_json().to_string();
            for value in ["0.01000000", "0.03750000", "0.02750000"] {
                assert!(!masked.contains(value));
            }
            assert!(masked.contains(&t("common:privacy.hiddenAmount")));
        }
    }
}
