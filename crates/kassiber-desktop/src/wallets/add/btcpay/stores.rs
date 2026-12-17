//! Store selection is independent of payment method edits. In the core an explicit
//! "skip" can delete a mapping, so an unchecked store must send no routes at all.
use std::collections::HashSet;

use super::*;
use crate::ui::button::icon_button;
use model::Entry;

const PAGE_SIZE: usize = 10;

#[derive(Default)]
pub(super) struct Selection {
    pub checked: HashSet<String>,
    pub connection_open: bool,
    pub expanded: HashSet<String>,
    query: TextEdit,
    pub only_checked: bool,
    page: usize,
}

fn applies(s: &State, e: &Entry) -> bool {
    e.choice.action != "skip"
        || (e.method.removable() && s.choices.get(&e.key).is_some_and(|c| c.action == "skip"))
}

pub(super) fn selected<'a>(s: &State, plan: &'a Plan, wallets: &[WalletOption]) -> Vec<Entry<'a>> {
    model::plan_routes(plan, &s.choices, wallets)
        .into_iter()
        .filter(|e| s.stores.checked.contains(&e.method.store_id) && applies(s, e))
        .collect()
}

// Skipping the last new method leaves nothing to set up for this store.
pub(super) fn recheck(s: &mut State, id: &str) {
    if let Some(plan) = &s.plan
        && !plan.payment_methods.iter().any(|m| {
            m.store_id == id
                && s.choices
                    .get(&model::route_key(id, &m.payment_method_id))
                    .is_some_and(|c| c.action != "skip" || m.removable())
        })
    {
        s.stores.checked.remove(id);
    }
}

pub fn summary(app: &App, tk: &Tk, logo: El, label: El, refresh: El) -> El {
    let s = st(app);
    let plan = s.plan.as_ref().expect("reviewing discovered stores");
    let wallets = wallet_options(app);
    let entries = selected(s, plan, &wallets);
    let domain = if mode(app) == Mode::Saved {
        crate::wallets::groups::server_host(app, &plan.backend)
    } else {
        crate::settings::model::Url::parse(&s.server_url.text).map(|u| u.host_port())
    };
    let secondary = domain
        .as_ref()
        .filter(|h| *h != &plan.backend)
        .map(|_| xs(tk, plan.backend.clone(), tk.muted_fg));
    let mut rail = col()
        .key("btcpay-summary")
        .w_full()
        .gap(tk.r(0.75))
        .child(
            row().w_full().gap(tk.r(0.5)).center_y().child(logo).child(
                col()
                    .min_w(0.0)
                    .grow(1.0)
                    .child(sm_medium(
                        tk,
                        domain.unwrap_or_else(|| plan.backend.clone()),
                    ))
                    .children(secondary)
                    .child(xs(
                        tk,
                        tc("connections:add.btcpay.storesFound", plan.stores.len(), &[]),
                        tk.muted_fg,
                    )),
            ),
        )
        .child(
            button(
                tk,
                "btcpay-change",
                Variant::Outline,
                Size::Xs,
                None,
                &t("connections:add.btcpay.changeConnection"),
                true,
            )
            .on_press(reset_plan),
        )
        .child(label)
        .child(refresh.help(t("connections:add.btcpay.refreshHelp")));
    if app.wallets.add.form.sync_after
        && entries.iter().any(|e| e.choice.action == "existing_wallet")
    {
        rail = rail.child(
            xs(tk, t("connections:add.btcpay.refreshMapped"), tk.muted_fg)
                .key("btcpay-shared-refresh"),
        );
    }
    rail = rail.child(xs(tk, t("connections:add.btcpay.metadata"), tk.muted_fg));
    if s.stores.only_checked && !entries.is_empty() {
        rail = rail
            .child(row().w_full().h(1.0).fill(tk.border))
            .child(sm_medium(tk, t("connections:add.btcpay.summary.title")));
    }
    let counts = model::summarize_routes(&entries);
    for (a, count) in ACTIONS.iter().zip(counts) {
        // Always call out removals, even outside the review.
        if count > 0 && (s.stores.only_checked || *a == "skip") {
            let ink = if *a == "skip" {
                form::amber_ink(tk)
            } else {
                tk.muted_fg
            };
            rail = rail.child(
                xs(
                    tk,
                    tc(&format!("connections:add.btcpay.summary.{a}"), count, &[]),
                    ink,
                )
                .key(format!("btcpay-total-{a}")),
            );
        }
    }
    if !entries.is_empty()
        && let Some(issue) = model::validate(Some(plan), &entries, None, &wallets)
    {
        rail = rail.child(field_error(
            tk,
            t(&format!("connections:add.btcpay.issue.{issue}")),
            true,
        ));
        if let Some(e) = entries
            .iter()
            .find(|e| e.choice.action == "existing_wallet" && e.choice.wallet.is_empty())
        {
            let id = e.method.store_id.clone();
            rail = rail.child(
                button(
                    tk,
                    "btcpay-review-wallet",
                    Variant::Outline,
                    Size::Xs,
                    None,
                    &t("connections:add.btcpay.selectWallet"),
                    true,
                )
                .on_press(move |a: &mut App| {
                    let sel = &mut stm(a).stores;
                    sel.query = TextEdit::new(&id);
                    sel.page = 0;
                    sel.expanded.insert(id.clone());
                }),
            );
        }
    }
    rail.child(
        button(
            tk,
            "btcpay-connection-details",
            Variant::Ghost,
            Size::Xs,
            Some(if s.stores.connection_open {
                &I::CHEVRON_UP
            } else {
                &I::CHEVRON_DOWN
            }),
            &t("connections:add.btcpay.connectionDetails"),
            true,
        )
        .expanded(s.stores.connection_open)
        .on_press(|a: &mut App| {
            let s = &mut stm(a).stores;
            s.connection_open = !s.connection_open;
        }),
    )
}

fn method_name(m: &Method) -> String {
    match model::rail_kind(&m.rail, m.chain.as_deref(), m.bitcoin_asset) {
        "plugin" | "other_asset" if !m.label.is_empty() => m.label.clone(),
        "plugin" | "other_asset" => m.payment_method_id.clone(),
        rail => t(&format!("connections:add.btcpay.rail.{rail}")),
    }
}

struct StoreRow<'a> {
    index: usize,
    store: &'a Store,
    methods: Vec<usize>,
    selectable: bool,
}

fn unchanged(e: &Entry) -> bool {
    e.method
        .existing_routes
        .iter()
        .any(|r| r.action == e.choice.action)
        || (e.choice.action == "skip"
            && (e.method.has_links() || !e.method.configured_via.is_empty()))
}

fn matching<'a>(s: &State, plan: &'a Plan, entries: &[Entry]) -> Vec<StoreRow<'a>> {
    let mut by_store: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        by_store.entry(&e.method.store_id).or_default().push(i);
    }
    let query = s.stores.query.text.trim().to_lowercase();
    let matches = |v: &str| v.to_lowercase().contains(&query);
    let mut rows = Vec::new();
    for (index, store) in plan.stores.iter().enumerate() {
        if s.stores.only_checked && !s.stores.checked.contains(&store.id) {
            continue;
        }
        let methods = by_store.remove(store.id.as_str()).unwrap_or_default();
        if !query.is_empty()
            && !matches(&store.name)
            && !matches(&store.id)
            && !methods.iter().any(|&i| {
                let m = entries[i].method;
                matches(&m.label)
                    || m.linked_wallets().any(matches)
                    || matches(&m.payment_method_id)
                    || matches(&method_name(m))
                    || (entries[i].choice.action == "existing_wallet"
                        && matches(&entries[i].choice.wallet))
                    || m.same_wallet_imported_by
                        .iter()
                        .any(|r| r.wallet.as_deref().is_some_and(matches))
            })
        {
            continue;
        }
        let selectable = methods.iter().any(|&i| applies(s, &entries[i]));
        rows.push(StoreRow {
            index,
            store,
            methods,
            selectable,
        });
    }
    rows
}

fn toggle(ids: &mut HashSet<String>, id: &str) {
    if !ids.remove(id) {
        ids.insert(id.to_owned());
    }
}

pub(super) fn list(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
    plan: &Plan,
    wallets: &[WalletOption],
) -> El {
    let s = st(app);
    let selection = &s.stores;
    let entries = model::plan_routes(plan, &s.choices, wallets);
    let rows = matching(s, plan, &entries);
    let mut out = col().key("btcpay-stores").w_full().gap(tk.r(0.5));
    let search = t("connections:add.btcpay.search");
    let input = crate::ui::fields::clearable_search(
        &selection.query,
        |a: &mut App| &mut stm(a).stores.query,
        Some(|a: &mut App| stm(a).stores.page = 0),
    )
    .label(search.clone())
    .placeholder(search);
    out = out.child(
        crate::ui::fields::search_input(tk, input)
            .key("btcpay-search")
            .w_full(),
    );

    let mut bar = row()
        .key("btcpay-selection-actions")
        .w_full()
        .center_y()
        .gap(tk.r(0.375))
        .flex_wrap();
    let filtered = !selection.query.text.trim().is_empty();
    let all_checked = rows
        .iter()
        .filter(|r| r.selectable)
        .all(|r| selection.checked.contains(&r.store.id));
    for (on, key) in [(true, "select"), (false, "clear")] {
        if on && all_checked {
            continue;
        }
        let ids: Vec<_> = rows
            .iter()
            .filter(|r| r.selectable && selection.checked.contains(&r.store.id) != on)
            .map(|r| r.store.id.clone())
            .collect();
        let label = match (on, filtered) {
            (true, false) => "selectAll",
            (true, true) => "selectMatches",
            (false, false) => "clearAll",
            (false, true) => "clearMatches",
        };
        let enabled = !ids.is_empty();
        if !enabled {
            continue;
        }
        let b = button(
            tk,
            format!("btcpay-{key}"),
            Variant::Outline,
            Size::Xs,
            None,
            &t(&format!("connections:add.btcpay.{label}")),
            enabled,
        );
        bar = bar.child(if enabled {
            b.on_press(move |a: &mut App| {
                let sel = &mut stm(a).stores;
                for id in &ids {
                    if on {
                        sel.checked.insert(id.clone());
                    } else {
                        sel.checked.remove(id);
                    }
                }
            })
        } else {
            b
        });
    }
    bar = bar.child(
        button(
            tk,
            "btcpay-selected",
            Variant::Ghost,
            Size::Xs,
            None,
            &t(if selection.only_checked {
                "connections:add.btcpay.showAll"
            } else {
                "connections:add.btcpay.showSelected"
            }),
            true,
        )
        .on_press(|a: &mut App| {
            let sel = &mut stm(a).stores;
            sel.only_checked = !sel.only_checked;
            sel.query = TextEdit::new("");
            sel.page = 0;
        }),
    );
    let pages = rows.len().div_ceil(PAGE_SIZE);
    let page = selection.page.min(pages.saturating_sub(1));
    if pages > 1 {
        bar = bar.child(rune::el().grow(1.0)).child(xs(
            tk,
            format!("{} / {pages}", page + 1),
            tk.muted_fg,
        ));
        for (next, icon, key) in [
            (page.checked_sub(1), &I::CHEVRON_LEFT, "previous"),
            (
                ((page + 1) < pages).then_some(page + 1),
                &I::CHEVRON_RIGHT,
                "next",
            ),
        ] {
            let b = icon_button(
                tk,
                format!("btcpay-{key}"),
                Variant::Outline,
                tk.r(1.75),
                icon,
                tk.r(0.875),
                t(&format!("connections:add.btcpay.{key}")),
            );
            bar = bar.child(if let Some(p) = next {
                b.on_press(move |a: &mut App| stm(a).stores.page = p)
            } else {
                b.disabled(true).focusable(false).opacity(0.5)
            });
        }
    }
    out = out.child(bar);
    if selection.only_checked && !filtered && !selection.checked.is_empty() {
        out = out.child(
            batch_controls(app, cx, tk, layer, &entries, wallets).key("btcpay-batch-controls"),
        );
    }
    if rows.is_empty() {
        return out.child(notice(tk, Tone::Neutral, t("connections:add.btcpay.empty")));
    }
    let wide = cx
        .layout_size("btcpay-stores")
        .is_none_or(|[w, _]| w >= tk.r(36.0));
    let title = |key: &str| {
        text(t(&format!("connections:add.btcpay.{key}")))
            .font(tk.txs(500.0))
            .color(tk.muted_fg)
    };
    out = out.child(
        row()
            .key("btcpay-store-headings")
            .w_full()
            .center_y()
            .gap(tk.r(0.5))
            .child(row().min_w(0.0).grow(1.0).child(title("storeColumn")))
            .child(
                row()
                    .w(tk.r(26.0))
                    .gap(tk.r(0.625))
                    .child(row().w(tk.r(12.0)).child(title("methodsColumn")))
                    .child(title("importColumn")),
            )
            .child(rune::el().w(tk.r(2.0))),
    );
    let mut list = col().key("btcpay-store-rows").w_full().role("list");
    for r in rows.iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
        let store = r.store;
        let mut item = col()
            .key(format!("btcpay-row-{}", r.index))
            .w_full()
            .role("listitem")
            .gap(tk.r(0.5))
            .py(tk.r(0.375))
            .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
            .border_layout()
            .child(header(tk, s, r, &entries));
        if selection.expanded.contains(&store.id) {
            let mut meta = row()
                .w_full()
                .gap(tk.r(0.5))
                .flex_wrap()
                .center_y()
                .child(mono11(tk, store.id.clone(), tk.muted_fg));
            if let Some(currency) = &store.default_currency {
                meta = meta.child(xs(tk, currency.clone(), tk.muted_fg));
            }
            if let Some(f) = store_freshness_line(tk, store) {
                meta = meta.child(f);
            }
            item = item.child(meta).child(capabilities(tk, store));
            for &i in &r.methods {
                item = item.child(render_method(
                    app, cx, tk, layer, plan, &entries, i, wallets, wide,
                ));
            }
        }
        list = list.child(item);
    }
    out.child(list)
}

fn header(tk: &Tk, s: &State, r: &StoreRow, entries: &[Entry]) -> El {
    let store = r.store;
    let on = s.stores.checked.contains(&store.id);
    let open = s.stores.expanded.contains(&store.id);
    let name = format!("{} ({})", store.name, store.id);
    let ident = text(if store.name.is_empty() {
        store.id.clone()
    } else {
        store.name.clone()
    })
    .font(tk.tsm(if on { 500.0 } else { 400.0 }))
    .color(tk.fg)
    .truncate()
    .min_w(0.0);
    let mut check = row()
        .key(format!("btcpay-store-{}", r.index))
        .gap(tk.r(0.625))
        .center_y()
        .role("checkbox")
        .checked(on)
        .label(name.clone())
        .help(name.clone())
        .focusable(r.selectable)
        .disabled(!r.selectable)
        .min_w(0.0)
        .grow(1.0)
        .child(super::super::setup::checkbox_box(tk, on))
        .child(ident);
    if r.selectable {
        let id = store.id.clone();
        check = check
            .hover(tk.accent)
            .focus_highlight(tk.accent)
            .on_press(move |a: &mut App| toggle(&mut stm(a).stores.checked, &id));
    }
    let mut labels = Vec::new();
    let mut outcomes = Vec::new();
    let mut warn = false;
    for &i in &r.methods {
        let e = &entries[i];
        labels.push(method_name(e.method));
        let action = match e.choice.action.as_str() {
            "existing_wallet" if e.choice.wallet.is_empty() => {
                warn = true;
                t("connections:add.btcpay.selectWallet")
            }
            "existing_wallet" => e.choice.wallet.clone(),
            "skip" if applies(s, e) => {
                warn = true;
                t("connections:add.btcpay.remove")
            }
            "skip" if e.method.has_balance_source() => t("connections:add.btcpay.leaveUnchanged"),
            _ if unchanged(e) => t("connections:add.btcpay.notice.alreadyConfigured"),
            "provenance_only" if !e.method.same_wallet_imported_by.is_empty() => {
                t("connections:add.btcpay.sharedRecords")
            }
            a => t(&format!("connections:add.btcpay.short.{a}")),
        };
        if !outcomes.contains(&action) {
            outcomes.push(action);
        }
    }
    if r.methods.is_empty() {
        outcomes.push(t("connections:add.btcpay.noMethods"));
    }
    if store
        .sync_state
        .as_ref()
        .is_some_and(|s| s.last_error_code.is_some())
    {
        outcomes.insert(0, t("connections:add.btcpay.storeSync.failed"));
        warn = true;
    }
    let line = |v: String, ink| {
        text(v.clone())
            .font(tk.txs(400.0))
            .color(ink)
            .help(v)
            .min_w(0.0)
            .truncate()
    };
    let methods = row()
        .w(tk.r(26.0))
        .min_w(0.0)
        .gap(tk.r(0.625))
        .center_y()
        .child(
            col()
                .w(tk.r(12.0))
                .min_w(0.0)
                .child(line(labels.join(" · "), tk.muted_fg)),
        )
        .child(col().min_w(0.0).grow(1.0).child(line(
            outcomes.join(" + "),
            if warn {
                form::amber_ink(tk)
            } else if on {
                tk.fg
            } else {
                tk.muted_fg
            },
        )));
    let id = store.id.clone();
    let expand = icon_button(
        tk,
        format!("btcpay-details-{}", r.index),
        Variant::Ghost,
        tk.r(2.0),
        if open {
            &I::CHEVRON_UP
        } else {
            &I::CHEVRON_DOWN
        },
        tk.r(1.0),
        tr("connections:add.btcpay.details", &[("store", &name)]),
    )
    .expanded(open)
    .on_press(move |a: &mut App| toggle(&mut stm(a).stores.expanded, &id));
    row()
        .w_full()
        .gap(tk.r(0.5))
        .center_y()
        .child(check)
        .child(methods)
        .child(expand)
}

/// Apply only to new, active routes. Bulk pairing leaves recognised wallets
/// alone. The records-only option explicitly opts out of any new pairing.
fn batch_keys(entries: &[Entry], checked: &HashSet<String>, chain: Option<&str>) -> Vec<String> {
    entries
        .iter()
        .filter(|e| {
            let m = e.method;
            if !checked.contains(&m.store_id)
                || !m.existing_routes.is_empty()
                || !m.configured_via.is_empty()
                || e.choice.action == "skip"
            {
                return false;
            }
            if let Some(chain) = chain {
                m.owned_by.is_none()
                    && m.same_wallet_imported_by.is_empty()
                    && m.rail == "onchain"
                    && model::action_available(m, "existing_wallet")
                    && model::method_chain(m.chain.as_deref(), &m.payment_method_id) == chain
            } else {
                model::action_available(m, "provenance_only")
            }
        })
        .map(|e| e.key.clone())
        .collect()
}

fn batch_controls(
    app: &App,
    cx: &Cx<App>,
    tk: &Tk,
    layer: &mut Vec<El>,
    entries: &[Entry],
    wallets: &[WalletOption],
) -> El {
    let checked = &st(app).stores.checked;
    let mut options = Vec::new();
    let mut edits = HashMap::new();
    let by_chain = ["bitcoin", "liquid"].map(|chain| {
        (
            chain,
            std::rc::Rc::new(batch_keys(entries, checked, Some(chain))),
        )
    });
    for wallet in model::settlement_wallet_options(wallets) {
        let Some((_, keys)) = by_chain
            .iter()
            .find(|(chain, _)| *chain == wallet.chain.as_deref().unwrap_or("bitcoin"))
        else {
            continue;
        };
        let keys = keys.clone();
        if keys.is_empty() {
            continue;
        }
        let label = tc(
            "connections:add.btcpay.pairBatch",
            keys.len(),
            &[("wallet", &wallet.label)],
        );
        let id = format!("pair-{}", options.len());
        options.push((id.clone(), label.clone(), true, Some(label)));
        edits.insert(
            id,
            (
                keys,
                Choice {
                    action: "existing_wallet".into(),
                    wallet: wallet.label,
                },
            ),
        );
    }
    let keys = std::rc::Rc::new(batch_keys(entries, checked, None));
    if !keys.is_empty() {
        options.push((
            "records".into(),
            tc("connections:add.btcpay.recordsBatch", keys.len(), &[]),
            true,
            None,
        ));
        edits.insert(
            "records".into(),
            (
                keys,
                Choice {
                    action: "provenance_only".into(),
                    wallet: String::new(),
                },
            ),
        );
    }
    let edits = std::rc::Rc::new(edits);
    let title = t("connections:add.btcpay.batchTitle");
    let mut panel = col().w_full().gap(tk.r(0.375));
    if !options.is_empty() {
        panel = panel
            .child(select(
                app,
                cx,
                tk,
                layer,
                "btcpay-batch",
                &title,
                "",
                Some(&title),
                options,
                true,
                move |a: &mut App, v| {
                    if let Some((keys, c)) = edits.get(v) {
                        let s = stm(a);
                        for k in keys.iter() {
                            s.choices.insert(k.clone(), c.clone());
                        }
                    }
                },
            ))
            .child(xs(tk, t("connections:add.btcpay.batchHelp"), tk.muted_fg));
    }
    panel
}

fn capabilities(tk: &Tk, store: &Store) -> El {
    let mut caps = row().w_full().gap(tk.r(0.5)).flex_wrap();
    for c in STORE_CAPABILITIES {
        if let Some(v) = store.capability(c) {
            let mut b = badge(
                tk,
                &t(&format!("connections:add.btcpay.capability.{c}")),
                None,
                false,
                !v,
            );
            if !v {
                b = b.help(t("connections:add.btcpay.capabilityMissing"));
            }
            caps = caps.child(b);
        }
    }
    if store.capability("invoices") == Some(false) {
        caps = caps.child(notice(
            tk,
            Tone::Warning,
            t("connections:add.btcpay.reason.invoices_permission_missing"),
        ));
    }
    caps
}

pub(super) fn manual_store(tk: &Tk, store: &Store) -> El {
    boxed(tk, tk.r(0.5), false)
        .child(sm_medium(tk, store.name.clone()))
        .child(mono11(tk, store.id.clone(), tk.muted_fg))
        .child(capabilities(tk, store))
        .child(xs(tk, t("connections:add.btcpay.noMethods"), tk.muted_fg))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_distinguishes_new_sources_removals_and_unchanged_ledgers() {
        let mut plan = synthetic_plan(true);
        let mut s = State::default();
        let key = model::route_key("store-cafe", "BTC-CHAIN");
        let m = plan.payment_methods.last_mut().unwrap();
        m.actions = None;
        let mut entries = model::plan_routes(&plan, &s.choices, &[]);
        let e = entries.last_mut().unwrap();
        assert!(unchanged(e));
        e.choice.action = "wallet_source".into();
        assert!(!unchanged(e));
        e.choice.action = "skip".into();
        s.choices.insert(key, e.choice.clone());
        assert!(applies(&s, e));
        plan.payment_methods.last_mut().unwrap().existing_routes[0].action =
            "payment_ledger".into();
        let entries = model::plan_routes(&plan, &s.choices, &[]);
        assert!(!applies(&s, entries.last().unwrap()));
    }

    #[test]
    fn batch_edits_respect_chain_selection_matches_and_existing_links() {
        let mut plan = synthetic_plan(true);
        let mut new = plan.payment_methods[0].clone();
        new.store_id = "new".into();
        new.owned_by = None;
        new.recommendation = Some(model::Recommendation {
            action: "provenance_only".into(),
            ..Default::default()
        });
        plan.payment_methods.push(new.clone());
        new.store_id = "hidden".into();
        plan.payment_methods.push(new);
        let entries = model::plan_routes(&plan, &HashMap::new(), &[]);
        let checked = HashSet::from(["store-popup".into(), "store-cafe".into(), "new".into()]);
        assert_eq!(
            batch_keys(&entries, &checked, Some("bitcoin")),
            [model::route_key("new", "BTC-CHAIN")]
        );
        assert!(batch_keys(&entries, &checked, Some("liquid")).is_empty());
        assert_eq!(batch_keys(&entries, &checked, None).len(), 3);
    }

    #[test]
    fn existing_links_are_preserved_even_if_the_wallet_is_no_longer_a_candidate() {
        let mut plan = synthetic_plan(true);
        plan.payment_methods.truncate(1);
        let route = model::ExistingRoute {
            action: "existing_wallet".into(),
            wallet: Some("Legacy".into()),
            wallet_id: Some("wallet-id".into()),
            ..Default::default()
        };
        plan.payment_methods[0].existing_routes.push(route.clone());
        let mut s = State::default();
        s.stores.checked.insert("store-popup".into());
        let links = selected(&s, &plan, &[]);
        assert_eq!(links[0].choice.wallet, "Legacy");
        let renamed = WalletOption::from_value(&json!({"id":"wallet-id","label":"Renamed"}));
        let other =
            WalletOption::from_value(&json!({"id":"other","label":"Legacy","kind":"descriptor"}));
        assert_eq!(
            model::validate(Some(&plan), &links, None, std::slice::from_ref(&other)),
            Some("discover_first")
        );
        assert_eq!(
            model::validate(Some(&plan), &links, None, &[renamed, other]),
            None
        );
        let routes = model::build_create_routes(&plan, &links, None, "Shop");
        assert_eq!(routes[0]["wallet"], "wallet-id");
        plan.payment_methods[0].existing_routes[0].deprecated = true;
        assert!(selected(&s, &plan, &[]).is_empty());
        plan.payment_methods[0].existing_routes[0].deprecated = false;
        plan.payment_methods[0].existing_routes.push(route);
        assert!(selected(&s, &plan, &[]).is_empty());
        plan.payment_methods[0].existing_routes.truncate(1);
        plan.payment_methods[0].existing_routes[0].action = "lightning_wallet".into();
        assert!(selected(&s, &plan, &[]).is_empty());
        s.stores.query = TextEdit::new("legacy");
        let entries = model::plan_routes(&plan, &HashMap::new(), &[]);
        assert_eq!(matching(&s, &plan, &entries).len(), 1);
    }
}
