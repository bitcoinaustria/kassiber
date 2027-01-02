//! Transaction summary, review banners and quarantine classification.

use rune::{Color, El, col, row, text};
use serde_json::Value;

use super::draft::{self, Flow, f, opt_s, s};
use super::{Open, Tab};
use crate::app::{App, Currency};
use crate::format;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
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

/// Navigating back belongs with the panel controls, even in a narrow sheet.
pub(super) fn back_button(tk: &Tk, o: &Open) -> Option<El> {
    (!o.trail.is_empty()).then(|| {
        super::widgets::icon_button(
            tk,
            "txd-back",
            super::widgets::Variant::Ghost,
            tk.r(2.0),
            &I::ARROW_LEFT,
            tk.r(1.0),
            t("transactions:detailHeader.back"),
        )
        .on_press(super::back)
    })
}

/// `networkLabel(paymentMethod)`.
pub fn network_label(r: &Value) -> String {
    match s(r, "paymentMethod") {
        "On-chain" => t("transactions:networkLabel.onChain"),
        "" => s(r, "chain").to_owned(),
        other => other.to_owned(),
    }
}

/// The status Kassiber derives; a note someone stored counts only where nothing else does.
pub fn displayed_status(r: &Value) -> String {
    opt_s(r, "queueStatus")
        .or_else(|| opt_s(r, "reviewStatus"))
        .or_else(|| opt_s(r, "status"))
        .unwrap_or_else(|| "pending".into())
}

fn now_rate(app: &App, r: &Value) -> Option<f64> {
    // The overview carries a Bitcoin quote, regardless of the record's asset.
    if !crate::custody::model::is_bitcoin(draft::asset(r)) {
        return None;
    }
    app.snapshot()
        .map(|sn| sn.rate())
        .filter(|x| x.is_finite() && *x > 0.0)
}

/// Keep market movement separate from the booked amount and any price override.
fn rate_change(app: &App, tk: &Tk, r: &Value) -> Option<El> {
    if app.prefs.hide_shares()
        || app.prefs.hide_sensitive()
        || f(r, "eur").is_none()
        || draft::amount_btc(r) == 0.
    {
        return None;
    }
    let sn = app.snapshot()?;
    if sn.fiat_currency() != super::tax::row_currency(Some(app), r) {
        return None;
    }
    let rate = f(r, "rate").filter(|v| *v > 0.)?;
    let change = (now_rate(app, r)? - rate) / rate * 100.;
    if !change.is_finite() {
        return None;
    }
    let mut num = format!("{change:+.1}");
    if matches!(
        crate::i18n::lang(),
        crate::i18n::Lang::De | crate::i18n::Lang::DeDe
    ) {
        num = num.replace('.', ",");
    }
    let pct = if crate::i18n::lang().is_german() {
        format!("{num} %")
    } else {
        format!("{num}%")
    };
    let ink = if change.abs() < 0.05 {
        tk.muted_fg
    } else if change > 0. {
        tk.good.text
    } else {
        tk.alert.text
    };
    let label = t("transactions:detailHeader.rateChange");
    Some(
        text(pct.clone())
            .key("txd-rate-change")
            .font(tk.tsm(500.).features("'tnum' 1"))
            .color(ink)
            .label(format!("{label} {pct}"))
            .help(label),
    )
}

pub fn header(
    app: &App,
    tk: &Tk,
    o: &Open,
    r: &Value,
    sheet: bool,
    swap: Option<El>,
    wide: bool,
) -> El {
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
    // The booked and current values may be in different currencies.
    let then_currency = super::tax::row_currency(Some(app), r);
    let now_currency = app
        .snapshot()
        .map(|s| s.fiat_currency())
        .unwrap_or_else(|| then_currency.clone());
    let now = now_rate(app, r)
        .filter(|_| amount_btc != 0.)
        .map(|nr| nr * amount_btc);

    let network = network_label(r);
    let summary = if network.trim().is_empty() {
        fl.label()
    } else {
        format!("{} · {}", fl.label(), network.trim())
    };
    let mut top = row().w_full().gap(tk.r(0.75)).center_y().flex_wrap().child(
        text(summary)
            .font(tk.txs(500.0))
            .color(tk.muted_fg)
            .min_w(0.0)
            .wrap(),
    );
    if o.draft.excluded {
        top = top.child(super::exclusion::status(tk, o));
    }
    // Review has a separate banner. Keep chain warnings distinct from the summary.
    let status = displayed_status(r);
    let conf = f(r, "conf").unwrap_or(0.0);
    if !(status == "completed" || status == "review" || (status == "pending" && conf <= 0.0)) {
        let (glyph, tone) = if status == "failed" {
            (&I::CIRCLE_X, tk.alert)
        } else {
            (&I::CLOCK, tk.warn)
        };
        top = top.child(
            row()
                .gap(tk.r(0.25))
                .center_y()
                .child(ic(glyph, tk.r(0.75), tone.text))
                .child(
                    text(t(draft::status_key(&status)))
                        .font(tk.txs(500.0))
                        .color(tone.text),
                ),
        );
    }

    let toggle = |a: &mut App| {
        a.prefs.currency = if a.prefs.currency == Currency::Btc {
            Currency::Fiat
        } else {
            Currency::Btc
        };
    };
    let priced = then.is_some();
    let amount_btn = |key: &str, s: String, style: rune::TextStyle, color: Color| -> El {
        let mut value = super::widgets::sens(tk, s.clone(), style, color, hide);
        if o.draft.excluded && !hide && key == "txd-amount-main" {
            value = value.strike(0, s.len(), Some(tk.muted_fg));
        }
        let mut e = row().key(key.to_owned()).child(value);
        if priced {
            // `CurrencyToggleText`: the amount names it, the switch it makes describes it.
            let hint = if !fiat_first {
                t("chrome:currencyToggleText.showFiat")
            } else if hide {
                t("transactions:detailHeader.showOriginal")
            } else if draft::asset(r) == "BTC" {
                t("chrome:currencyToggleText.showBitcoin")
            } else {
                tr(
                    "transactions:detailHeader.showAsset",
                    &[("asset", draft::asset(r))],
                )
            };
            e = e
                .role("button")
                .label(if hide { crate::ui::hidden_amount() } else { s })
                .description(hint.clone())
                .focusable(true)
                .help(hint)
                .on_press(move |a: &mut App| toggle(a));
        }
        e
    };
    let big = tk.ty_amount();
    let then_text = then.map(|v| format::fiat(v, &then_currency));
    let asset_text = draft::row_amount(r);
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
                asset_text.clone()
            },
            big,
            ink,
        ));
    let sec = tk.tsm(400.);
    let word = |key| text(t(key)).font(sec).color(tk.muted_fg);
    let mut secondary = row().center_y().flex_wrap().gaps(tk.r(0.125), tk.r(0.5));
    if let Some(th) = then_text {
        let then = word("transactions:header.then");
        secondary = if fiat_first {
            secondary.child(then).child(amount_btn(
                "txd-amount-other",
                asset_text,
                sec,
                tk.muted_fg,
            ))
        } else {
            secondary.child(
                row()
                    .center_y()
                    .gap(tk.r(0.25))
                    .child(amount_btn("txd-amount-other", th, sec, tk.muted_fg))
                    .child(then),
            )
        };
        if let Some(nv) = now {
            secondary = secondary.child(
                row()
                    .key("txd-value-now")
                    .center_y()
                    .gap(tk.r(0.25))
                    .child(text("·").font(sec).color(tk.muted_fg))
                    .child(super::widgets::sens(
                        tk,
                        format::fiat(nv.abs(), &now_currency),
                        sec,
                        tk.muted_fg,
                        hide,
                    ))
                    .child(word("transactions:header.now"))
                    .children(rate_change(app, tk, r)),
            );
        }
    } else {
        secondary = secondary.child(
            text(t("common:state.unpriced"))
                .font(sec)
                .color(tk.warn.text),
        );
    }
    // Keep commands under the timestamp. On narrow panels the rate comparison
    // can still use the full line, and long amounts can push the icons down.
    if o.draft.excluded {
        secondary = secondary.opacity(0.75);
    }
    let actions = super::toolbar::view(app, tk, o, r);
    let amount = |line| col().w_full().gap(tk.r(0.125)).child(line).child(secondary);
    let title = match swap {
        Some(route) if wide => row()
            .w_full()
            .items_start()
            .gap(tk.r(1.5))
            .child(amount(headline).w(0.).min_w(0.).grow(1.))
            .child(route.w(tk.r(34.)))
            .children(actions.map(|a| a.mt(tk.r(0.25)))),
        route => {
            let line = row()
                .w_full()
                .flex_wrap()
                .center_y()
                .justify_end()
                .gap(tk.r(0.5))
                .child(headline.grow(1.))
                .children(actions);
            col()
                .w_full()
                .gap(tk.r(0.75))
                .child(amount(line))
                .children(route)
        }
    };

    // The timestamp shares the network line. Only show distinct names below the amount.
    top = top.child(row().grow(1.)).child(
        row()
            .key("txd-timestamp")
            .center_y()
            .gap(tk.r(0.25))
            .child(ic(&I::CALENDAR_CLOCK, tk.r(0.8125), tk.muted_fg))
            .child(
                text(crate::format::tx_date(
                    s(r, "date"),
                    f(r, "conf").unwrap_or(0.) > 0.,
                ))
                .font(tk.txs(400.))
                .color(tk.muted_fg),
            ),
    );
    let muted = tk.tsm(400.0);
    let counterparty = opt_s(r, "counter")
        .map(|c| super::graph::route::arrows(c.trim()))
        .filter(|c| !c.is_empty());
    let wallet = opt_s(r, "account");
    let show_counter = counterparty.is_some()
        && (sheet
            || !matches!(fl, Flow::Swap)
            || !counterparty
                .as_ref()
                .is_some_and(|s| s.starts_with("Swap ") && s.contains(" → ")));
    let mut desc = row()
        .key("txd-header-description")
        .gaps(tk.r(0.25), tk.r(1.0))
        .center_y()
        .flex_wrap()
        .min_w(0.0);
    // The dock tab already names a swap. Keep the counterparty in sheets, which have no tab.
    if let Some(c) = &counterparty
        && show_counter
    {
        desc = desc.child(
            super::widgets::sens(tk, c.clone(), tk.tsm(500.0), tk.fg, hide).truncate_middle(),
        );
    }
    let same = match (&wallet, &counterparty) {
        (Some(w), Some(c)) => w.trim().eq_ignore_ascii_case(c.trim()),
        _ => false,
    };
    let show_wallet = r.get("pair").is_none_or(Value::is_null) && !same;
    if show_wallet {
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

    col()
        .key("txd-header")
        .w_full()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .px(tk.r(1.5))
        .pt(tk.r(if sheet { 0.5 } else { 1.0 }))
        .pb(tk.r(1.0))
        .children(sheet.then(|| {
            row()
                .key("txd-header-sheet-controls")
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .mb(tk.r(0.75))
                .children(back_button(tk, o))
                .child(row().grow(1.0))
                .child(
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
                )
        }))
        .child(top.mb(tk.r(0.25)))
        .child(title)
        .children((show_counter || show_wallet).then(|| desc.mt(tk.r(0.375))))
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
        return None;
    }
    let hide = app.prefs.hide_sensitive();
    let q = quarantine(app, o, r);
    if q.as_ref()
        .is_some_and(|q| q.reason == "pending_onchain_confirmation")
    {
        let label = t("transactions:sheet.banner.inMempool");
        return Some(
            row()
                .key("txd-banner")
                .role("status")
                .label(label.clone())
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(ic(&I::CLOCK, tk.r(1.), tk.muted_fg))
                .child(
                    text(label)
                        .font(tk.tsm(500.))
                        .color(tk.muted_fg)
                        .wrap()
                        .shrink(),
                ),
        );
    }
    let missing = draft::pricing_missing(&o.draft, r) && !o.draft.excluded;
    if q.is_none() && !(o.tab != Tab::Pricing && missing) {
        return None;
    }
    let date = s(r, "date").to_owned();
    let (title, reason, hint_text, button, target): (String, String, Option<String>, String, Tab) =
        match &q {
            Some(Quarantine {
                explanation: Some(e),
                reason,
                target,
                ..
            }) => (
                e.title.clone(),
                e.why.clone(),
                Some(e.provide.clone()),
                t(match target {
                    Tab::Pricing => "transactions:sheet.banner.viewPricing",
                    Tab::Tax if reason == "exchange_movement_unclassified" => {
                        "transactions:sheet.banner.identifyTransfer"
                    }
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
                if let Some(o) = a.detail.open.as_mut()
                    && !o.draft.excluded
                {
                    super::exclusion::toggle(o);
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
    if q.as_ref()
        .is_some_and(|q| q.reason.eq_ignore_ascii_case("custody_basis_barrier"))
    {
        // This is a downstream valuation hold. Classification remains available.
        return matches!(o.tab, Tab::Tax | Tab::Pricing).then(|| {
            col()
                .key("txd-basis-note")
                .role("status")
                .w_full()
                .gap(tk.r(0.375))
                .child(super::loan::hint(tk, t("journals:pendingBasis")))
                .child(buttons)
        });
    }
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

#[test]
fn price_change_requires_visible_comparable_prices() {
    let mut a = crate::app::tests::quiet_app();
    let snapshot = crate::model::Snapshot {
        price_eur: 110.,
        ..Default::default()
    };
    a.overview = crate::app::Load::Ready(snapshot);
    let mut r =
        serde_json::json!({"amountSat":100000000,"eur":100,"rate":100,"fiatCurrency":"EUR"});
    assert!(rate_change(&a, &a.tk(), &r).is_some());
    a.prefs.privacy = crate::app::Privacy::HideAmounts;
    assert!(rate_change(&a, &a.tk(), &r).is_none());
    a.prefs.privacy = crate::app::Privacy::Normal;
    r["fiatCurrency"] = serde_json::json!("USD");
    assert!(rate_change(&a, &a.tk(), &r).is_none());
}

#[test]
fn priced_header_masks_both_currency_button_names() {
    use crate::app::Privacy;
    let size = (920., 360.);
    let mut rt = rune::App::new(rune::AppSpec::new(
        "header",
        size,
        crate::app::tests::quiet_app,
        |app: &App, _| {
            let r = serde_json::json!({"amountSat":3456789, "eur":735.27, "fiatCurrency":"EUR"});
            header(
                app,
                &app.tk(),
                &Open::new("test", Tab::Details, vec![]),
                &r,
                true,
                None,
                false,
            )
        },
    ))
    .headless_runtime(size, rune::Env::new(true, 1.));
    for privacy in [Privacy::Normal, Privacy::HideAmounts, Privacy::HideAll] {
        rt.update(|a, _| a.prefs.privacy = privacy);
        rt.frame(1. / 60.);
        let tree = rt.accessibility_json().to_string();
        for value in ["0.03456789", "735,27"] {
            assert_eq!(tree.contains(value), privacy == Privacy::Normal);
        }
    }
}

#[test]
fn pending_basis_only_explains_the_valuation_hold() {
    let a = crate::app::tests::quiet_app();
    let r = serde_json::json!({"id":"row","quarantineReason":"custody_basis_barrier"});
    for tab in [Tab::Classify, Tab::Pricing, Tab::Tax] {
        let o = Open::new("row", tab, vec![]);
        assert_eq!(banner(&a, &a.tk(), &o, &r).is_some(), tab != Tab::Classify);
    }
}
