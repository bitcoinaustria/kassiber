//! The same progress and selection controls for adding keys and spending.
use crate::{icons as I, theme::Tk, ui::ic};
use rune::{El, col, row, text};

pub(crate) fn signing_rule(required: usize, total: usize) -> String {
    if total == 1 {
        crate::i18n::t("connections:pro.single")
    } else {
        crate::i18n::tr(
            "connections:draft.quorum",
            &[("k", &required.to_string()), ("n", &total.to_string())],
        )
    }
}

pub(in crate::wallets) fn heading(tk: &Tk, title: &str) -> El {
    text(title.to_owned())
        .role("heading")
        .font(tk.tlg(600.0))
        .color(tk.fg)
        .pr(tk.r(2.0))
        .wrap()
        .w_full()
}

// A stable visual cue across setup, signing and history. Fingerprints remain
// visible and all actual authorization checks use derived public keys.
pub(in crate::wallets) fn avatar(tk: &Tk, fp: &str, name: &str, done: bool) -> El {
    let initials: String = name
        .split_whitespace()
        .filter_map(|s| s.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let mark = if done {
        ic(&I::CHECK, tk.r(1.16), tk.good.text)
    } else if initials.is_empty() {
        ic(&I::KEY_ROUND, tk.r(1.08), tk.muted_fg)
    } else {
        text(initials).font(tk.tsm(600.)).color(tk.fg)
    };
    let label = if name.is_empty() { fp } else { name };
    row()
        .center()
        .size(tk.r(2.15), tk.r(2.15))
        .radius(tk.r(1.1))
        .fill(if done { tk.good.bg } else { tk.muted })
        .child(mark)
        .label(label.to_owned())
}
pub(in crate::wallets) fn signer(tk: &Tk, fp: &str, name: &str, done: bool) -> El {
    let mut label = col().grow(1.0).w(0.0).gap(tk.r(0.1));
    if !name.is_empty() {
        label = label.child(
            text(name.to_owned())
                .font(tk.tsm(600.0))
                .color(tk.fg)
                .wrap_anywhere()
                .w_full(),
        );
    }
    label = label.child(
        text(fp.to_owned())
            .font(tk.txs(500.0).mono())
            .color(if name.is_empty() { tk.fg } else { tk.muted_fg }),
    );
    row()
        .grow(1.0)
        .w(0.0)
        .center_y()
        .gap(tk.r(0.7))
        .child(avatar(tk, fp, name, done))
        .child(label)
}
pub(in crate::wallets) fn meter(tk: &Tk, done: usize, total: usize) -> El {
    let mut meter = row().center_y().gap(tk.r(0.22));
    for i in 0..total {
        meter = meter.child(
            rune::el()
                .w(tk.r(if total > 6 { 0.45 } else { 1.45 }))
                .h(tk.r(0.34))
                .radius(tk.r(0.17))
                .fill(if i < done { tk.good.solid } else { tk.border }),
        );
    }
    meter
}

pub(in crate::wallets) fn tile(
    tk: &Tk,
    key: &str,
    icon: &'static rune::Icon,
    label: &str,
    detail: &str,
    active: bool,
) -> El {
    let ink = tk.fg;
    row()
        .key(key.to_owned())
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .padding(tk.r(0.85))
        .center_y()
        .gap(tk.r(0.7))
        .radius(tk.r(0.7))
        .border(1.0, if active { tk.chart_btc } else { tk.border })
        .fill(if active { tk.muted } else { tk.card })
        .hover(if active { tk.muted } else { tk.accent })
        .role("button")
        .focusable(true)
        .label(format!("{label} · {detail}"))
        .child(ic(icon, tk.r(1.25), ink))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(tk.r(0.2))
                .child(
                    text(label.to_owned())
                        .font(tk.tsm(600.0))
                        .color(ink)
                        .wrap_anywhere()
                        .w_full(),
                )
                .child(
                    text(detail.to_owned())
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg)
                        .wrap_anywhere()
                        .w_full(),
                ),
        )
        .child(ic(
            if active {
                &I::CIRCLE_CHECK
            } else {
                &I::CHEVRON_RIGHT
            },
            tk.r(1.0),
            if active { ink } else { tk.muted_fg },
        ))
}

pub(crate) fn payment_identity(record: &serde_json::Value) -> Option<(&str, String)> {
    if !record["amountSat"].as_f64().is_some_and(|n| n <= 0.) {
        return None;
    }
    bitcoin_identity(record)
}

pub(crate) fn bitcoin_identity(record: &serde_json::Value) -> Option<(&str, String)> {
    if record["asset"] != "BTC" || record["chain"] != "bitcoin" {
        return None;
    }
    let id = record["id"].as_str().filter(|s| !s.is_empty())?;
    let txid = record["externalId"]
        .as_str()
        .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some((id, txid.to_ascii_lowercase()))
}

pub(crate) fn proof_style(
    tk: &Tk,
    source: &str,
    n: usize,
    required: usize,
) -> Option<(&'static str, &'static rune::Icon, rune::Color)> {
    Some(match source {
        "witness" if n == required && n > 0 => {
            ("connections:pro.synced", &I::SHIELD_CHECK, tk.good.text)
        }
        "psbt" if n == required && n > 0 => ("connections:pro.psbt", &I::FILE_CHECK, tk.sky.text),
        "psbt" if n > 0 && n < required => {
            ("connections:workspace.partial", &I::FILE_TEXT, tk.warn.text)
        }
        _ => return None,
    })
}

/// Only the daemon can compare the receipts outside the visible page.
pub(crate) fn signer_difference(tk: &Tk, summary: &serde_json::Value) -> Option<El> {
    let message = match (
        summary["source"].as_str()?,
        summary["other_signers"].as_str()?,
    ) {
        ("witness", "psbt") => "connections:proofs.differentProposal",
        ("witness", "witness") => "connections:proofs.differentWitnesses",
        _ => return None,
    };
    Some(
        row()
            .w_full()
            .gap(tk.r(0.45))
            .child(ic(&I::CIRCLE_ALERT, tk.r(0.95), tk.warn.text))
            .child(
                text(crate::i18n::t(message))
                    .font(tk.txs(500.))
                    .color(tk.warn.text)
                    .wrap()
                    .w(0.)
                    .grow(1.),
            ),
    )
}

/// Shared by the transaction and wallet inspector. A receipt snapshots names
/// at the time of a local check. The current roster never rewrites those names.
pub(crate) fn receipt(
    a: &crate::app::App,
    tk: &Tk,
    e: &serde_json::Value,
    required: usize,
    full: bool,
) -> Option<El> {
    use crate::{
        i18n::{t, tc, tr},
        ui::oneline::{Cut, revealed},
    };
    let names = e["names"].as_object()?;
    let n = names.len();
    let (source, icon, color) = proof_style(tk, e["source"].as_str()?, n, required)?;
    let time = e["time"].as_str()?.replace('T', " ").replace('Z', " UTC");
    let mut item = col().w_full().gap(tk.r(0.45)).child(
        row()
            .w_full()
            .gap(tk.r(0.46))
            .center_y()
            .flex_wrap()
            .child(ic(icon, tk.r(0.92), color))
            .child(
                text(t(source))
                    .font(tk.tsm(600.))
                    .color(color)
                    .wrap()
                    .shrink(),
            )
            .child(rune::el().grow(1.))
            .child(
                text(tc("connections:proofs.keys", n, &[]))
                    .font(tk.txs(500.))
                    .color(tk.fg),
            ),
    );
    let mut titles = Vec::new();
    for (fp, label) in names {
        let name = label.as_str()?.trim();
        if full {
            let caption = if name.is_empty() {
                t("connections:pro.unnamed")
            } else {
                name.to_owned()
            };
            item = item.child(
                row()
                    .w_full()
                    .gap(tk.r(0.5))
                    .center_y()
                    .child(ic(&I::KEY_ROUND, tk.r(0.88), tk.muted_fg))
                    .child(
                        text(caption)
                            .font(tk.tsm(500.))
                            .color(tk.fg)
                            .wrap_anywhere()
                            .grow(1.)
                            .w(0.),
                    )
                    .child(
                        text(fp.clone())
                            .font(tk.txs(450.).mono())
                            .color(tk.muted_fg),
                    ),
            );
        } else {
            titles.push(if name.is_empty() { fp.as_str() } else { name });
        }
    }
    if !full {
        item = item.child(
            revealed(titles.join("  ·  "), Cut::End)
                .font(tk.tsm(500.))
                .color(tk.fg),
        );
    }
    let mut footer = row()
        .w_full()
        .gap(tk.r(0.35))
        .flex_wrap()
        .center_y()
        .justify_between()
        .child(
            text(tr("connections:proofs.checkedAt", &[("time", &time)]))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .shrink()
                .wrap(),
        );
    // The txid identifies the payment. Only an individual witness or the
    // explicit local result identifies the exact version, including signatures.
    if full
        && e["source"] == "witness"
        && (e["checks"].is_null() || e["other_signers"] == "witness")
        && let Some(id) = e["wtxid"]
            .as_str()
            .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        let label = t("connections:proofs.version");
        let marker = format!("wtxid-{id}");
        let copy = crate::ui::copy_button(
            tk,
            "receipt-copy-version",
            crate::ui::button::Variant::Ghost,
            tk.r(1.25),
            tr("transactions:infoHint.copy", &[("label", &label)]),
            crate::ui::copied(&a.detail.copied, &marker, a.clock),
            id.to_owned(),
            move |a, until| a.detail.copied = Some((marker.clone(), until)),
        );
        footer = footer.child(
            row()
                .key("receipt-version")
                .center_y()
                .gap(tk.r(0.3))
                .child(
                    text(format!("{} {}…{}", label, &id[..8], &id[56..]))
                        .font(tk.txs(450.).mono())
                        .color(tk.muted_fg)
                        .help(format!("{}\n{id}", t("connections:proofs.versionHelp"))),
                )
                .child(copy),
        );
    }
    Some(item.child(footer))
}
