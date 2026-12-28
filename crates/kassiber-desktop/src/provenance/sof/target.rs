//! Stage 1, `TargetStage`: what needs explaining — the amount, the planned-sale options and
//! exact reference, the paginated transaction picker with its filters, and the historical
//! inbound coverage section.

use rune::{Color, Cx, El, Icon, TextEdit, col, el, row, text};
use serde_json::Value;

use super::kit::{self, emerald};
use super::model;
use crate::app::App;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};
use crate::ui::ic;

pub(super) fn heading(tk: &Tk, title: &str) -> El {
    text(title.to_owned())
        .font(tk.txl(600.0).tracking(-0.4))
        .color(tk.fg)
        .wrap()
        .role("heading")
        .level(1)
}

fn case(a: &mut App) -> &mut super::Case {
    a.provenance.sof.case.as_mut().expect("case")
}

fn edit_amount(a: &mut App) -> &mut TextEdit {
    &mut case(a).amount
}
fn edit_target(a: &mut App) -> &mut TextEdit {
    &mut case(a).target
}
fn edit_destination(a: &mut App) -> &mut TextEdit {
    &mut case(a).planned_destination
}
fn edit_note(a: &mut App) -> &mut TextEdit {
    &mut case(a).planned_note
}
fn edit_search(a: &mut App) -> &mut TextEdit {
    &mut case(a).search
}

pub fn toggle_open(a: &mut App, k: &str) {
    if let Some(c) = a.provenance.sof.case.as_mut()
        && !c.open.remove(k)
    {
        c.open.insert(k.to_owned());
    }
}

pub(super) fn amount_field(c: &super::Case, tk: &Tk) -> El {
    let label = t(if c.purpose == "planned_exchange_sale" {
        "sourceFunds:setup.amountLabelPlanned"
    } else {
        "sourceFunds:setup.amountLabelExisting"
    });
    kit::field(
        tk,
        &label,
        kit::input(
            tk,
            "sof-amount",
            &c.amount,
            &label,
            &t("sourceFunds:case.fullAmount"),
            edit_amount,
            tk.r(2.25),
        ),
    )
}

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let sof = &app.provenance.sof;
    let c = sof.case.as_ref().expect("case");
    let width = super::page::content_width(cx, tk);
    let planned = c.purpose == "planned_exchange_sale";
    let viewport = cx
        .layout_size("app-main")
        .map_or_else(|| crate::shell::window_h(app) - 48.0, |[_, h]| h);
    let compact = viewport < tk.r(52.0);
    let gap = tk.r(if compact { 0.5 } else { 1.0 });
    let mut out = col().w_full().min_w(0.0).gap(gap);
    let mut head = row()
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .justify_between()
        .flex_wrap()
        .child(heading(
            tk,
            &t("sourceFunds:workstation.whatNeedsExplaining"),
        ));
    if !c.selected_target().is_empty() {
        head = head.child(super::page::forward_button(
            tk,
            &t("sourceFunds:journey.resume"),
            !super::selected_tx_id(app).is_empty() && !sof.resolved.fetching(),
        ));
    }
    out = out.child(
        col()
            .key("sof-picker-intro")
            .w_full()
            .gap(tk.r(0.25))
            .child(head)
            .child(
                text(t(if planned {
                    "sourceFunds:purpose.plannedHint"
                } else {
                    "sourceFunds:journey.pickReceipt"
                }))
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap(),
            ),
    );
    // `<details>`: planned sale or transaction reference.
    let open = c.is_open("target-options");
    let mut details = col().child(kit::summary(
        tk,
        "sof-target-options",
        open,
        &t("sourceFunds:journey.targetOptions"),
        tk.tsm(400.0),
        tk.muted_fg,
        |a| toggle_open(a, "target-options"),
    ));
    if open {
        let mut inner = col().w_full().gap(tk.r(1.0)).pt(tk.r(1.0));
        let mut purposes = row().w_full().gap(tk.r(0.5)).flex_wrap();
        for (key, value, label) in [
            (
                "sof-purpose-existing",
                "existing_transaction",
                "sourceFunds:purpose.existing.title",
            ),
            (
                "sof-purpose-planned",
                "planned_exchange_sale",
                "sourceFunds:purpose.planned.title",
            ),
        ] {
            purposes = purposes.child(
                crate::ui::chip_of(tk, "sof-purpose", key, &t(label), c.purpose == value)
                    .on_press(move |a: &mut App| case(a).purpose = value.into()),
            );
        }
        inner = inner.child(purposes);
        if planned {
            let dest_l = t("sourceFunds:setup.exchangeBroker.label");
            let note_l = t("sourceFunds:setup.bankNote.label");
            let f1 = kit::field(
                tk,
                &dest_l,
                kit::input(
                    tk,
                    "sof-planned-dest",
                    &c.planned_destination,
                    &dest_l,
                    &t("sourceFunds:workstation.krakenBitpandaOtcDesk"),
                    edit_destination,
                    tk.r(2.25),
                ),
            );
            let f2 = kit::field(
                tk,
                &note_l,
                kit::input(
                    tk,
                    "sof-planned-note",
                    &c.planned_note,
                    &note_l,
                    &t("sourceFunds:setup.bankNote.placeholder"),
                    edit_note,
                    tk.r(2.25),
                ),
            );
            inner = inner.child(if width >= tk.r(42.) {
                row()
                    .w_full()
                    .gap(tk.r(0.75))
                    .child(f1.w(220.0))
                    .child(f2.grow(1.0).w(0.0))
            } else {
                col().w_full().gap(tk.r(0.75)).child(f1).child(f2)
            });
        }
        let rl = t("sourceFunds:case.targetReference");
        inner = inner.child(kit::field(
            tk,
            &rl,
            kit::input(
                tk,
                "sof-target-ref",
                &c.target,
                &rl,
                &t("sourceFunds:case.targetReferenceHint"),
                edit_target,
                tk.r(2.25),
            ),
        ));
        details = details.child(inner);
    }
    if !c.selected_target().is_empty() && sof.resolved.error() {
        out = out.child(
            text(t("sourceFunds:case.targetUnavailable"))
                .font(tk.tsm(400.0))
                .color(tk.destructive)
                .wrap()
                .role("alert"),
        );
    }
    // Measure the wrapping header and filters independently of the scroll
    // area. Leave room for the coverage toggle even on a long first page.
    let intro = cx
        .layout_size("sof-picker-intro")
        .map_or(tk.r(3.25), |[_, h]| h);
    let controls = cx.layout_size("sof-picker-controls").map_or(
        tk.r(if width >= tk.r(60.) { 2.75 } else { 4.75 }),
        |[_, h]| h,
    );
    let available = viewport - 2.0 * (tk.page_pad() + gap) - intro - controls - tk.r(3.0);
    out = out.child(picker(app, tk, layer, width, details, available, compact));
    if c.next_cursor.is_some() && c.pages_loading {
        out = out.child(
            text(t("sourceFunds:case.loading"))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .role("status"),
        );
    }
    // Historical inbound coverage.
    let cov = sof.coverage.data();
    let summary = match cov {
        Some(d) => tr(
            "sourceFunds:coverage.summary",
            &[
                (
                    "amount",
                    &format!(
                        "{:.8}",
                        model::f(&d["totals"]["buckets"]["fully_traced"], "amount").unwrap_or(0.0)
                    ),
                ),
                (
                    "count",
                    &d["totals"]["tx_count"].as_u64().unwrap_or(0).to_string(),
                ),
            ],
        ),
        None => t("sourceFunds:coverage.summaryEmpty"),
    };
    let mut body = col().w_full().gap(tk.r(1.0));
    if let Some(h) = coverage_hero(app, tk, cov) {
        body = body.child(h);
    }
    body = body.child(coverage_panel(app, tk, cov, sof.coverage.loading(), width));
    out = out.child(optional_section(
        tk,
        "sof-coverage",
        c.show_coverage,
        &I::GIT_BRANCH,
        &t("sourceFunds:coverage.sectionTitle"),
        (cov.is_some() && !app.prefs.hide_sensitive()).then_some(summary),
        |a| case(a).show_coverage ^= true,
        body,
    ));
    out
}

/// Flat disclosure rows keep optional tools out of the main reading order.
#[allow(clippy::too_many_arguments)]
pub fn optional_section(
    tk: &Tk,
    key: &str,
    open: bool,
    glyph: &'static Icon,
    title: &str,
    summary: Option<String>,
    toggle: fn(&mut App),
    body: El,
) -> El {
    let mut texts = col().min_w(0.0).shrink().child(
        text(title.to_owned())
            .font(tk.tsm(500.0))
            .color(tk.fg)
            .wrap(),
    );
    if let Some(s) = &summary {
        texts = texts.child(
            text(s.clone())
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    let trigger = row()
        .key(key.to_owned())
        .w_full()
        .py(tk.r(0.875))
        .hover(crate::ui::button::soft_fill(tk))
        .gap(tk.r(0.75))
        .center_y()
        .justify_between()
        .role("button")
        .label(match &summary {
            Some(s) => format!("{title} {s}"),
            None => title.to_owned(),
        })
        .expanded(open)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(toggle)
        .child(
            row()
                .min_w(0.0)
                .shrink()
                .gap(tk.r(0.5))
                .center_y()
                .child(ic(glyph, tk.r(1.0), tk.fg).a11y_hidden())
                .child(texts),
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
    let mut s = col()
        .w_full()
        .key(format!("{key}-section"))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .border_layout()
        .child(trigger);
    if open {
        s = s.child(col().w_full().pb(tk.r(1.0)).child(body));
    }
    s
}

/// Transaction search and list.
fn picker(
    app: &App,
    tk: &Tk,
    layer: &mut Vec<El>,
    width: f32,
    options: El,
    available: f32,
    compact: bool,
) -> El {
    let sof = &app.provenance.sof;
    let c = sof.case.as_ref().expect("case");
    let open = c.is_open("target-options");
    let wide = width >= tk.r(60.);
    let mut wallet = vec![("all".to_owned(), t("sourceFunds:filters.wallet.all"), false)];
    let names: Vec<String> = match app.provenance.sof.wallets.data() {
        Some(d) => model::unique_sorted(
            model::arr(d, "wallets")
                .iter()
                .map(|w| model::s(w, "label").to_owned()),
        ),
        None => model::unique_sorted(c.pages.iter().map(model::tx_wallet)),
    };
    wallet.extend(names.into_iter().map(|n| (n.clone(), n, false)));
    let wallet_sel = kit::select(
        app,
        tk,
        layer,
        "f-wallet",
        &t("sourceFunds:filters.wallet.ariaLabel"),
        wallet,
        &c.filters.wallet,
        "",
        tk.r(2.0),
        |a, v| case(a).filters.wallet = v.to_owned(),
    );
    let search_l = t("sourceFunds:workstation.searchTxidWalletNote");
    let search = kit::search_input(
        tk,
        "sof-search",
        &c.search,
        &search_l,
        &search_l,
        edit_search,
    );
    let mut bar = row()
        .w_full()
        .flex_wrap()
        .gap(tk.r(0.5))
        .child(col().w(tk.r(13.5)).child(wallet_sel))
        .child(if !wide {
            col().grow(1.0).min_w(220.0).child(search)
        } else {
            col().w(tk.r(17.0)).child(search)
        })
        .child(filters_menu(app, tk, layer));
    if c.filters.active() || !c.search.text.is_empty() {
        bar = bar.child(
            button(
                tk,
                "sof-filters-clear",
                Variant::Link,
                Size::Sm,
                Some(&I::X),
                &t("sourceFunds:filters.clear"),
                true,
            )
            .on_press(|a: &mut App| {
                let c = case(a);
                c.search = TextEdit::new("");
                c.filters = model::Filters::default();
            }),
        );
    }
    let mut head = col()
        .key("sof-picker-controls")
        .w_full()
        .gap(tk.r(0.75))
        .pb(tk.r(0.75));
    head = head.child(if wide && !open {
        row()
            .w_full()
            .gap(tk.r(0.75))
            .center_y()
            .justify_between()
            .child(bar.grow(1.0).w(0.0).min_w(0.0))
            .child(options.shrink())
    } else {
        col()
            .w_full()
            .gap(tk.r(0.75))
            .child(bar)
            .child(options.w_full())
    });
    let mut list = col().w_full().key("sof-picker").child(head);
    if c.pages_error {
        list = list.child(
            text(t("sourceFunds:case.transactionsError"))
                .font(tk.tsm(400.0))
                .color(tk.destructive)
                .wrap()
                .padding(tk.r(0.75))
                .role("alert"),
        );
    }
    let visible = c
        .pages
        .iter()
        .filter(|r| c.filters.flow != "receipts" || model::has_movement(r))
        .collect::<Vec<_>>();
    let md = width >= tk.r(46.);
    if md {
        // The table kit's header band and labels.
        use crate::ui::table as tb;
        let mut title = t(if c.pages_receipts {
            "sourceFunds:filters.direction.receipts"
        } else {
            "sourceFunds:transactionRow.header.transaction"
        });
        if !visible.is_empty() {
            let more = if c.next_cursor.is_some() { "+" } else { "" };
            title.push_str(&format!(" ({}{more})", visible.len()));
        }
        list = list.child(
            tb::head(tk)
                .h(tk.r(tb::HEAD_H))
                .px(tk.r(0.75))
                .gap(tk.r(0.75))
                .center_y()
                .child(
                    row()
                        .grow(1.0)
                        .w(0.0)
                        .min_w(0.0)
                        .child(tb::th_text(tk, title)),
                )
                .child(
                    row()
                        .w(110.0)
                        .child(tb::th_text(tk, t("sourceFunds:transactionRow.date"))),
                )
                .child(
                    row()
                        .w(175.0)
                        .justify_end()
                        .child(tb::th_text(tk, t("sourceFunds:sourceOrGap.amount"))),
                )
                .child(el().w(tk.r(2.0)).a11y_hidden()),
        );
    }
    let body = if visible.is_empty() && c.next_cursor.is_none() {
        col().w_full().padding(tk.r(0.75)).child(kit::empty_state(
            tk,
            t(if c.pages_loading {
                "sourceFunds:case.loading"
            } else if c.filters.flow == "receipts" {
                "sourceFunds:journey.noReceipts"
            } else {
                "sourceFunds:setup.noMatches"
            }),
        ))
    } else {
        let selected = c.selected_target();
        let hidden = app.prefs.hide_sensitive();
        let mut rows = col().w_full();
        let n = visible.len();
        for (i, r) in visible.into_iter().enumerate() {
            rows = rows.child(target_row(
                tk,
                r,
                model::tx_ref(r) == selected,
                c.pages_receipts,
                md,
                compact,
                hidden,
                i + 1 == n,
            ));
        }
        if c.next_cursor.is_some() {
            // The next transactions load as the list's end scrolls into view.
            rows = rows.child(crate::ui::more::end_in(
                "sof-targets",
                c.pages.len(),
                targets_at_end,
                super::load_more,
            ));
        }
        rows
    };
    let header = if md {
        tk.r(crate::ui::table::HEAD_H)
    } else {
        0.0
    };
    let scroll = col()
        .w_full()
        .max_h((available - header).max(tk.r(12.0)))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(body);
    list.child(if c.next_cursor.is_some() {
        crate::ui::more::watch(scroll, targets_at_end, super::load_more)
    } else {
        scroll
    })
}

fn targets_at_end(a: &mut App) -> &mut bool {
    &mut a.provenance.sof.targets_at_end
}

/// The Filters menu: a toolbar trigger with the number of set filters in its label, and one
/// submenu per filter (its current choice as the row's description), as Activity has it.
fn filters_menu(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    use crate::ui::kit_menu::{Entry, Item};
    let sof = &app.provenance.sof;
    let c = sof.case.as_ref().expect("case");
    let fl = &c.filters;
    let open = matches!(sof.popup, Some(super::Popup::Filters(_)));
    if open {
        let sub = match sof.popup {
            Some(super::Popup::Filters(s)) => s,
            _ => None,
        };
        let o = |v: &str, l: String| (v.to_owned(), l);
        let direction = vec![
            o("receipts", t("sourceFunds:filters.direction.receipts")),
            o("all", t("sourceFunds:filters.direction.all")),
            o("incoming", t("sourceFunds:filters.direction.external")),
            o("outgoing", t("sourceFunds:filters.direction.outflows")),
            o("transfer", t("sourceFunds:filters.direction.transfers")),
            o("swap", t("sourceFunds:filters.direction.swaps")),
        ];
        let date = vec![
            o("all", t("sourceFunds:filters.date.all")),
            o("today", t("sourceFunds:filters.date.today")),
            o("yesterday", t("sourceFunds:filters.date.yesterday")),
            o("7days", t("sourceFunds:filters.date.last7days")),
            o("30days", t("sourceFunds:filters.date.last30days")),
            o("older", t("sourceFunds:filters.date.older")),
        ];
        let status = vec![
            o("all", t("sourceFunds:filters.status.all")),
            o("completed", t("sourceFunds:filters.status.confirmed")),
            o("pending", t("sourceFunds:filters.status.pending")),
            o("review", t("sourceFunds:filters.status.review")),
        ];
        let mut network = vec![o("all", t("sourceFunds:filters.network.all"))];
        network.extend(
            ["on-chain", "lightning", "liquid", "exchange"]
                .iter()
                .map(|n| o(n, (*n).to_owned())),
        );
        let mut asset = vec![o("all", t("sourceFunds:filters.asset.all"))];
        asset.extend(["BTC", "LBTC"].iter().map(|n| o(n, (*n).to_owned())));
        type Set = fn(&mut App, &str);
        /// (submenu name, label, options as (value, label), current value, setter).
        type Group<'a> = (&'static str, String, Vec<(String, String)>, &'a str, Set);
        let groups: [Group<'_>; 5] = [
            (
                "flow",
                t("sourceFunds:filters.direction.label"),
                direction,
                &fl.flow,
                |a, v| case(a).filters.flow = v.to_owned(),
            ),
            (
                "date",
                t("sourceFunds:filters.date.label"),
                date,
                &fl.date,
                |a, v| case(a).filters.date = v.to_owned(),
            ),
            (
                "status",
                t("sourceFunds:filters.status.label"),
                status,
                &fl.status,
                |a, v| case(a).filters.status = v.to_owned(),
            ),
            (
                "network",
                t("sourceFunds:filters.network.label"),
                network,
                &fl.network,
                |a, v| case(a).filters.network = v.to_owned(),
            ),
            (
                "asset",
                t("sourceFunds:filters.asset.label"),
                asset,
                &fl.asset,
                |a, v| case(a).filters.asset = v.to_owned(),
            ),
        ];

        let mut entries = Vec::new();
        for (name, label, options, current, set) in groups.iter() {
            let (name, set) = (*name, *set);
            let shown = options
                .iter()
                .find(|(v, _)| v == current)
                .map(|(_, l)| l.clone())
                .unwrap_or_default();
            let items = options
                .iter()
                .map(|(v, l)| {
                    let v = v.clone();
                    Entry::Item(
                        Item::new(l.clone())
                            .revealed(crate::ui::oneline::Cut::Middle)
                            .checked(&v == current)
                            .on_select(move |a: &mut App| {
                                set(a, &v);
                                a.provenance.sof.popup = Some(super::Popup::Filters(None));
                            }),
                    )
                })
                .collect();
            entries.push(Entry::Item(
                Item::new(label.clone()).description(shown).submenu(
                    items,
                    sub == Some(name),
                    move |a: &mut App| {
                        a.provenance.sof.popup = Some(super::Popup::Filters(Some(name)))
                    },
                    |a: &mut App| a.provenance.sof.popup = Some(super::Popup::Filters(None)),
                ),
            ));
        }
        crate::ui::kit_menu::mount(
            tk,
            layer,
            "sof-filters-menu",
            "sof-filters",
            rune_kit::Placement::BottomEnd,
            4.0,
            tk.r(15.0),
            entries,
            std::rc::Rc::new(|a: &mut App| a.provenance.sof.popup = None),
        );
    }
    let set_count = fl.selection_count() - usize::from(fl.wallet != "all");
    let label = t("sourceFunds:filters.title");
    let label = if set_count > 0 {
        format!("{label} ({set_count})")
    } else {
        label
    };
    let b = crate::ui::button::trigger(
        tk,
        "sof-filters",
        Some(&I::SLIDERS_HORIZONTAL),
        &label,
        true,
    );
    crate::ui::popup::trigger(b, crate::ui::popup::Kind::Menu, open, |a: &mut App| {
        let open = matches!(a.provenance.sof.popup, Some(super::Popup::Filters(_)));
        a.provenance.sof.popup = if open {
            None
        } else {
            Some(super::Popup::Filters(None))
        };
    })
}

/// Keep the same identity from the picker through the journal check and both report views.
pub(super) fn transaction_heading(r: &Value, receipts: bool) -> (String, Option<String>) {
    let txid = model::first(r, &["external_id", "externalId", "id"]);
    let counter = model::first(r, &["counter", "description", "note"]);
    let wallet = model::tx_wallet(r);
    if receipts && model::tx_flow(r) != "swap" {
        // A journal rebuild may add a sending wallet. The destination remains
        // the same, and a counterparty label is never proof of a sender.
        let pair = &r["pair"];
        if pair["type"] == "transfer" {
            let from = model::s(pair, "outWallet");
            let to = model::s(pair, "inWallet");
            if !to.is_empty() {
                return (
                    tr("sourceFunds:journey.receivedAt", &[("wallet", to)]),
                    (!from.is_empty())
                        .then(|| tr("sourceFunds:journey.sentFrom", &[("wallet", from)])),
                );
            }
        } else {
            return (
                tr("sourceFunds:journey.receivedAt", &[("wallet", &wallet)]),
                (!counter.is_empty() && counter != txid && counter != wallet)
                    .then(|| counter.to_owned()),
            );
        }
    }
    if r["pair"]["type"] == "transfer" {
        (crate::transactions::model::Row::parse(r).title(), None)
    } else if counter.is_empty() || counter == txid {
        let flow = t(&format!("sourceFunds:flow.{}", model::tx_flow(r)));
        (format!("{flow} · {wallet}"), None)
    } else {
        (counter.to_owned(), (counter != wallet).then_some(wallet))
    }
}

fn target_identity(r: &Value, receipts: bool, hidden: bool) -> (String, String) {
    if hidden {
        return ("••••".into(), String::new());
    }
    let (desc, context) = transaction_heading(r, receipts);
    let desc = crate::txdetail::graph::route::arrows(&desc);
    let context = context.map(|c| crate::txdetail::graph::route::arrows(&c));
    let short = model::short_id(model::first(r, &["external_id", "externalId", "id"]));
    let meta = context.map_or_else(|| short.clone(), |w| format!("{w} · {short}"));
    (desc, meta)
}

#[allow(clippy::too_many_arguments)]
fn target_row(
    tk: &Tk,
    r: &Value,
    active: bool,
    receipts: bool,
    md: bool,
    compact: bool,
    hidden: bool,
    last: bool,
) -> El {
    let receipt = receipts && model::tx_flow(r) != "swap";
    let flow = if receipt {
        "incoming"
    } else {
        model::tx_flow(r)
    };
    let direction = crate::transactions::model::Flow::parse(flow)
        .unwrap_or(crate::transactions::model::Flow::Transfer);
    // A receiving leg can be an internal transfer, so keep its amount neutral.
    let amount_ink = if receipt {
        tk.fg
    } else {
        crate::transactions::amount_color(tk, direction)
    };
    let id = model::tx_ref(r);
    let (desc, meta) = target_identity(r, receipts, hidden);
    let date = model::tx_date(r);
    let amount = model::tx_signed_amount(r);
    let quantity = super::statement::number(
        if receipt {
            amount.trim_start_matches('+')
        } else {
            &amount
        },
        hidden,
    );
    let row_name = format!("{desc} {meta} {date} {quantity}");
    // The table kit's leading slot: the direction glyph on its tinted 1.5 rem tile.
    use crate::ui::table as tb;
    let icon_box = crate::transactions::flow_tile(tk, direction);
    let main = row()
        .min_w(0.0)
        .gap(tk.r(tb::LEAD_GAP))
        .center_y()
        .child(icon_box)
        .child(
            col()
                .min_w(0.0)
                .shrink()
                .gap(tk.r(if compact { 0.0 } else { 0.125 }))
                .child(tb::cell_text(desc, tk.tsm(500.0), tk.fg).truncate_middle())
                .child(tb::cell_text(meta, tk.txs(400.0), tk.muted_fg).truncate_middle()),
        );
    let amount = tb::num(tk, quantity, amount_ink, hidden);
    let date = text(date).font(tk.tsm(400.0)).color(tk.muted_fg);
    let sel_id = id.clone();
    let mut button = row()
        .key(format!("sof-row-{id}"))
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .px(tk.r(0.75))
        .py(tk.r(if compact { 0.25 } else { 0.5 }))
        .gap(tk.r(0.75))
        .center_y()
        .role("button")
        .label(row_name)
        .checked(active)
        .focusable(true)
        .on_press(move |a: &mut App| super::select_row(a, &sel_id));
    button = if md {
        button
            .child(main.grow(1.0).w(0.0))
            .child(row().w(110.0).child(date))
            .child(row().w(175.0).justify_end().child(amount))
    } else {
        button.child(
            col().w_full().gap(tk.r(0.375)).child(main.w_full()).child(
                row()
                    .w_full()
                    .justify_between()
                    .center_y()
                    .child(date)
                    .child(amount),
            ),
        )
    };
    let open_id = id.clone();
    let eye_l = t("sourceFunds:workstation.viewTransactionDetails");
    // The row's own cell (a hairline before it) around the shared ghost icon button.
    let eye = row()
        .w(tk.r(2.75))
        .h_full()
        .center()
        .border_sides([0.0, 0.0, 0.0, 1.0], tk.border)
        .border_layout()
        .child(
            crate::ui::button::icon_button(
                tk,
                format!("sof-row-eye-{id}"),
                Variant::Ghost,
                tk.r(1.75),
                &I::EYE,
                tk.r(0.875),
                eye_l,
            )
            .help(t("sourceFunds:workstation.viewDetails"))
            .on_press(move |a: &mut App| super::open_tx(a, &open_id)),
        );
    let mut r = row()
        .w_full()
        .items_stretch()
        .hover(tk.muted.alpha(0.35))
        .child(button)
        .child(eye);
    if active {
        // The table kit's selected row.
        r = r.fill(tk.muted.alpha(0.6)).hover(tk.muted.alpha(0.6));
    }
    if !last {
        r = r
            .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
            .border_layout();
    }
    r
}

// ---- Coverage ---------------------------------------------------------------------------------

fn bucket_bar(name: &str) -> Color {
    match name {
        "fully_traced" => emerald().c500,
        "attested" => kit::sky().c500,
        "unattributed" => kit::orange().c500,
        "in_review" => kit::amber().c500,
        "untraced" => kit::rose().c500,
        _ => Color::TRANSPARENT,
    }
}

fn bucket_tone(tk: &Tk, name: &str) -> Color {
    match name {
        "fully_traced" => kit::ink(tk, &emerald()),
        "attested" => kit::ink(tk, &kit::sky()),
        "unattributed" => kit::ink(tk, &kit::orange()),
        "in_review" => kit::ink(tk, &kit::amber()),
        "untraced" => kit::ink(tk, &kit::rose()),
        _ => tk.muted_fg,
    }
}

/// `TracedCoverageHero`.
fn coverage_hero(app: &App, tk: &Tk, cov: Option<&Value>) -> Option<El> {
    // The bar lengths and their tooltips reveal the same shares as the legend.
    if app.prefs.hide_shares() {
        return None;
    }
    let cov = cov?;
    let totals = &cov["totals"];
    let count = totals["tx_count"].as_u64().unwrap_or(0);
    if count == 0 {
        return None;
    }
    let total = model::f(totals, "amount").unwrap_or(0.0);
    let pct = |n: &str| {
        if total > 0.0 {
            model::f(&totals["buckets"][n], "amount").unwrap_or(0.0) / total * 100.0
        } else {
            0.0
        }
    };
    let mut legend = row().shrink().gap(tk.r(1.0)).flex_wrap();
    for name in model::COVERAGE_BUCKETS {
        if *name != "fully_traced"
            && model::f(&totals["buckets"][*name], "amount").unwrap_or(0.0) <= 0.0
        {
            continue;
        }
        let sw = if *name == "not_classified" {
            tk.muted_fg.alpha(0.4)
        } else {
            bucket_bar(name)
        };
        legend = legend.child(
            row()
                .gap(tk.r(0.375))
                .center_y()
                .child(
                    el().size(tk.r(0.625), tk.r(0.625))
                        .radius(2.0)
                        .fill(sw)
                        .a11y_hidden(),
                )
                .child(
                    text(t(&format!("sourceFunds:coverageBucket.{name}")))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                )
                .child(
                    text(format!("{:.1}%", pct(name)))
                        .font(tk.txs(500.0))
                        .color(bucket_tone(tk, name)),
                ),
        );
    }
    let mut bar = row()
        .w_full()
        .h(tk.r(0.625))
        .radius(tk.r(0.3125))
        .clip_rounded(tk.r(0.3125))
        .fill(tk.muted);
    for name in model::COVERAGE_BUCKETS {
        let p = pct(name);
        if p > 0.0 {
            let fill = if *name == "not_classified" {
                tk.muted_fg.alpha(0.4)
            } else {
                bucket_bar(name)
            };
            bar = bar.child(
                el().w_frac((p / 100.0) as f32)
                    .h_full()
                    .fill(fill)
                    .help(format!(
                        "{}: {p:.1}%",
                        t(&format!("sourceFunds:coverageBucket.{name}"))
                    )),
            );
        }
    }
    let mut body = col()
        .w_full()
        .child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .center_y()
                .justify_between()
                .flex_wrap()
                .child(
                    col()
                        .shrink()
                        .child(
                            text(t("sourceFunds:workstation.inboundHistoryTraced").to_uppercase())
                                .font(tk.txs(400.0).tracking(0.3))
                                .color(tk.muted_fg),
                        )
                        .child(
                            row()
                                .mt(2.0)
                                .gap(tk.r(0.5))
                                .items_end()
                                .child(
                                    text(format!("{:.1}%", pct("fully_traced")))
                                        .font(kit::tnum(tk.px(tk.r(1.875), 600.0).mono()))
                                        .color(kit::ink(tk, &emerald())),
                                )
                                .child(
                                    text(tr(
                                        "sourceFunds:case.fullyTraced",
                                        &[("count", &count.to_string())],
                                    ))
                                    .font(tk.tsm(400.0))
                                    .color(tk.muted_fg)
                                    .wrap()
                                    .shrink(),
                                ),
                        ),
                )
                .child(legend),
        )
        .child(bar.mt(tk.r(0.75)))
        .child(
            text(tr(
                "sourceFunds:case.attested",
                &[("percent", &format!("{:.1}", pct("attested")))],
            ))
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .wrap()
            .mt(tk.r(0.5)),
        );
    if cov["truncation"]["truncated"].as_bool() == Some(true) {
        body = body.child(
            text(tr(
                "sourceFunds:case.partialCoverage",
                &[
                    ("shown", &count.to_string()),
                    (
                        "total",
                        &cov["truncation"]["inbound_total_count"]
                            .as_u64()
                            .unwrap_or(0)
                            .to_string(),
                    ),
                ],
            ))
            .font(tk.txs(400.0))
            .color(kit::ink(tk, &kit::amber()))
            .mt(tk.r(0.25)),
        );
    }
    Some(
        crate::ui::surface(tk)
            .w_full()
            .padding(tk.r(1.0))
            .child(body),
    )
}

/// `CoveragePanel`: six buckets, amount and share each.
fn coverage_panel(app: &App, tk: &Tk, cov: Option<&Value>, loading: bool, width: f32) -> El {
    let Some(cov) = cov else {
        return kit::empty_state(
            tk,
            t(if loading {
                "sourceFunds:workstation.computingCoverage"
            } else {
                "sourceFunds:coverage.noInbound"
            }),
        );
    };
    let totals = &cov["totals"];
    let count = totals["tx_count"].as_u64().unwrap_or(0);
    if count == 0 {
        return kit::empty_state(tk, t("sourceFunds:coverage.noInbound"));
    }
    let total = model::f(totals, "amount").unwrap_or(0.0);
    let hidden = app.prefs.hide_sensitive();
    let mut out = col().w_full().gap(tk.r(0.75));
    if cov["truncation"]["truncated"].as_bool() == Some(true) {
        let raw = tr(
            "sourceFunds:coverage.truncated",
            &[
                ("shown", &count.to_string()),
                (
                    "total",
                    &cov["truncation"]["inbound_total_count"]
                        .as_u64()
                        .unwrap_or(0)
                        .to_string(),
                ),
                (
                    "notClassified",
                    &cov["truncation"]["not_classified_count"]
                        .as_u64()
                        .unwrap_or(0)
                        .to_string(),
                ),
            ],
        );
        let plain = raw.replace("<0>", "").replace("</0>", "");
        let a = kit::amber();
        out = out.child(
            kit::notice_box(tk, kit::notice(tk, &a, a.c900, a.c100)).child(
                text(plain)
                    .font(tk.txs(400.0))
                    .color(if tk.dark { a.c100 } else { a.c900 })
                    .wrap(),
            ),
        );
    }
    let mut cells = vec![];
    for name in model::COVERAGE_BUCKETS {
        let b = &totals["buckets"][*name];
        let amount = model::f(b, "amount").unwrap_or(0.0);
        let n = b["tx_count"].as_u64().unwrap_or(0);
        let pct = if total > 0.0 {
            amount / total * 100.0
        } else {
            0.0
        };
        cells.push(
            col()
                .gap(tk.r(0.25))
                .child(
                    text(t(&format!("sourceFunds:coverageBucket.{name}")).to_uppercase())
                        .font(tk.txs(400.0).tracking(0.3))
                        .color(tk.fg.alpha(0.7))
                        .wrap(),
                )
                .child(crate::ui::sensitive(
                    format!("{amount:.8}"),
                    tk.tlg(600.0),
                    bucket_tone(tk, name),
                    hidden,
                ))
                .child(
                    text(if app.prefs.hide_shares() {
                        format!("{n} tx")
                    } else {
                        format!("{n} tx · {pct:.1}%")
                    })
                    .font(tk.txs(400.0))
                    .color(tk.fg.alpha(0.8)),
                ),
        );
    }
    out.child(kit::grid(
        tk,
        if width >= tk.r(68.) {
            6
        } else if width >= tk.r(36.) {
            3
        } else if width >= tk.r(25.) {
            2
        } else {
            1
        },
        tk.r(1.0),
        cells,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn coverage_respects_amount_and_share_privacy_on_screen_and_in_accessibility() {
        use crate::app::Privacy;
        let size = (480., 960.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "coverage",
            size,
            crate::app::tests::quiet_app,
            |app: &App, _| {
                let tk = app.tk();
                let data = json!({"totals":{"amount":10,"tx_count":2,"buckets":{
                    "fully_traced":{"amount":3.125,"tx_count":1},
                    "untraced":{"amount":6.875,"tx_count":1}
                }}});
                col()
                    .w_full()
                    .children(coverage_hero(app, &tk, Some(&data)))
                    .child(coverage_panel(app, &tk, Some(&data), false, 480.))
            },
        ))
        .headless_runtime(size, rune::Env::new(true, 1.));
        for mode in [Privacy::Normal, Privacy::HideAmounts, Privacy::HideAll] {
            rt.update(|app, _| app.prefs.privacy = mode);
            rt.frame(1. / 60.);
            let tree = rt.accessibility_json().to_string();
            let elements = rt.elements();
            for (value, visible) in [
                ("3.12500000", mode == Privacy::Normal),
                ("%", mode != Privacy::HideAll),
            ] {
                assert_eq!(tree.contains(value), visible, "{mode:?} {value}");
                assert_eq!(
                    elements
                        .iter()
                        .any(|e| e.text.as_deref().is_some_and(|s| s.contains(value))),
                    visible,
                    "{mode:?} {value}"
                );
            }
        }
    }

    #[test]
    fn picker_shows_the_id_once_and_masks_both_title_and_wallet() {
        let id = "a".repeat(64);
        let mut row = json!({"external_id": id, "wallet": "Reserve"});
        for title in ["", &id, "Invoice"] {
            row["description"] = json!(title);
            let (desc, meta) = target_identity(&row, false, false);
            assert!(!desc.contains(&id));
            assert!(meta.contains(&model::short_id(&id)));
            for receipts in [true, false] {
                assert_eq!(
                    target_identity(&row, receipts, true),
                    ("••••".into(), String::new())
                );
            }
        }
    }

    #[test]
    fn receiving_wallet_stays_the_heading_after_journal_processing() {
        let payment = json!({"account":"Exchange C","counter":"Strike","amountSat":123});
        let paired = json!({"account":"cold -> Exchange C","internal":true,"amountSat":0,
            "pair":{"type":"transfer","outWallet":"cold","inWallet":"Exchange C","inAmountSat":123}});
        let (heading, detail) = transaction_heading(&payment, true);
        assert!(heading.contains("Exchange C"));
        assert_eq!(detail.as_deref(), Some("Strike"));
        let (rebuilt, context) = transaction_heading(&paired, true);
        assert_eq!(heading, rebuilt);
        assert!(context.unwrap().contains("cold"));
        // Unfiltered lists can also contain the sending leg.
        assert_ne!(transaction_heading(&paired, false).0, heading);
    }
}
