//! The dashboard opens evidence in place and the book-wide address list on demand.

use rune::{Color, Cx, El, col, el, row, text};
use serde_json::Value;

use super::map::{ink, risk_label, swatch};
use super::{
    Filter, PAGE, btc, clear_filter, filtered, is_open, middle, refresh, risk, row_id,
    script_label, toggle, toggle_empty,
};
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::txdetail::widgets::{self as w, Variant};
use crate::ui::table::{self as tb, Tone};
use crate::ui::{address, ic, sensitive, surface};
use crate::wallets::detail::ui as wallet_ui;

fn num(n: u64) -> String {
    crate::format::count_in(n as usize, crate::i18n::lang())
}

fn n(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

fn shell(tk: &Tk) -> El {
    col()
        .key("ke-page")
        .w_full()
        .padding(tk.page_pad())
        .gap(tk.section_gap())
        .fill(tk.background)
}

fn refresh_button(tk: &Tk, refreshing: bool) -> El {
    let label = t("keyExposure:refresh");
    let mut glyph = ic(&I::REFRESH_CW, tk.r(1.0), tk.muted_fg);
    // A spin turns through angles only the GPU draws (`crate::gpu`).
    if refreshing && !crate::gpu::cpu_safe() {
        glyph = glyph.looping(rune::LoopSpec::rotation(1.0));
    }
    let b = crate::ui::button::sized_surface(
        tk,
        row().key("ke-refresh").size(tk.r(2.0), tk.r(2.0)).center(),
        Variant::Ghost,
        tk.r(2.0),
    )
    .role("button")
    .label(label.clone())
    .help(label)
    .child(glyph);
    if refreshing {
        b.disabled(true).busy(true).opacity(0.5)
    } else {
        b.focusable(true).on_press(refresh)
    }
}

/// Keep report actions in the active view's toolbar.
pub(super) fn actions(app: &App, tk: &Tk) -> El {
    let info = crate::ui::button::icon_button(
        tk,
        "ke-why-summary",
        Variant::Ghost,
        tk.r(2.),
        &I::INFO,
        tk.r(1.),
        t("keyExposure:optional"),
    )
    .help(t("keyExposure:intro"))
    .on_press(|app: &mut App| toggle(app, "why"));
    row()
        .center_y()
        .child(info)
        .child(refresh_button(tk, app.provenance.key_exposure.loading))
}

/// What the check could not cover, as tags: unchecked transactions, unreadable outputs and
/// disagreeing amounts (amber, the result may be incomplete) and other chains (muted).
fn signals(tk: &Tk, p: &Value) -> Vec<El> {
    let coverage = p.get("coverage").cloned().unwrap_or(Value::Null);
    let complete = coverage
        .get("complete")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut out = Vec::new();
    let unchecked = n(&coverage, "transactions_without_graph")
        + n(&coverage, "transactions_without_ownership")
        + n(&coverage, "transactions_unreadable");
    let unread = n(&coverage, "inventory_unreadable");
    if !complete && unread > 0 {
        out.push(
            crate::ui::tag(
                tk,
                crate::reports::books::kit::amber(tk),
                Some(&I::TRIANGLE_ALERT),
                tc(
                    "keyExposure:coverage.inventoryUnreadable",
                    unread as usize,
                    &[],
                ),
            )
            .role("alert"),
        );
    }
    let conflicts = n(&coverage, "amount_conflicts");
    if !complete && conflicts > 0 {
        out.push(
            crate::ui::tag(
                tk,
                crate::reports::books::kit::amber(tk),
                Some(&I::TRIANGLE_ALERT),
                tc(
                    "keyExposure:coverage.amountConflicts",
                    conflicts as usize,
                    &[],
                ),
            )
            .role("alert"),
        );
    }
    if !complete && unchecked > 0 {
        out.push(
            crate::ui::tag(
                tk,
                crate::reports::books::kit::amber(tk),
                Some(&I::TRIANGLE_ALERT),
                tc("keyExposure:coverage.incomplete", unchecked as usize, &[]),
            )
            .key("ke-coverage-incomplete")
            .role("alert"),
        );
    }
    let other = n(&coverage, "transactions_other_chain");
    if !complete && out.is_empty() {
        out.push(
            crate::ui::tag(
                tk,
                crate::reports::books::kit::amber(tk),
                Some(&I::TRIANGLE_ALERT),
                t("keyExposure:explorer.partial"),
            )
            .role("alert"),
        );
    }
    if other > 0 {
        out.push(crate::ui::tag(
            tk,
            tk.muted_fg,
            Some(&I::INFO),
            tc("keyExposure:coverage.otherChain", other as usize, &[]),
        ));
    }
    out
}

fn bone(tk: &Tk, w: f32, h: f32) -> El {
    el().w(w).h(h).radius(tk.r(0.375)).fill(tk.muted.alpha(0.7))
}

/// The first read: the page's layout with bars where the answer will be.
fn skeleton(tk: &Tk) -> El {
    let line = |w: f32| {
        row()
            .w_full()
            .px(tk.r(1.0))
            .py(tk.r(0.75))
            .gap(tk.r(0.75))
            .center_y()
            .child(bone(tk, tk.r(5.0), tk.r(0.875)))
            .child(bone(tk, tk.r(w), tk.r(0.875)))
    };
    shell(tk).child(
        col()
            .key("ke-loading")
            .w_full()
            .gap(tk.r(0.75))
            .busy(true)
            .label(t("keyExposure:loading"))
            .child(
                surface(tk)
                    .w_full()
                    .padding(tk.card_pad())
                    .gap(tk.r(0.625))
                    .child(bone(tk, tk.r(20.0), tk.r(1.25)))
                    .child(bone(tk, tk.r(28.0), tk.r(0.75)))
                    .child(
                        el().w_full()
                            .h(tk.r(0.75))
                            .mt(tk.r(0.75))
                            .radius(tk.r(0.375))
                            .fill(tk.muted.alpha(0.7)),
                    ),
            )
            .child(
                surface(tk)
                    .w_full()
                    .child(line(22.0))
                    .child(line(18.0))
                    .child(line(20.0)),
            ),
    )
}

/// A failed read with nothing to show: the daemon's message and a retry.
fn notice(app: &App, tk: &Tk, body: String) -> El {
    let ink = tb::tone(tk, Tone::Warning).1;
    shell(tk).child(
        col()
            .key("ke-unavailable")
            .w_full()
            .min_h(tk.r(18.0))
            .center()
            .role("alert")
            .child(
                col()
                    .w_full()
                    .max_w(tk.r(32.0))
                    .items_center()
                    .gap(tk.r(0.5))
                    .child(
                        row()
                            .size(tk.r(3.0), tk.r(3.0))
                            .radius(tk.r(1.5))
                            .center()
                            .fill(ink.alpha(0.12))
                            .mb(tk.r(0.5))
                            .child(ic(&I::TRIANGLE_ALERT, tk.r(1.5), ink))
                            .a11y_hidden(),
                    )
                    .child(
                        text(t("keyExposure:unavailable.title"))
                            .font(tk.tbase(600.0))
                            .color(tk.fg)
                            .align(rune::Align::Center)
                            .role("heading")
                            .level(2),
                    )
                    .child(
                        text(body)
                            .font(tk.tsm(400.0))
                            .color(tk.muted_fg)
                            .wrap()
                            .align(rune::Align::Center),
                    )
                    .child(
                        w::button(
                            tk,
                            "ke-retry",
                            Variant::Outline,
                            w::Size::Sm,
                            Some(&I::REFRESH_CW),
                            &t("keyExposure:retry"),
                            !app.provenance.key_exposure.loading,
                        )
                        .mt(tk.r(0.5))
                        .on_press(refresh),
                    ),
            ),
    )
}

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let st = &app.provenance.key_exposure;
    let Some(p) = st.payload.as_ref() else {
        if st.loading || st.mounted_for.is_none() {
            return skeleton(tk);
        }
        return notice(
            app,
            tk,
            st.error
                .clone()
                .unwrap_or_else(|| t("keyExposure:unavailable.body")),
        );
    };
    if p.get("schema_version").and_then(Value::as_u64) != Some(1) {
        return notice(app, tk, t("keyExposure:unavailable.body"));
    }
    if !app.locked {
        if is_open(app, "why") {
            wallet_ui::dialog(
                app,
                tk,
                layer,
                "ke-why",
                tk.r(42.),
                &t("keyExposure:why.title"),
                why(tk, p),
                super::dismiss,
            );
        } else if !app.prefs.hide_sensitive()
            && !app.provenance.key_exposure.list
            && let Some(id) = &st.selected
            && let Some(item) = p["addresses"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| row_id(r) == *id))
        {
            let complete = p["coverage"]["complete"] == true;
            let title = if item["script_type"] == "p2tr" && item["exposure"] == "hidden" {
                t("keyExposure:explorer.excluded")
            } else if !complete && item["exposure"] == "hidden" {
                t("keyExposure:explorer.unknown")
            } else {
                risk_label(risk(item))
            };
            wallet_ui::dialog(
                app,
                tk,
                layer,
                "ke-proof",
                tk.r(44.),
                &title,
                proof_body(app, tk, item, &title, complete),
                super::dismiss,
            );
        }
    }
    payload_view(app, tk, p, super::super::content_width(app, cx, tk))
}

/// A muted line with a leading glyph (the coverage notes).
fn note(tk: &Tk, glyph: &'static rune::Icon, ink: Color, body: String) -> El {
    row()
        .w_full()
        .gap(tk.r(0.375))
        .items_start()
        .child(ic(glyph, tk.r(0.875), ink).mt(tk.r(0.0625)).a11y_hidden())
        .child(
            text(body)
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
}

fn payload_view(app: &App, tk: &Tk, p: &Value, width: f32) -> El {
    let st = &app.provenance.key_exposure;
    let summary = p.get("summary").cloned().unwrap_or(Value::Null);
    let mut page = shell(tk);
    let mut tags = signals(tk, p);
    if st.loading {
        tags.push(
            row()
                .key("ke-progress")
                .gap(tk.r(0.375))
                .center_y()
                .role("status")
                .label(t("keyExposure:loading"))
                .child(w::spinner(tk, tk.r(0.875)).a11y_hidden())
                .child(
                    text(t("keyExposure:loading"))
                        .font(tk.tsm(400.))
                        .color(tk.muted_fg),
                ),
        );
    }
    if !tags.is_empty() {
        page = page.child(
            row()
                .key("ke-signals")
                .w_full()
                .gap(tk.r(0.75))
                .flex_wrap()
                .center_y()
                .children(tags),
        );
    }
    if let Some(e) = &st.error {
        let (bg, ink, ring) = tb::tone(tk, Tone::Warning);
        page = page.child(
            row()
                .key("ke-refresh-error")
                .w_full()
                .padding(tk.r(0.75))
                .gap(tk.r(0.625))
                .items_start()
                .radius(tk.r(0.5))
                .border(1.0, ring)
                .border_layout()
                .fill(bg)
                .role("alert")
                .child(
                    ic(&I::TRIANGLE_ALERT, tk.r(1.0), ink)
                        .mt(tk.r(0.125))
                        .a11y_hidden(),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(tk.r(0.125))
                        .child(
                            text(t("keyExposure:refreshFailed"))
                                .font(tk.tsm(500.0))
                                .color(tk.fg)
                                .wrap(),
                        )
                        .child(
                            text(e.clone())
                                .font(tk.tsm(400.0))
                                .color(tk.muted_fg)
                                .wrap(),
                        ),
                ),
        );
    }
    if n(&summary, "address_count") > 0 {
        if app.provenance.key_exposure.list {
            return page.child(address_list(app, tk, p));
        }
        page = page.child(super::map::coins_card(app, tk, p, width));
    } else {
        page = page.child(
            surface(tk)
                .key("ke-summary")
                .w_full()
                .padding(tk.card_pad())
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(tk.r(0.5))
                        .child(
                            text(t(if p["coverage"]["complete"] != true {
                                "keyExposure:headlineBody.noneAssessable"
                            } else {
                                "keyExposure:headlineBody.no_addresses"
                            }))
                            .font(tk.tsm(400.0))
                            .color(tk.muted_fg)
                            .wrap()
                            .grow(1.)
                            .min_w(0.),
                        )
                        .child(actions(app, tk)),
                ),
        );
    }
    page
}

/// The address list under its heading: the filter in force, whether empty addresses show, the
/// rows drawn so far, and "Show more" while rows are left.
fn address_list(app: &App, tk: &Tk, p: &Value) -> El {
    let st = &app.provenance.key_exposure;
    let rows = filtered(p, st.filter, st.show_empty);
    let count = num(rows.len() as u64);
    let mut heading = row()
        .w_full()
        .pb(tk.r(0.5))
        .flex_wrap()
        .gap(tk.r(0.5))
        .center_y()
        .child(
            row()
                .gap(tk.r(0.375))
                .center_y()
                .role("heading")
                .level(2)
                .label(tr("keyExposure:list.titleCount", &[("count", &count)]))
                .child(ic(&I::LIST, tk.r(0.875), tk.muted_fg).a11y_hidden())
                .child(
                    text(t("keyExposure:list.title"))
                        .font(tk.txs(600.))
                        .color(tk.fg),
                )
                .child(
                    text(count)
                        .font(tk.txs(500.).features("'tnum' 1"))
                        .color(tk.muted_fg),
                ),
        );
    heading = heading.child(el().grow(1.));
    if let Some(f) = st.filter {
        let label = match f {
            Filter::Exposed => t("keyExposure:map.exposed"),
            Filter::Kind(r) => risk_label(r),
        };
        heading = heading.child(
            crate::ui::button::button_trailing(
                tk,
                "ke-clear-filter",
                Variant::Outline,
                w::Size::Xs,
                None,
                &label,
                &I::X,
                true,
            )
            .label(tr("keyExposure:filter.clear", &[("kind", &label)]))
            .on_press(clear_filter),
        );
    } else {
        let empty = filtered(p, None, true).len() - filtered(p, None, false).len();
        if empty > 0 {
            let label = if st.show_empty {
                t("keyExposure:list.hideEmpty")
            } else {
                tc("keyExposure:list.showEmpty", empty, &[])
            };
            heading = heading.child(
                w::button(
                    tk,
                    "ke-empty-toggle",
                    Variant::Ghost,
                    w::Size::Xs,
                    None,
                    &label,
                    true,
                )
                .on_press(toggle_empty),
            );
        }
    }
    heading = heading.child(actions(app, tk)).child(
        w::button(
            tk,
            "ke-expand",
            Variant::Outline,
            w::Size::Xs,
            Some(&I::ARROW_LEFT),
            &t("keyExposure:map.overview"),
            true,
        )
        .on_press(super::close_list),
    );
    let mut list = col()
        .key("ke-list")
        .w_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .role("list")
        .label(t("keyExposure:list.title"));
    if rows.is_empty() {
        list = list.child(tb::empty_text(
            tk,
            t(if st.filter.is_some() {
                "keyExposure:list.emptyFilter"
            } else {
                "keyExposure:list.noneFunded"
            }),
        ));
    }
    let shown = if st.shown == 0 { PAGE } else { st.shown }.min(rows.len());
    for (i, a) in rows.iter().take(shown).enumerate() {
        list = list.child(address_row(app, tk, a, i));
    }
    if shown < rows.len() {
        let total = rows.len();
        // The next addresses show as the list's end scrolls into view.
        list = list.child(crate::ui::more::end("ke", shown, |a: &mut App| {
            let s = &mut a.provenance.key_exposure;
            s.shown = s.shown.max(PAGE) + PAGE;
        }));
        list = list.child(
            row()
                .w_full()
                .px(tk.r(1.0))
                .py(tk.r(0.5))
                .center_y()
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout()
                .child(
                    text(tr(
                        "keyExposure:list.shown",
                        &[("shown", &num(shown as u64)), ("total", &num(total as u64))],
                    ))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
                ),
        );
    }
    col()
        .key("ke-list-card")
        .w_full()
        .child(heading)
        .child(list)
}

fn copy_button(app: &App, tk: &Tk, key: String, label: String, value: String) -> El {
    let k = key.clone();
    crate::ui::copy_button(
        tk,
        key.clone(),
        Variant::Ghost,
        tk.r(1.75),
        label,
        crate::ui::copied(&app.provenance.key_exposure.copied, &key, app.clock),
        value,
        move |a, until| a.provenance.key_exposure.copied = Some((k.clone(), until)),
    )
}

/// The wallets an address belongs to, by label.
fn wallet_labels(a: &Value) -> String {
    a.get("wallets")
        .and_then(Value::as_array)
        .map(|ws| {
            ws.iter()
                .map(|w| {
                    s(w, "label")
                        .map(str::to_owned)
                        .unwrap_or_else(|| crate::format::compact_id(s(w, "id").unwrap_or("")))
                })
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn metadata(a: &Value) -> String {
    let kind = script_label(s(a, "script_type").unwrap_or(""));
    let counts = tr(
        "keyExposure:row.counts",
        &[
            ("received", &num(n(a, "receive_count"))),
            ("spent", &num(n(a, "spend_count"))),
        ],
    );
    let wallets = wallet_labels(a);
    if wallets.is_empty() {
        tr(
            "keyExposure:row.meta",
            &[("type", &kind), ("counts", &counts)],
        )
    } else {
        tr(
            "keyExposure:row.metaWallets",
            &[("type", &kind), ("counts", &counts), ("wallets", &wallets)],
        )
    }
}

/// What the check knows about one address, for the square that was pressed.
fn proof_body(app: &App, tk: &Tk, item: &Value, title: &str, complete: bool) -> El {
    let mut body = col()
        .w_full()
        .gap(tk.r(0.5))
        .child(wallet_ui::dialog_header(tk, title, &metadata(item)));
    if item["script_type"] == "p2tr" && item["exposure"] == "hidden" {
        body = body.child(wallet_ui::helper(
            tk,
            &t("keyExposure:row.noKey.taprootUncounted"),
        ));
    }
    if !complete {
        body = body.child(wallet_ui::helper(tk, &t("keyExposure:explorer.partial")));
    }
    body.child(details(app, tk, item, None, complete))
}

/// One address: its status, address, why, counts, funded amount and wallets; pressing it opens
/// the public key and the outputs.
fn address_row(app: &App, tk: &Tk, a: &Value, i: usize) -> El {
    let hide = app.prefs.hide_sensitive();
    let id = row_id(a);
    let open = is_open(app, &id);
    let r = risk(a);
    let shown = s(a, "address")
        .or_else(|| s(a, "script_pubkey"))
        .unwrap_or("")
        .to_owned();
    let (cut, whole) = match s(a, "address") {
        Some(addr) => (address::short(addr), address::grouped(addr)),
        None => (middle(&shown, 18, 12), shown.clone()),
    };
    let small = tk.txs(400.0);
    let meta = metadata(a);
    // Empty by its msat, not its display: a sub-satoshi balance still shows as an amount.
    let funded_msat = a
        .get("funded_msat")
        .and_then(Value::as_str)
        .and_then(|m| m.parse::<i128>().ok());
    let amount = match (funded_msat, btc(a.get("funded_msat"))) {
        (Some(m), Some(f)) if m != 0 => {
            sensitive(f, tk.tsm(500.0).features("'tnum' 1"), tk.fg, hide).single_line()
        }
        (Some(_), _) => text(t("keyExposure:row.empty"))
            .font(small)
            .color(tk.muted_fg)
            .single_line(),
        (None, _) => text(t("keyExposure:amountUnknown"))
            .font(small)
            .color(tk.muted_fg)
            .single_line(),
    };
    let status_label = risk_label(r);
    let key = id.clone();
    let summary = row()
        .key(format!("ke-row-{i}"))
        .grow(1.0)
        .min_w(0.0)
        .pl(tk.r(1.0))
        .pr(tk.r(0.5))
        .py(tk.r(0.625))
        .gap(tk.r(0.75))
        .center_y()
        .role("button")
        .label(tr(
            "keyExposure:row.label",
            &[
                (
                    "address",
                    &if hide {
                        t("common:privacy.hiddenAddress")
                    } else {
                        shown.clone()
                    },
                ),
                ("kind", &status_label),
            ],
        ))
        .expanded(open)
        .focusable(true)
        .hover(tk.muted.alpha(0.35))
        .focus_highlight(tk.muted.alpha(0.35))
        .on_press(move |a: &mut App| toggle(a, &key))
        .child(swatch(tk, r, tk.r(0.625)))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(tk.r(0.125))
                .child(address_text(
                    cut,
                    tk.tsm(500.0).mono(),
                    tk.fg,
                    hide,
                    Some(whole),
                ))
                .child(
                    text(status_label.clone())
                        .font(small)
                        .color(tk.fg)
                        .single_line()
                        .truncate()
                        .min_w(0.0),
                )
                .child(
                    text(meta)
                        .font(small)
                        .color(tk.muted_fg)
                        .single_line()
                        .truncate()
                        .min_w(0.0),
                ),
        )
        .child(
            row()
                .w(tk.r(9.0))
                .min_w(tk.r(6.0))
                .justify_end()
                .child(amount),
        )
        .child(
            ic(
                if open {
                    &I::CHEVRON_DOWN
                } else {
                    &I::CHEVRON_RIGHT
                },
                tk.r(1.0),
                tk.muted_fg,
            )
            .a11y_hidden(),
        );
    let line = row()
        .w_full()
        .pr(tk.r(0.75))
        .gap(tk.r(0.25))
        .center_y()
        .child(summary)
        .child(copy_button(
            app,
            tk,
            format!("ke-copy-{i}"),
            t(if s(a, "address").is_some() {
                "keyExposure:row.copyAddress"
            } else {
                "keyExposure:row.copyScript"
            }),
            shown.clone(),
        ));
    let mut c = col().key(format!("ke-item-{i}")).w_full().role("listitem");
    if i > 0 {
        c = c
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .border_layout();
    }
    c = c.child(line);
    if open {
        let complete = app
            .provenance
            .key_exposure
            .payload
            .as_ref()
            .is_some_and(|p| p["coverage"]["complete"] == true);
        c = c.child(details(app, tk, a, Some(i), complete));
    }
    c
}

/// A label over a value, in the details of an open row.
fn fact(tk: &Tk, label: String, value: El) -> El {
    col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(0.125))
        .child(text(label).font(tk.txs(500.0)).color(tk.muted_fg))
        .child(value)
}

/// An address (or another chain identifier: outpoint, script, key) as text: a blurred mask
/// named "Hidden address" while amounts and addresses are hidden (Settings → Privacy), else
/// with the whole value on hover when `full` is given.
fn address_text(
    shown: String,
    style: rune::TextStyle,
    ink: Color,
    hide: bool,
    full: Option<String>,
) -> El {
    if hide {
        // The masked text replaces the address: nothing of it reaches the screen or the
        // accessibility tree.
        let mask: String = shown
            .chars()
            .map(|c| if c == '…' { c } else { '•' })
            .collect();
        return sensitive(mask, style, ink, true)
            .label(t("common:privacy.hiddenAddress"))
            .single_line()
            .truncate()
            .min_w(0.0);
    }
    let el = text(shown)
        .font(style)
        .color(ink)
        .single_line()
        .truncate()
        .min_w(0.0);
    match full {
        Some(f) => el.help(f),
        None => el,
    }
}

fn mono_wrap(tk: &Tk, s: &str) -> El {
    text(s.to_owned())
        .font(tk.tsm(400.0).mono())
        .color(tk.fg)
        .wrap_anywhere()
        .selectable(true)
        .min_w(0.0)
}

/// The open row: its outputs, unspent first with the outpoint to copy (what a wallet's coin
/// control selects), the full address (or script), and the public key folded away.
fn details(app: &App, tk: &Tk, a: &Value, index: Option<usize>, complete: bool) -> El {
    let i = index.unwrap_or_default();
    let hide = app.prefs.hide_sensitive();
    let small = tk.txs(400.0);
    let r = risk(a);
    let mut body = col()
        .w_full()
        .pl(if index.is_some() { tk.r(2.375) } else { 0. })
        .pr(if index.is_some() { tk.r(1.) } else { 0. })
        .pt(tk.r(0.25))
        .pb(tk.r(0.875))
        .gap(tk.r(0.75));
    let mut outputs = a
        .get("outputs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let spent = |o: &Value| o.get("spent").and_then(Value::as_bool).unwrap_or(false);
    outputs.sort_by_key(spent);
    let unspent = outputs.iter().filter(|o| !spent(o)).count();
    let mut table = col()
        .w_full()
        .radius(tk.r(0.5))
        .border(1.0, tk.border.alpha(tk.border.a * 0.7))
        .border_layout()
        .role("table")
        .label(t("keyExposure:row.outputs"));
    for (j, o) in outputs.iter().enumerate() {
        let was_spent = spent(o);
        let outpoint = s(o, "outpoint").unwrap_or("");
        let amount = match btc(o.get("amount_msat")) {
            Some(b) => sensitive(
                b,
                small.features("'tnum' 1"),
                if was_spent { tk.muted_fg } else { tk.fg },
                hide,
            ),
            None => text(t("keyExposure:amountUnknown"))
                .font(small)
                .color(tk.muted_fg),
        };
        let state = if was_spent {
            text(t("keyExposure:output.spent"))
                .font(small)
                .color(tk.muted_fg)
        } else {
            text(t("keyExposure:output.unspent"))
                .font(tk.txs(500.0))
                .color(ink(tk, r))
        };
        let copy = if was_spent {
            el().w(tk.r(1.75)).min_w(tk.r(1.75))
        } else {
            copy_button(
                app,
                tk,
                format!("ke-copy-out-{i}-{j}"),
                t("keyExposure:row.copyOutpoint"),
                outpoint.to_owned(),
            )
        };
        let mut line = row()
            .w_full()
            .pl(tk.r(0.75))
            .pr(tk.r(0.25))
            .py(tk.r(0.25))
            .gap(tk.r(0.75))
            .center_y()
            .role("row")
            .child(
                address_text(
                    middle(outpoint, 16, 6),
                    small.mono(),
                    if was_spent { tk.muted_fg } else { tk.fg },
                    hide,
                    Some(outpoint.to_owned()),
                )
                .grow(1.0),
            )
            .child(
                text(
                    s(o, "occurred_at")
                        .and_then(crate::format::Day::parse)
                        .map(|d| d.long_ui())
                        .unwrap_or_else(|| "—".into()),
                )
                .font(small)
                .color(tk.muted_fg)
                .single_line()
                .w(tk.r(7.5)),
            )
            .child(row().w(tk.r(8.5)).justify_end().child(amount.single_line()))
            .child(row().w(tk.r(5.0)).justify_end().child(state.single_line()))
            .child(copy);
        if j > 0 {
            line = line
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout();
        }
        table = table.child(line);
    }
    body = body.child(fact(
        tk,
        tr(
            "keyExposure:row.outputsHead",
            &[
                ("count", &num(outputs.len() as u64)),
                ("unspent", &num(unspent as u64)),
            ],
        ),
        table,
    ));
    match s(a, "address") {
        Some(addr) => {
            let value = if hide {
                address_text(addr.to_owned(), tk.tsm(400.0).mono(), tk.fg, true, None)
            } else {
                address::text(addr)
                    .font(tk.tsm(400.0).mono())
                    .color(tk.fg)
                    .wrap()
                    .selectable(true)
                    .min_w(0.0)
            };
            body = body.child(fact(tk, t("keyExposure:row.address"), value));
        }
        None => {
            body = body.child(fact(
                tk,
                t("keyExposure:row.script"),
                if hide {
                    address_text(
                        s(a, "script_pubkey").unwrap_or("").to_owned(),
                        tk.tsm(400.0).mono(),
                        tk.fg,
                        true,
                        None,
                    )
                } else {
                    mono_wrap(tk, s(a, "script_pubkey").unwrap_or(""))
                },
            ));
        }
    }
    // Missing history cannot support the disclosure's "not on chain" claim.
    if !complete && a["exposure"] == "hidden" && a["script_type"] != "p2tr" {
        return body;
    }
    body.child(public_key(app, tk, a, index))
}

/// The public key behind the address, folded: evidence, nothing to act on.
fn public_key(app: &App, tk: &Tk, a: &Value, index: Option<usize>) -> El {
    let i = index.unwrap_or_default();
    // Only one evidence dialog is open at a time. Never retain a wallet script
    // in the analysis page's set of expanded rows.
    let fold = if index.is_some() {
        format!("key-{}", row_id(a))
    } else {
        "proof-key".to_owned()
    };
    let open = is_open(app, &fold);
    let label = match s(a, "public_key_encoding") {
        Some(enc) => tr(
            "keyExposure:row.publicKeyEncoding",
            &[("encoding", &t(&format!("keyExposure:encoding.{enc}")))],
        ),
        None => t("keyExposure:row.publicKey"),
    };
    let k = fold.clone();
    let head = row()
        .key(format!("ke-key-toggle-{i}"))
        .gap(tk.r(0.375))
        .center_y()
        .role("button")
        .label(label.clone())
        .expanded(open)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .focus_highlight(tk.muted.alpha(0.35))
        .on_press(move |a: &mut App| toggle(a, &k))
        .child(
            ic(
                if open {
                    &I::CHEVRON_DOWN
                } else {
                    &I::CHEVRON_RIGHT
                },
                tk.r(0.875),
                tk.muted_fg,
            )
            .a11y_hidden(),
        )
        .child(text(label).font(tk.txs(500.0)).color(tk.muted_fg));
    let mut c = col().w_full().gap(tk.r(0.25)).child(head);
    if !open {
        return c;
    }
    c = c.child(match s(a, "public_key") {
        Some(key) => row()
            .w_full()
            .gap(tk.r(0.5))
            .center_y()
            .child(if app.prefs.hide_sensitive() {
                address_text(key.to_owned(), tk.tsm(400.0).mono(), tk.fg, true, None)
            } else {
                mono_wrap(tk, key)
            })
            .child(copy_button(
                app,
                tk,
                format!("ke-copy-key-{i}"),
                t("keyExposure:row.copyKey"),
                key.to_owned(),
            )),
        // A Taproot key is in its output; with Taproot counting off it is only not counted.
        None if s(a, "script_type") == Some("p2tr") => {
            text(t("keyExposure:row.noKey.taprootUncounted"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap()
        }
        None => text(t(&format!(
            "keyExposure:row.noKey.{}",
            s(a, "exposure").unwrap_or("hidden")
        )))
        .font(tk.txs(400.0))
        .color(tk.muted_fg)
        .wrap(),
    });
    c
}

/// "Why this matters": which script types put the key on chain when, what each status means,
/// and that the check is local.
fn why(tk: &Tk, p: &Value) -> El {
    let label = t("keyExposure:why.title");
    let checked = p
        .get("coverage")
        .map_or(0, |c| n(c, "transactions_with_graph")) as usize;
    let local = if checked > 0 {
        tc("keyExposure:why.checked", checked, &[])
    } else {
        t("keyExposure:why.local")
    };
    let small = tk.txs(400.0);
    let para = |k: &str| {
        text(t(k))
            .font(tk.tsm(400.0))
            .color(tk.muted_fg)
            .wrap()
            .max_w(tk.r(56.0))
    };
    let table_row = |when: String, types: &str, first: bool| {
        let mut r = row()
            .w_full()
            .px(tk.r(0.75))
            .py(tk.r(0.5))
            .gap(tk.r(0.75))
            .center_y()
            .role("row")
            .child(
                text(when)
                    .font(tk.tsm(500.0))
                    .color(tk.fg)
                    .wrap()
                    .w(tk.r(16.0)),
            )
            .child(
                text(types.to_owned())
                    .font(tk.tsm(400.0).mono())
                    .color(tk.fg)
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
            );
        if !first {
            r = r
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout();
        }
        r
    };
    let table = col()
        .w_full()
        .max_w(tk.r(48.0))
        .radius(tk.r(0.5))
        .border(1.0, tk.border.alpha(tk.border.a * 0.7))
        .border_layout()
        .role("table")
        .label(t("keyExposure:why.tableLabel"))
        .child(
            row()
                .w_full()
                .px(tk.r(0.75))
                .py(tk.r(0.375))
                .gap(tk.r(0.75))
                .fill(tk.muted.alpha(0.35))
                .role("row")
                .child(
                    text(t("keyExposure:why.when"))
                        .font(tk.txs(600.0))
                        .color(tk.muted_fg)
                        .w(tk.r(16.0)),
                )
                .child(
                    text(t("keyExposure:why.types"))
                        .font(tk.txs(600.0))
                        .color(tk.muted_fg),
                ),
        )
        .child(table_row(
            t("keyExposure:why.onReceive"),
            "P2PK, P2TR",
            false,
        ))
        .child(table_row(
            t("keyExposure:why.onSpend"),
            "P2PKH, P2SH, P2SH-P2WPKH, P2WPKH, P2WSH",
            false,
        ));
    col()
        .w_full()
        .gap(tk.r(0.75))
        .child(wallet_ui::dialog_header(
            tk,
            &label,
            &t("keyExposure:why.body"),
        ))
        .child(table)
        .child(para("keyExposure:why.move"))
        .child(para("keyExposure:why.reuse"))
        .child(note(tk, &I::LOCK_KEYHOLE, tk.muted_fg, local))
}
