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

/// `StageHeader`: `border-b pb-4`, an `h2` (`text-lg font-semibold tracking-tight`), the lede.
pub fn stage_header(tk: &Tk, title: &str, lede: &str, actions: Option<El>) -> El {
    let texts = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(tk.r(0.125))
        .child(
            text(title.to_owned())
                .font(tk.tlg(600.0).tracking(-0.45))
                .color(tk.fg)
                .role("heading")
                .level(2),
        )
        .child(
            text(lede.to_owned())
                .font(tk.tsm(400.0))
                .color(tk.muted_fg)
                .wrap()
                .max_w(tk.r(42.0)),
        );
    let mut r = row()
        .w_full()
        .pb(tk.r(1.0))
        .gap(tk.r(0.75))
        .items_start()
        .justify_between()
        .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
        .border_layout()
        .child(texts);
    if let Some(a) = actions {
        r = r.child(a);
    }
    r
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

/// `PurposeButton`. Stays special: a choice card (a title over a description), not a button.
fn purpose(
    tk: &Tk,
    key: &str,
    active: bool,
    title: String,
    body: String,
    value: &'static str,
) -> El {
    col()
        .key(key.to_owned())
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .px(tk.r(0.75))
        .py(tk.r(0.75))
        .gap(tk.r(0.25))
        .radius(tk.r(0.375))
        .border(1.0, if active { tk.primary } else { tk.border })
        .border_layout()
        .fill(if active {
            tk.primary.alpha(0.05)
        } else {
            Color::TRANSPARENT
        })
        .hover(if active {
            tk.primary.alpha(0.05)
        } else {
            tk.muted.alpha(0.6)
        })
        .role("button")
        .label(title.clone())
        .checked(active)
        .focusable(true)
        .on_press(move |a: &mut App| case(a).purpose = value.to_owned())
        .child(text(title).font(tk.tsm(600.0)).color(tk.fg))
        .child(text(body).font(tk.txs(400.0)).color(tk.muted_fg).wrap())
}

pub fn view(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> El {
    let sof = &app.provenance.sof;
    let c = sof.case.as_ref().expect("case");
    let ww = crate::reports::ledger::common::win_w(app, cx);
    let planned = c.purpose == "planned_exchange_sale";
    let target_label = t(if planned {
        "sourceFunds:setup.targetLabelPlanned"
    } else {
        "sourceFunds:setup.targetLabelExisting"
    });
    let amount_label = t(if planned {
        "sourceFunds:setup.amountLabelPlanned"
    } else {
        "sourceFunds:setup.amountLabelExisting"
    });
    let mut out = col()
        .w_full()
        .min_w(0.0)
        .gap(tk.r(1.25))
        .child(stage_header(
            tk,
            &t("sourceFunds:workstation.whatNeedsExplaining"),
            &t("sourceFunds:workstation.everyDossierIsAnchoredTo"),
            None,
        ));
    if !c.selected_target().is_empty() {
        out = out.child(kit::field(
            tk,
            &amount_label,
            kit::input(
                tk,
                "sof-amount",
                &c.amount,
                &amount_label,
                &t("sourceFunds:case.fullAmount"),
                edit_amount,
                tk.r(2.25),
            ),
        ));
    }
    // `<details>`: planned sale or transaction reference.
    let open = c.is_open("target-options");
    let mut details = col()
        .w_full()
        .padding(tk.r(0.75))
        .radius(tk.r(0.5))
        .border(1.0, tk.border)
        .border_layout()
        .child(kit::summary(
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
        let buttons = vec![
            purpose(
                tk,
                "sof-purpose-planned",
                planned,
                t("sourceFunds:purpose.planned.title"),
                t("sourceFunds:purpose.planned.body"),
                "planned_exchange_sale",
            ),
            purpose(
                tk,
                "sof-purpose-existing",
                !planned,
                t("sourceFunds:purpose.existing.title"),
                t("sourceFunds:purpose.existing.body"),
                "existing_transaction",
            ),
        ];
        inner = inner.child(if ww >= 768.0 {
            row().w_full().gap(tk.r(0.75)).children(buttons)
        } else {
            col().w_full().gap(tk.r(0.75)).children(buttons)
        });
        if planned {
            inner = inner.child(
                row()
                    .w_full()
                    .gap(tk.r(0.5))
                    .items_start()
                    .px(tk.r(0.75))
                    .py(tk.r(0.625))
                    .radius(tk.r(0.375))
                    .border(1.0, tk.border)
                    .border_layout()
                    .fill(tk.muted.alpha(0.3))
                    .child(
                        ic(&I::INFO, tk.r(1.0), tk.muted_fg.alpha(0.7))
                            .mt(2.0)
                            .a11y_hidden(),
                    )
                    .child(
                        text(t("sourceFunds:purpose.plannedHint"))
                            .font(tk.tsm(400.0))
                            .color(tk.muted_fg)
                            .wrap()
                            .shrink(),
                    ),
            );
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
            inner = inner.child(if ww >= 768.0 {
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
    out = out.child(details);
    if !c.selected_target().is_empty() && sof.resolved.error() {
        out = out.child(
            text(t("sourceFunds:case.targetUnavailable"))
                .font(tk.tsm(400.0))
                .color(tk.destructive)
                .wrap()
                .role("alert"),
        );
    }
    out = out.child(picker(app, tk, layer, ww, &target_label));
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
    body = body.child(coverage_panel(app, tk, cov, sof.coverage.loading()));
    out = out.child(optional_section(
        tk,
        "sof-coverage",
        c.show_coverage,
        &I::GIT_BRANCH,
        &t("sourceFunds:coverage.sectionTitle"),
        Some(summary),
        |a| case(a).show_coverage ^= true,
        body,
    ));
    out
}

/// `OptionalSection`: a `kb-surface-inset` collapsible whose trigger names it and summarizes.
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
    let mut texts = col()
        .min_w(0.0)
        .shrink()
        .child(text(title.to_owned()).font(tk.tsm(600.0)).color(tk.fg));
    if let Some(s) = &summary {
        texts = texts.child(
            text(s.clone())
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .truncate(),
        );
    }
    let trigger = row()
        .key(key.to_owned())
        .w_full()
        .px(tk.r(1.0))
        .py(tk.r(0.75))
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
    let mut s = kit::inset(tk).key(format!("{key}-section")).child(trigger);
    if open {
        s = s.child(
            col()
                .w_full()
                .padding(tk.r(1.0))
                .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
                .border_layout()
                .child(body),
        );
    }
    s
}

/// The transaction picker (`kb-surface-inset overflow-hidden`).
fn picker(app: &App, tk: &Tk, layer: &mut Vec<El>, ww: f32, target_label: &str) -> El {
    let sof = &app.provenance.sof;
    let c = sof.case.as_ref().expect("case");
    let wide = ww >= tk.r(64.);
    // One line: what the list is and how much of it is loaded, then the search, Filters (a
    // menu, as on Activity and Transactions) and Clear. The filters used to sit open as six
    // selects under the search.
    let title = row()
        .min_w(0.0)
        .gap(tk.r(0.5))
        .items_end()
        .flex_wrap()
        .child(
            text(target_label.to_owned())
                .font(tk.tsm(500.0))
                .color(tk.fg),
        )
        .child(
            text(tr(
                "sourceFunds:case.loadedTransactions",
                &[("count", &c.pages.len().to_string())],
            ))
            .font(tk.txs(400.0))
            .color(tk.muted_fg),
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
        .gap(tk.r(0.5))
        .center_y()
        .child(if wide {
            col().w(tk.r(15.0)).child(search)
        } else {
            col().grow(1.0).w(0.0).min_w(0.0).child(search)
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
    let head = if wide {
        row()
            .w_full()
            .padding(tk.r(0.75))
            .gap(tk.r(0.75))
            .center_y()
            .justify_between()
            .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
            .border_layout()
            .child(title.shrink())
            .child(bar)
    } else {
        col()
            .w_full()
            .padding(tk.r(0.75))
            .gap(tk.r(0.5))
            .border_sides([0.0, 0.0, 1.0, 0.0], tk.border)
            .border_layout()
            .child(title)
            .child(bar.w_full())
    };
    let mut list = kit::inset(tk)
        .key("sof-picker")
        .clip_rounded(tk.r(0.5))
        .child(head);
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
    let md = ww >= tk.r(56.);
    if md {
        // The table kit's header band and labels.
        use crate::ui::table as tb;
        list = list.child(
            tb::transaction_head(tk)
                .px(tk.r(0.75))
                .gap(tk.r(0.75))
                .child(row().grow(1.0).w(0.0).min_w(0.0).child(tb::th_text(
                    tk,
                    t("sourceFunds:transactionRow.header.transaction"),
                )))
                .child(
                    row()
                        .w(tk.r(10.))
                        .justify_end()
                        .child(tb::th_text(tk, t("sourceFunds:sourceOrGap.amount"))),
                )
                .child(
                    row()
                        .w(tk.r(10.))
                        .child(tb::th_text(tk, t("sourceFunds:fallback.wallet"))),
                )
                .child(
                    row()
                        .w(tk.r(8.5))
                        .justify_end()
                        .child(tb::th_text(tk, t("sourceFunds:transactionRow.header.flow"))),
                )
                .child(el().w(tk.r(2.)).a11y_hidden()),
        );
    }
    let body = if c.pages.is_empty() {
        col()
            .w_full()
            .padding(tk.r(0.75))
            .child(kit::empty_state(tk, t("sourceFunds:setup.noMatches")))
    } else {
        let selected = c.selected_target();
        let hidden = app.prefs.hide_sensitive();
        let mut rows = col().w_full();
        let n = c.pages.len();
        for (i, r) in c.pages.iter().enumerate() {
            rows = rows.child(target_row(
                tk,
                r,
                model::tx_ref(r) == selected,
                md,
                hidden,
                i + 1 == n,
            ));
        }
        if c.next_cursor.is_some() {
            // The next transactions load as the list's end scrolls into view.
            rows = rows.child(crate::ui::more::end_in(
                "sof-targets",
                n,
                targets_at_end,
                super::load_more,
            ));
        }
        rows
    };
    let scroll = col()
        .w_full()
        .max_h(430.0)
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
            o("all", t("sourceFunds:filters.direction.all")),
            o("incoming", t("sourceFunds:flow.incoming")),
            o("outgoing", t("sourceFunds:flow.outgoing")),
            o("transfer", t("sourceFunds:flow.transfer")),
            o("swap", t("sourceFunds:linkType.swap")),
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
            o("confirmed", t("sourceFunds:filters.status.confirmed")),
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
        let mut wallet = vec![o("all", t("sourceFunds:filters.wallet.all"))];
        let names: Vec<String> = match sof.wallets.data() {
            Some(d) => model::unique_sorted(
                model::arr(d, "wallets")
                    .iter()
                    .map(|w| model::s(w, "label").to_owned()),
            ),
            None => model::unique_sorted(c.pages.iter().map(model::tx_wallet)),
        };
        wallet.extend(names.into_iter().map(|n| (n.clone(), n)));
        type Set = fn(&mut App, &str);
        /// (submenu name, label, options as (value, label), current value, setter).
        type Group<'a> = (&'static str, String, Vec<(String, String)>, &'a str, Set);
        let groups: [Group<'_>; 6] = [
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
            (
                "wallet",
                t("sourceFunds:filters.wallet.label"),
                wallet,
                &fl.wallet,
                |a, v| case(a).filters.wallet = v.to_owned(),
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
    let set_count = fl.selection_count();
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

/// The short ID is either the title or secondary text. Mask before building
/// the row so its accessible name and truncation hints use the same strings.
fn target_identity(r: &Value, hidden: bool) -> (String, String, String) {
    if hidden {
        return ("••••".into(), String::new(), "••••".into());
    }
    let txid = model::first(r, &["external_id", "externalId", "id"]);
    let title = if r["pair"]["type"] == "transfer" {
        crate::transactions::model::Row::parse(r).title()
    } else {
        model::first(r, &["counter", "description", "note"]).to_owned()
    };
    let title = if title.is_empty() && txid.is_empty() {
        t("sourceFunds:transactionRow.fallbackDescription")
    } else if title == txid {
        String::new()
    } else {
        title
    };
    (
        title,
        crate::transactions::model::short_txid(txid),
        model::tx_wallet(r),
    )
}

/// `TransactionTargetRow`: the select button and the eye that opens the detail panel.
fn target_row(tk: &Tk, r: &Value, active: bool, md: bool, hidden: bool, last: bool) -> El {
    let flow = model::tx_flow(r);
    let direction = crate::transactions::model::Flow::parse(flow)
        .unwrap_or(crate::transactions::model::Flow::Transfer);
    let amount_ink = crate::transactions::amount_color(tk, direction);
    let (desc, txid, wallet) = target_identity(r, hidden);
    let id = model::tx_ref(r);
    let flow_label = t(&format!("sourceFunds:flow.{flow}"));
    // The table kit's leading slot: the direction glyph on its tinted 1.5 rem tile.
    use crate::ui::table as tb;
    let icon_box = crate::transactions::flow_tile(tk, direction);
    let mut meta = row().gap(tk.r(0.5)).flex_wrap().child(
        text(model::s(r, "asset").to_owned())
            .font(tk.txs(400.0))
            .color(tk.muted_fg),
    );
    if !desc.is_empty() && !txid.is_empty() {
        meta = meta.child(
            text(txid.clone())
                .font(tk.txs(400.0).mono())
                .color(tk.muted_fg)
                .truncate_middle(),
        );
    }
    let main = row()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .gap(tk.r(tb::LEAD_GAP))
        .items_start()
        .child(icon_box)
        .child(
            col()
                .min_w(0.0)
                .shrink()
                .gap(tk.r(0.25))
                .child(if desc.is_empty() {
                    tb::cell_text(&txid, tk.tsm(500.0).mono(), tk.fg).truncate_middle()
                } else {
                    tb::cell_text(&desc, tk.tsm(500.0), tk.fg)
                })
                .child(meta),
        );
    let amount = tb::num(tk, model::tx_signed_amount(r), amount_ink, hidden);
    // The direction is the leading tile; the flow column says it in words, without a second badge.
    let flow_col = col()
        .w(tk.r(8.5))
        .gap(tk.r(0.25))
        .items_end()
        .child(text(flow_label).font(tk.tsm(400.0)).color(tk.fg))
        .child(tb::num_sub(tk, model::tx_date(r), false));
    let row_name = format!(
        "{} {} {} {} {} {} {}",
        desc,
        model::s(r, "asset"),
        txid,
        if hidden {
            "••••".to_owned()
        } else {
            model::tx_signed_amount(r)
        },
        wallet,
        t(&format!("sourceFunds:flow.{flow}")),
        model::tx_date(r)
    );
    let sel_id = id.clone();
    let mut button = row()
        .key(format!("sof-row-{id}"))
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .px(tk.r(0.75))
        .py(tk.r(0.5))
        .gap(tk.r(0.75))
        .center_y()
        .role("button")
        .label(row_name)
        .checked(active)
        .focusable(true)
        .on_press(move |a: &mut App| case(a).target = TextEdit::new(&sel_id));
    button = if md {
        button
            .child(main)
            .child(row().w(tk.r(10.)).justify_end().child(amount))
            .child(
                row()
                    .w(tk.r(10.))
                    .min_w(0.0)
                    .child(tb::cell_text(wallet, tk.tsm(400.0), tk.muted_fg).truncate_middle()),
            )
            .child(flow_col)
    } else {
        button.child(
            col()
                .w_full()
                .gap(tk.r(0.5))
                .child(main)
                .child(amount)
                .child(
                    text(format!(
                        "{}{}",
                        t("sourceFunds:transactionRow.walletMobile"),
                        wallet
                    ))
                    .font(tk.tsm(400.0))
                    .color(tk.muted_fg)
                    .truncate_middle(),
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
    let mut legend = row().gap(tk.r(1.0)).flex_wrap();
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
                                    .color(tk.muted_fg),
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
    let _ = app;
    Some(
        crate::ui::surface(tk)
            .w_full()
            .padding(tk.r(1.0))
            .child(body),
    )
}

/// `CoveragePanel`: six buckets, amount and share each.
fn coverage_panel(app: &App, tk: &Tk, cov: Option<&Value>, loading: bool) -> El {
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
                        .truncate(),
                )
                .child(crate::ui::sensitive(
                    format!("{amount:.8}"),
                    tk.tlg(600.0),
                    bucket_tone(tk, name),
                    hidden,
                ))
                .child(
                    text(format!("{n} tx · {pct:.1}%"))
                        .font(tk.txs(400.0))
                        .color(tk.fg.alpha(0.8)),
                ),
        );
    }
    let ww = app.shell.window_w;
    out.child(kit::grid(
        tk,
        if ww >= 1024.0 || ww == 0.0 { 6 } else { 3 },
        tk.r(1.0),
        cells,
    ))
}

#[cfg(test)]
mod tests {
    use super::target_identity;
    use serde_json::json;

    #[test]
    fn picker_shows_the_id_once_and_masks_both_title_and_wallet() {
        let id = "a".repeat(64);
        let mut row = json!({"external_id": id, "wallet": "Reserve"});
        let short = "aaaaaaaaaa...aaaaaa";
        for title in ["", &id] {
            row["description"] = json!(title);
            assert_eq!(
                target_identity(&row, false),
                (String::new(), short.into(), "Reserve".into())
            );
        }
        row["description"] = json!("Invoice");
        assert_eq!(
            target_identity(&row, false),
            ("Invoice".into(), short.into(), "Reserve".into())
        );
        assert_eq!(
            target_identity(&row, true),
            ("••••".into(), String::new(), "••••".into())
        );
    }
}
