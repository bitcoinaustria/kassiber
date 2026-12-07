//! The detail header (TransactionDetailHeader.tsx): back, chips, amount then/now, description,
//! actions, the process timeline and review checklist; plus the review/quarantine banner and
//! quarantine classification (TransactionDetailSheet.tsx:526-864, SheetParts.tsx).

use rune::{Color, El, col, row, text};
use serde_json::Value;

use super::draft::{self, Flow, f, opt_s, s};
use super::{Open, Tab};
use crate::app::{App, Currency};
use crate::format;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::{Tk, Tone};
use crate::ui::ic;

// ---- Quarantine classification (§2.4) --------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Split,
    Sync,
    Transfer,
    Basis,
    Pricing,
}

/// The cause copy of a known reason (`causeCopy`): title, why, what to provide.
pub struct Explanation {
    pub title: String,
    pub why: String,
    pub provide: String,
    pub why_quotes_amounts: bool,
}

pub struct Quarantine {
    pub reason: String,
    /// The checklist and fallback banner's reading (sync, then basis, then transfer).
    pub cause: Cause,
    pub target: Tab,
    /// A known cause's copy (shared quarantine reading), else the generic banner.
    pub explanation: Option<Explanation>,
    /// Whether "Exclude" can be an answer (`exclusionFitsReason`).
    pub exclusion_fits: bool,
    /// The cause is another transaction (an earlier unresolved one, a held transfer partner):
    /// the banner's way forward is that transaction, not a tab of this one.
    pub names_root: bool,
    /// That transaction, when the Review page's reading of this row is loaded.
    pub root_id: Option<String>,
}

/// The journal quarantine of the row (only while not excluded), classified as
/// TransactionDetailSheet.tsx:526-590 does: the reason is the Review page's override when it
/// hosts the sheet, known reasons use the shared quarantine reading (with the daemon's
/// classification of this row when the page has it), others fall back to keyword rules.
pub fn quarantine(app: &App, o: &Open, r: &Value) -> Option<Quarantine> {
    use crate::review::model as qm;
    let ctx = review_context(app, o, r);
    let reason = quarantine_reason(app, o, r)?;
    if o.draft.excluded {
        return None;
    }
    let low = reason.to_lowercase();
    // Outside the Review page, its reading of this row still names the earlier transaction
    // when the page has loaded it.
    let ctx = ctx
        .or_else(|| crate::review::detail_context(app, s(r, "id"), None))
        .filter(|c| c.reason.to_lowercase() == low);
    let evidence = ctx
        .as_ref()
        .map(|c| c.evidence.clone())
        .unwrap_or(Value::Null);
    let known = qm::cause_key(&low, &evidence, &Value::Null).is_some();
    let category = ctx
        .as_ref()
        .map(|c| c.category.clone())
        .unwrap_or_else(|| qm::category_for_reason(&low, &Value::Null, &Value::Null).to_owned());
    let sync = low.contains("ownership_transfer_amount_mismatch")
        || low == "ownership_transfer_source_missing";
    let basis = if known {
        category == "missing_acquisition_history"
    } else {
        ["basis", "lot", "insufficient"]
            .iter()
            .any(|k| low.contains(k))
    };
    let transfer = low == "native_transition_ambiguous"
        || ["ownership_transfer", "transfer", "pair", "swap"]
            .iter()
            .any(|k| low.contains(k));
    let split = low.contains("transfer_fee_implausible");
    let target = if known {
        Tab::parse(qm::sheet_tab(&low, &category, &evidence))
    } else if split || sync {
        Tab::Details
    } else if transfer {
        Tab::Linked
    } else if basis {
        Tab::Tax
    } else {
        Tab::Pricing
    };
    let cause = if sync {
        Cause::Sync
    } else if basis {
        Cause::Basis
    } else if transfer {
        Cause::Transfer
    } else if split {
        Cause::Split
    } else {
        Cause::Pricing
    };
    let names_root = matches!(
        qm::cause_key(&low, &evidence, &Value::Null),
        Some("basisBarrier" | "pairDependency")
    );
    // The other row: the review projection's resolved root, else the first root or transfer
    // counterpart its evidence names (never this row itself).
    let first_other = |k: &str| {
        evidence[k]
            .as_array()
            .and_then(|ids| {
                ids.iter()
                    .filter_map(Value::as_str)
                    .find(|id| !id.is_empty() && *id != s(r, "id"))
            })
            .map(str::to_owned)
    };
    let root_id = ctx
        .as_ref()
        .and_then(|c| c.root_id.clone())
        .filter(|id| id != s(r, "id"))
        .or_else(|| first_other("root_transaction_ids"))
        .or_else(|| first_other("counterpart_transaction_ids"));
    let explanation = known.then(|| {
        // Unknown here, the earlier transaction is "on the Review page" (the shared fallback,
        // "see the cause above", points at a list the panel doesn't have).
        let root = ctx
            .as_ref()
            .and_then(|c| c.root_label.clone())
            .or_else(|| names_root.then(|| t("transactions:sheet.banner.rootInReview")));
        let c = qm::cause_copy_with_root(
            &low,
            &category,
            &evidence,
            opt_s(r, "wallet").as_deref(),
            opt_s(r, "asset").as_deref(),
            root.as_deref(),
        );
        Explanation {
            title: c.title,
            why: c.why,
            provide: c.provide,
            why_quotes_amounts: c.why_quotes_amounts,
        }
    });
    let exclusion_fits = qm::exclusion_fits_reason(&low, &category, &evidence);
    Some(Quarantine {
        reason,
        cause,
        target,
        explanation,
        exclusion_fits,
        names_root,
        root_id,
    })
}

/// `quarantineReasonOverride ?? transaction.quarantineReason`.
pub fn quarantine_reason(app: &App, o: &Open, r: &Value) -> Option<String> {
    review_context(app, o, r)
        .map(|c| c.reason)
        .or_else(|| opt_s(r, "quarantineReason"))
}

/// `detailContextFor`: the Review page's reading of the shown row (its row on the page, else
/// the one the click came with). None outside the Review page.
fn review_context(app: &App, o: &Open, r: &Value) -> Option<super::QContext> {
    let host = super::review_host(app)?;
    crate::review::detail_context(app, s(r, "id"), host.opened.as_ref())
        .filter(|_| o.review.is_some())
}

/// `transactionFlowStyles`: (text, fill, border) — e.g. incoming `border-emerald-600/20
/// bg-emerald-50 text-emerald-700 dark:bg-emerald-900/25 dark:text-emerald-300`.
fn flow_tone(tk: &Tk, fl: Flow) -> (Color, Color, Color) {
    let h = |x: &str| rune::color::hex(x).unwrap();
    // (light text, light fill, dark text, dark fill + alpha, border 600)
    let (lt, lf, dt, df, da, b) = match fl {
        Flow::Incoming => ("#047857", "#ecfdf5", "#6ee7b7", "#064e3b", 0.25, "#059669"),
        Flow::Outgoing => ("#b91c1c", "#fef2f2", "#fca5a5", "#7f1d1d", 0.25, "#dc2626"),
        Flow::Transfer => ("#3f3f46", "#fafafa", "#d4d4d8", "#27272a", 0.70, "#71717a"),
        Flow::Swap => ("#0369a1", "#f0f9ff", "#7dd3fc", "#0c4a6e", 0.25, "#0284c7"),
    };
    if tk.dark {
        (h(dt), h(df).alpha(da), h(b).alpha(0.2))
    } else {
        (h(lt), h(lf), h(b).alpha(0.2))
    }
}

/// `HeaderChip` (`Badge variant="outline" className="gap-1 rounded-md"`): `px-2 py-0.5 text-xs
/// font-medium`, 1 px border.
fn chip(
    tk: &Tk,
    glyph: Option<(&'static rune::Icon, Color)>,
    label: &str,
    fg: Color,
    bg: Color,
    border: Color,
) -> El {
    let _ = (bg, border);
    let mut c = row().gap(tk.r(0.25)).center_y();
    if let Some((g, ink)) = glyph {
        c = c.child(ic(g, tk.r(0.75), ink));
    }
    c.child(text(label.to_owned()).font(tk.txs(500.0)).color(fg))
}

/// `networkLabel(paymentMethod)`.
pub fn network_label(r: &Value) -> String {
    match s(r, "paymentMethod") {
        "On-chain" => t("transactions:networkLabel.onChain"),
        "" => s(r, "chain").to_owned(),
        other => other.to_owned(),
    }
}

/// `displayedTransactionStatus`.
pub fn displayed_status(o: &Open, r: &Value) -> String {
    let authored = opt_s(r, "reviewStatus")
        .or_else(|| opt_s(r, "status"))
        .unwrap_or_default();
    if o.draft.review_status != authored && !o.draft.review_status.is_empty() {
        return o.draft.review_status.clone();
    }
    opt_s(r, "queueStatus")
        .or_else(|| opt_s(r, "reviewStatus"))
        .or_else(|| opt_s(r, "status"))
        .unwrap_or_else(|| "pending".into())
}

fn now_rate(app: &App) -> Option<f64> {
    app.snapshot().map(|sn| sn.rate()).filter(|x| *x > 0.0)
}

/// The record's actions: "Ask about this" (AI on) and the explorer button. `in_bar` sizes them
/// for the panel's tab bar (ghost, beside Keep open and Maximize).
pub fn record_actions(app: &App, tk: &Tk, r: &Value, in_bar: bool) -> Vec<El> {
    let mut out = Vec::new();
    if app.prefs.ai_features {
        out.push(
            super::widgets::button(
                tk,
                "txd-ask",
                if in_bar {
                    super::widgets::Variant::Ghost
                } else {
                    super::widgets::Variant::Outline
                },
                if in_bar {
                    super::widgets::Size::Xs
                } else {
                    super::widgets::Size::Sm
                },
                Some(&I::SPARKLES),
                &t("assistant:panel.askAbout"),
                true,
            )
            .on_press({
                let (id, date, held) = (
                    s(r, "id").to_owned(),
                    opt_s(r, "date"),
                    opt_s(r, "quarantineReason").is_some(),
                );
                move |a: &mut App| crate::assistant::ask_about(a, &id, date.as_deref(), held)
            }),
        );
    }
    if super::dialogs::explorer_target(app, r).is_some() {
        let (variant, size, glyph) = if in_bar {
            (super::widgets::Variant::Ghost, tk.r(1.75), tk.r(0.875))
        } else {
            (super::widgets::Variant::Ghost, tk.r(2.0), tk.r(1.0))
        };
        out.push(
            super::widgets::icon_button(
                tk,
                "txd-explorer",
                variant,
                size,
                &I::EXTERNAL_LINK,
                glyph,
                t("transactions:detailHeader.openExplorer"),
            )
            .on_press(|a: &mut App| {
                if let Some(o) = a.detail.open.as_mut() {
                    o.explorer_open = true;
                    o.explorer_error = None;
                }
            }),
        );
    }
    out
}

pub fn header(app: &App, tk: &Tk, o: &Open, r: &Value, sheet: bool) -> El {
    let hide = app.prefs.hide_sensitive();
    let fl = draft::flow(r);
    let amount_btc = draft::amount_btc(r);
    let then = f(r, "eur").map(f64::abs);
    let fiat_first = app.prefs.currency == Currency::Fiat && then.is_some();
    let prefix = match fl {
        Flow::Incoming => "+",
        Flow::Outgoing => "-",
        _ => "",
    };
    let impact = match fl {
        Flow::Outgoing => -1.0,
        _ => 1.0,
    };
    let rate = f(r, "rate").filter(|x| *x != 0.0);
    // "Then" is in the transaction's own fiat currency; "now" in the market rate's. The change
    // compares the two rates, so it shows only when they are the same currency.
    let then_currency = super::tax::row_currency(Some(app), r);
    let now_currency = app
        .snapshot()
        .map(|s| s.fiat_currency())
        .unwrap_or_else(|| then_currency.clone());
    let now = now_rate(app)
        .filter(|_| amount_btc != 0.0)
        .map(|nr| nr * amount_btc * impact);
    let change = match (now_rate(app), rate) {
        _ if now_currency != then_currency => None,
        (Some(nr), Some(rt)) => Some((nr - rt) / rt * 100.0),
        _ => None,
    };

    // Top row: back, chips.
    let mut top = row().w_full().gap(tk.r(0.375)).center_y().flex_wrap();
    if let Some(prev) = o.trail.last() {
        let label = draft::short_txid(prev);
        // A Ghost `Xs` button with the previous transaction's short id after its label.
        top = top.child(
            super::widgets::button(
                tk,
                "txd-back",
                super::widgets::Variant::Ghost,
                super::widgets::Size::Xs,
                Some(&I::ARROW_LEFT),
                &t("transactions:detailHeader.back"),
                true,
            )
            .label(format!("{} {label}", t("transactions:detailHeader.back")))
            .on_press(super::back)
            .child(super::widgets::sens(
                tk,
                label,
                tk.txs(500.0).mono(),
                tk.muted_fg,
                hide,
            )),
        );
    }
    let (ffg, fbg, fbd) = flow_tone(tk, fl);
    top = top.child(chip(tk, None, &fl.label(), ffg, fbg, fbd));
    top = top.child(chip(
        tk,
        Some((&I::NETWORK, tk.muted_fg)),
        &network_label(r),
        tk.fg,
        Color::TRANSPARENT,
        tk.border,
    ));
    let status = displayed_status(o, r);
    let conf = f(r, "conf").unwrap_or(0.0);
    // "Needs review" is the Review page's work state: the banner says what needs doing, so the
    // chip only names what the chain says (failed, or pending with confirmations).
    if !(status == "completed" || status == "review" || (status == "pending" && conf <= 0.0)) {
        let (glyph, tone): (&'static rune::Icon, Tone) = match status.as_str() {
            "failed" => (&I::CIRCLE_X, tk.alert),
            "review" => (&I::ROTATE_CCW, tk.info),
            "completed" => (&I::CIRCLE_CHECK, tk.good),
            _ => (&I::CLOCK, tk.warn),
        };
        top = top.child(chip(
            tk,
            Some((glyph, tone.text)),
            &t(draft::status_key(&status)),
            tone.text,
            tone.bg,
            tone.border,
        ));
    }

    // Actions (right, `gap-2`): "Ask about this" (AI on) and the explorer button. Docked, they
    // sit in the panel's tab bar (`record_actions`); only the sheet, which has no bar, keeps
    // them here with its close button.
    let mut actions = row().gap(tk.r(0.5)).center_y();
    if sheet {
        actions = actions.children(record_actions(app, tk, r, false));
    }
    if sheet {
        actions = actions.child(
            super::widgets::icon_button(
                tk,
                "txd-close",
                super::widgets::Variant::Ghost,
                tk.r(2.0),
                &I::X,
                tk.r(1.0),
                t("transactions:detailHeader.close"),
            )
            .on_press(super::close),
        );
    }

    // Title (`SheetTitle text-2xl sm:text-3xl font-semibold tabular-nums`, `flex-wrap
    // items-baseline gap-x-3 gap-y-1`): the signed headline amount, then (`text-sm sm:text-base
    // font-medium text-muted-foreground`) the other denomination, then and now. Each amount is a
    // currency toggle when the row has a fiat value.
    let toggle = |a: &mut App| {
        a.prefs.currency = if a.prefs.currency == Currency::Btc {
            Currency::Fiat
        } else {
            Currency::Btc
        };
    };
    let priced = then.is_some();
    let amount_btn = |key: &str, s: String, style: rune::TextStyle, color: Color| -> El {
        let mut e = row().key(key.to_owned()).child(super::widgets::sens(
            tk,
            s.clone(),
            style,
            color,
            hide,
        ));
        if priced {
            // `CurrencyToggleText`: the amount names it, the switch it makes describes it.
            let hint = if fiat_first {
                t("chrome:currencyToggleText.showBitcoin")
            } else {
                t("chrome:currencyToggleText.showFiat")
            };
            e = e
                .role("button")
                .label(s.clone())
                .description(hint.clone())
                .focusable(true)
                .help(hint)
                .on_press(move |a: &mut App| toggle(a));
        }
        e
    };
    let big = tk.ty_amount();
    let then_text = then.map(|v| format::fiat(v, &then_currency));
    let btc_text = draft::btc_amount(amount_btc);
    // An excluded row's amount counts nowhere: greyed, as the banner above says.
    let ink = if o.draft.excluded { tk.muted_fg } else { tk.fg };
    let headline = row()
        .key("txd-amount")
        .min_w(0.0)
        .children((!prefix.is_empty()).then(|| text(prefix.to_owned()).font(big).color(ink)))
        .child(amount_btn(
            "txd-amount-main",
            if fiat_first {
                then_text.clone().unwrap_or_default()
            } else {
                btc_text.clone()
            },
            big,
            ink,
        ));
    let sec = tk.tbase(500.0);
    // The web's line is one inline span: it wraps at its spaces, and only there. A Rune row wraps
    // between its children, so every word is a child of its own (with the space after it), the
    // amounts stay whole (their formatter's spaces don't break), and "now" keeps the change
    // beside it (`ml-1`, no space between them). The row shrinks to the column, as the span does.
    let mut secondary = row().center_y().flex_wrap();
    let word = |s: &str| text(s.to_owned()).font(sec).color(tk.muted_fg);
    let words = |mut r: El, s: &str| -> El {
        for w in s.split_inclusive(' ') {
            r = r.child(word(w));
        }
        r
    };
    let now_part = if priced { now } else { None };
    // The space after an amount belongs to the amount when more words follow.
    let spaced = |s: &str, more: bool| if more { format!("{s} ") } else { s.to_owned() };
    if fiat_first {
        secondary = words(
            secondary,
            &format!("{} · ", t("transactions:detailHeader.valueThen")),
        );
        secondary = secondary.child(
            amount_btn("txd-amount-other", btc_text.clone(), sec, tk.muted_fg)
                .child(word(if now_part.is_some() { " " } else { "" })),
        );
    } else if let Some(th) = then_text.clone() {
        secondary = words(secondary, "≈ ");
        secondary =
            secondary.child(amount_btn("txd-amount-other", th, sec, tk.muted_fg).child(word(" ")));
        secondary = words(
            secondary,
            &spaced(
                &t("transactions:detailHeader.valueThen"),
                now_part.is_some(),
            ),
        );
    } else {
        // `MISSING_FIAT_LABEL` (lib/currency.ts), translated.
        secondary = secondary.child(
            text(t("common:state.unpriced"))
                .font(sec)
                .color(tk.warn.solid),
        );
    }
    if let Some(nv) = now_part {
        secondary = words(secondary, "· ");
        secondary = secondary.child(
            row()
                .child(super::widgets::sens(
                    tk,
                    format::fiat(nv.abs(), &now_currency),
                    sec,
                    tk.muted_fg,
                    hide,
                ))
                .child(word(" ")),
        );
        let label = t("transactions:detailHeader.valueNow");
        let (head, last) = match label.rsplit_once(' ') {
            Some((h, l)) => (format!("{h} "), l.to_owned()),
            None => (String::new(), label.clone()),
        };
        secondary = words(secondary, &head);
        let mut tail = row().center_y().child(word(&last));
        if let Some(c) = change {
            // `ml-1 tabular-nums`, emerald-600/400 or red-600/400.
            let ink = if c >= 0.0 {
                tk.good.solid
            } else {
                tk.alert.solid
            };
            tail = tail.child(
                text(format!("({}{:.1}%)", if c >= 0.0 { "+" } else { "" }, c))
                    .font(sec.features("'tnum' 1"))
                    .color(ink)
                    .ml(tk.r(0.25)),
            );
        }
        secondary = secondary.child(tail);
    }
    let title = row()
        .w_full()
        .flex_wrap()
        .gaps(tk.r(0.25), tk.r(0.75))
        .items_end()
        .child(headline)
        .child(secondary);

    // Description line.
    // Description (`SheetDescription mt-1 flex-wrap gap-x-2 text-sm`): counterparty (medium,
    // foreground), the wallet (muted) unless a pair or the same name, then the date.
    let muted = tk.tsm(400.0);
    let counterparty = opt_s(r, "counter")
        .map(|c| super::graph::route::arrows(c.trim()))
        .filter(|c| !c.is_empty());
    let wallet = opt_s(r, "account");
    // Long names wrap onto their own line, where they are cut in the middle.
    // No "·" between the parts: the wallet and the date have their icons, and a dot would dangle
    // at the end of a wrapped line.
    let mut desc = row()
        .gaps(tk.r(0.25), tk.r(1.0))
        .center_y()
        .flex_wrap()
        .min_w(0.0);
    if let Some(c) = &counterparty {
        desc = desc.child(
            super::widgets::sens(tk, c.clone(), tk.tsm(500.0), tk.fg, hide).truncate_middle(),
        );
    }
    let same = match (&wallet, &counterparty) {
        (Some(w), Some(c)) => w.trim().eq_ignore_ascii_case(c.trim()),
        _ => false,
    };
    if r.get("pair").is_none_or(Value::is_null) && !same {
        // The wallet icon says what the name is (a wallet named "Silent Payments" read as a
        // payment kind).
        desc = desc.child(
            row()
                .gap(tk.r(0.25))
                .center_y()
                .min_w(0.0)
                .child(ic(&I::WALLET, tk.r(0.875), tk.muted_fg))
                .child(
                    super::widgets::sens(
                        tk,
                        wallet.unwrap_or_else(|| t("transactions:detailHeader.unassignedWallet")),
                        muted,
                        tk.muted_fg,
                        hide,
                    )
                    .truncate_middle(),
                ),
        );
    }
    desc = desc.child(
        row()
            .gap(tk.r(0.25))
            .center_y()
            .child(ic(&I::CALENDAR_CLOCK, tk.r(0.875), tk.muted_fg))
            .child(
                text(crate::format::tx_date(
                    s(r, "date"),
                    f(r, "conf").unwrap_or(0.0) > 0.0,
                ))
                .font(muted)
                .color(tk.muted_fg),
            ),
    );

    // `SheetHeader border-b`: `px-4 pt-5 pb-4 sm:px-6 sm:pt-6`, `justify-between gap-4`; chips
    // `mb-2`, description `mt-1`.
    let _ = sheet;
    col()
        .key("txd-header")
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .child(
            row()
                .w_full()
                .px(tk.r(1.5))
                .pt(tk.r(1.5))
                .pb(tk.r(1.0))
                .gap(tk.r(1.0))
                .items_start()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .child(top.mb(tk.r(0.5)))
                        .child(title)
                        .child(desc.mt(tk.r(0.25))),
                )
                .children(sheet.then_some(actions)),
        )
}

impl Tk {
    /// `text-2xl sm:text-3xl tabular-nums`.
    pub fn ty_amount(&self) -> rune::TextStyle {
        rune::TextStyle::new(self.r(1.875), 600.0)
            .lh(self.r(2.25))
            .features("'tnum' 1")
    }
}

// ---- Review banner (§2.5) -------------------------------------------------------------------

pub fn banner(app: &App, tk: &Tk, o: &Open, r: &Value) -> Option<El> {
    if o.draft.excluded {
        return Some(excluded_banner(tk, o));
    }
    let hide = app.prefs.hide_sensitive();
    let q = quarantine(app, o, r);
    let missing = draft::pricing_missing(&o.draft, r) && !o.draft.excluded;
    if q.is_none() && !(o.tab != Tab::Pricing && missing) {
        return None;
    }
    let date = s(r, "date").to_owned();
    let (title, reason, hint_text, button, target): (String, String, Option<String>, String, Tab) =
        match &q {
            Some(Quarantine {
                explanation: Some(e),
                target,
                ..
            }) => (
                e.title.clone(),
                e.why.clone(),
                Some(e.provide.clone()),
                t(match target {
                    Tab::Pricing => "transactions:sheet.banner.viewPricing",
                    Tab::Tax => "transactions:sheet.banner.viewBasisContext",
                    Tab::Linked => "transactions:sheet.banner.viewLinked",
                    _ => "transactions:sheet.banner.viewDetails",
                }),
                *target,
            ),
            Some(q) if q.cause == Cause::Basis => (
                t("transactions:tax.basisBlockerTitle"),
                tr(
                    "transactions:tax.basisBlockerBody",
                    &[("asset", opt_s(r, "asset").as_deref().unwrap_or("asset"))],
                ),
                None,
                t("transactions:sheet.banner.viewBasisContext"),
                q.target,
            ),
            Some(q) => (
                t("transactions:sheet.banner.journalQuarantine"),
                tr(
                    "transactions:sheet.banner.journalBlocker",
                    &[("reason", &q.reason.replace('_', " "))],
                ),
                None,
                t(match q.cause {
                    Cause::Sync => "transactions:sheet.banner.viewDetails",
                    Cause::Transfer => "transactions:sheet.banner.viewLinked",
                    _ => "transactions:sheet.banner.viewPricing",
                }),
                q.target,
            ),
            None if f(r, "eur").is_none() => (
                t("transactions:sheet.banner.missingFiatPrice"),
                tr(
                    "transactions:sheet.banner.noFiatRecorded",
                    &[("date", &date)],
                ),
                Some(t("transactions:sheet.banner.readinessHint")),
                t("transactions:sheet.banner.openPricing"),
                Tab::Pricing,
            ),
            None if o.draft.pricing_source_kind.is_none() => (
                t("transactions:sheet.banner.noPricingSource"),
                t("transactions:sheet.banner.noPersistedSource"),
                Some(t("transactions:sheet.banner.readinessHint")),
                t("transactions:sheet.banner.openPricing"),
                Tab::Pricing,
            ),
            None => (
                t("transactions:sheet.banner.pricingFlagged"),
                t("transactions:sheet.banner.missingOrUnderReview"),
                Some(t("transactions:sheet.banner.readinessHint")),
                t("transactions:sheet.banner.openPricing"),
                Tab::Pricing,
            ),
        };
    // `QuarantineBanner`: `flex flex-wrap items-start gap-3 rounded-md border border-l-4
    // border-amber-500/40 border-l-amber-500 bg-amber-50/60 px-3 py-2.5 dark:bg-amber-900/15`.
    let hx = |x: &str| rune::color::hex(x).unwrap();
    let amber500 = hx("#f59e0b");
    let (icon_ink, title_ink, fill) = if tk.dark {
        (hx("#fbbf24"), hx("#fcd34d"), hx("#78350f").alpha(0.15))
    } else {
        (hx("#d97706"), hx("#b45309"), hx("#fffbeb").alpha(0.6))
    };
    let mut buttons = row().gap(tk.r(0.375)).flex_wrap();
    // A cause that is another row replaces the tab button with a way to that row: the row
    // itself, or the Review page when the panel doesn't know which one (not inside Review,
    // which lists it already; there the tab button stays).
    let replaced = q.as_ref().is_some_and(|q| {
        q.names_root && (q.root_id.is_some() || super::review_host(app).is_none())
    });
    let show_primary = !(q.is_some() && o.tab == target) && !replaced;
    if let Some(q) = q.as_ref().filter(|_| replaced) {
        // The way forward is the other transaction: open it (Back returns here), or the Review
        // page that lists it when the panel doesn't know which one it is.
        let b = match q.root_id.clone() {
            Some(id) => crate::ui::button::button_trailing(
                tk,
                "txd-banner-root",
                super::widgets::Variant::Outline,
                super::widgets::Size::Sm,
                None,
                &t("transactions:sheet.banner.openEarlier"),
                &I::ARROW_RIGHT,
                true,
            )
            .on_press(move |a: &mut App| super::follow(a, &id)),
            None if super::review_host(app).is_none() => crate::ui::button::button_trailing(
                tk,
                "txd-banner-review",
                super::widgets::Variant::Outline,
                super::widgets::Size::Sm,
                None,
                &t("transactions:sheet.banner.openReview"),
                &I::ARROW_RIGHT,
                true,
            )
            .on_press(|a: &mut App| a.navigate("/review")),
            None => row(),
        };
        buttons = buttons.child(b);
    }
    if show_primary {
        buttons = buttons.child(
            crate::ui::button::button_trailing(
                tk,
                "txd-banner-go",
                super::widgets::Variant::Outline,
                super::widgets::Size::Sm,
                None,
                &button,
                &I::ARROW_RIGHT,
                true,
            )
            .on_press(move |a: &mut App| {
                if let Some(o) = a.detail.open.as_mut() {
                    o.tab = target;
                }
            }),
        );
    }
    if q.as_ref().is_none_or(|q| q.exclusion_fits) {
        buttons = buttons.child(
            super::widgets::button(
                tk,
                "txd-banner-exclude",
                super::widgets::Variant::Outline,
                super::widgets::Size::Sm,
                None,
                &t("transactions:sheet.banner.exclude"),
                true,
            )
            .on_press(|a: &mut App| {
                if let Some(o) = a.detail.open.as_mut() {
                    o.draft.excluded = true;
                }
            }),
        );
    }
    let hint_body = hint_text.unwrap_or_else(|| t("transactions:sheet.quarantineHint"));
    let hidden = hide
        && q.as_ref().is_some_and(|q| {
            q.explanation
                .as_ref()
                .map_or(q.cause == Cause::Basis, |e| e.why_quotes_amounts)
        });
    // One line: the title, then the reason and what would resolve it behind the info hint (a
    // reason that quotes amounts stays out of it while sensitive values are hidden); the screen
    // reader hears the reason with the title.
    let (help, label) = if hidden {
        (hint_body, title.clone())
    } else {
        (
            format!("{reason}\n\n{hint_body}"),
            format!("{title}. {reason}"),
        )
    };
    Some(
        row()
            .key("txd-banner")
            .w_full()
            .role("status")
            .label(label)
            .gaps(tk.r(0.375), tk.r(0.75))
            .center_y()
            .flex_wrap()
            .px(tk.r(0.75))
            .py(tk.r(0.375))
            .radius(tk.r(0.375))
            .fill(fill)
            .border(1.0, amber500.alpha(0.4))
            .border_sides([1.0, 1.0, 1.0, 4.0], amber500)
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(tk.r(0.5))
                    .center_y()
                    .child(ic(&I::TRIANGLE_ALERT, tk.r(1.0), icon_ink))
                    .child(
                        text(title)
                            .font(tk.tsm(500.0))
                            .color(title_ink)
                            .shrink()
                            .min_w(0.0)
                            .wrap(),
                    )
                    .child(super::widgets::hint_named(
                        tk,
                        t("transactions:infoHint.quarantineMeaning"),
                        help,
                        title_ink,
                    )),
            )
            .child(buttons),
    )
}

/// An excluded row says so at the top in place of any quarantine or pricing banner (both stop
/// mattering once the row is out of the journals), with the one way back. Neutral, not amber:
/// nothing is wrong, the row just doesn't count.
fn excluded_banner(tk: &Tk, o: &Open) -> El {
    let title = if o.base.excluded {
        t("transactions:sheet.banner.excluded")
    } else {
        t("transactions:sheet.banner.excludedPending")
    };
    let help = t("transactions:sheet.banner.excludedHint");
    row()
        .key("txd-banner-excluded")
        .w_full()
        .role("status")
        .label(format!("{title}. {help}"))
        .gaps(tk.r(0.375), tk.r(0.75))
        .center_y()
        .flex_wrap()
        .px(tk.r(0.75))
        .py(tk.r(0.375))
        .radius(tk.r(0.375))
        .fill(tk.muted.alpha(0.6))
        .border(1.0, tk.border)
        .border_sides([1.0, 1.0, 1.0, 4.0], tk.muted_fg)
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(tk.r(0.5))
                .center_y()
                .child(ic(&I::EYE_OFF, tk.r(1.0), tk.fg))
                .child(
                    text(title.clone())
                        .font(tk.tsm(500.0))
                        .color(tk.fg)
                        .shrink()
                        .min_w(0.0)
                        .wrap(),
                )
                .child(super::widgets::hint_named(tk, title, help, tk.muted_fg)),
        )
        .child(
            super::widgets::button(
                tk,
                "txd-banner-include",
                super::widgets::Variant::Outline,
                super::widgets::Size::Sm,
                Some(&I::EYE),
                &t("transactions:sheet.banner.include"),
                true,
            )
            .on_press(|a: &mut App| {
                if let Some(o) = a.detail.open.as_mut() {
                    o.draft.excluded = false;
                }
            }),
        )
}
