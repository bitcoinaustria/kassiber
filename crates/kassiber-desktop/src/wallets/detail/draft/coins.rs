//! Coin control presents a bounded page in both selection and review.
//! The complete ordered set remains on the form, independent of navigation.
use super::*;
use crate::{
    ui::{
        ic,
        oneline::{Cut, revealed},
    },
    wallets::workspace,
};

pub(super) const PER_PAGE: usize = 5;

fn coin(tk: &Tk, f: &Form, id: String, point: &str, value: u64) -> El {
    let selected = f.selected.contains_key(point);
    let enabled = f.automatic.is_none() && (selected || f.selected.len() < MAX_INPUTS);
    let amount = sats(value);
    let item = row()
        .w_full()
        .key(id)
        .center_y()
        .gap(tk.r(0.65))
        .py(tk.r(0.75))
        .px(tk.r(0.55))
        .radius(tk.r(0.45))
        .hover(if enabled { tk.accent } else { tk.background })
        .role("checkbox")
        .checked(selected)
        .focusable(enabled)
        .disabled(!enabled)
        .label(format!("{point} · {amount}"))
        .child(ui::checkbox_box(tk, selected, enabled))
        .child(
            revealed(point.to_owned(), Cut::Middle)
                .font(tk.txs(450.).mono())
                .color(tk.muted_fg)
                .grow(1.)
                .w(0.),
        )
        .child(text(amount).font(tk.tsm(550.).mono()).color(tk.fg));
    if !enabled {
        return item;
    }
    let point = point.to_owned();
    let serial = f.serial;
    item.on_press(move |a: &mut App| {
        if let Some(form) = &mut a.wallets.detail.draft
            && form.serial == serial
            && form.automatic.is_none()
            && form.review.is_none()
            && !form.receiving
            && form.pending.is_none()
        {
            form.before_max = None;
            if selected {
                form.selected.remove(&point);
                if form.selected.is_empty() {
                    form.choosing = true;
                    form.page = 0;
                }
            } else if form.selected.len() < MAX_INPUTS {
                form.options_open = true;
                form.selected.insert(point.clone(), value);
            }
        }
    })
}

pub(super) fn eligible<'a>(
    a: &'a App,
    inventory: &'a Value,
) -> impl Iterator<Item = (&'a str, u64)> {
    spendable(inventory).filter(|(op, _)| !a.wallets.detail.queue.blocked(op))
}

pub(super) fn toggle_max(a: &mut App) {
    if !quote::composing(a) {
        return;
    }
    let d = &a.wallets.detail;
    let Some(f) = &d.draft else { return };
    if f.fiat.is_some() || f.payment.payees.len() != 1 || f.payment.self_spend {
        return;
    }
    // A deliberate selection (including a mempool spend) limits the sweep.
    // Auto suggestions are ephemeral and must never limit it to the last quote.
    let fill = !f.payment.max && (f.automatic.is_some() || f.selected.is_empty());
    let pool = if fill {
        let inv = f.source.as_ref().or_else(|| d.utxos.ready());
        inv.filter(|i| i["summary"]["truncated"] != true && i["more_coins"] != true)
            .map(|inv| {
                eligible(a, inv)
                    .map(|(op, n)| (op.to_owned(), n))
                    .collect::<std::collections::BTreeMap<_, _>>()
            })
            .filter(|coins| (1..=MAX_INPUTS).contains(&coins.len()))
    } else {
        None
    };
    let Some(f) = &mut a.wallets.detail.draft else {
        return;
    };
    f.error = None;
    if fill {
        let Some(pool) = pool else {
            f.options_open = true;
            f.error = Some(t("connections:draft.maxLimit"));
            return;
        };
        f.before_max = f.automatic.take();
        f.selected = pool;
    } else if f.payment.max && f.before_max.is_some() {
        f.automatic = f.before_max.take();
        f.selected.clear();
    }
    f.payment.max = !f.payment.max;
    f.payment.deduct = None;
    f.choosing = f.selected.is_empty();
    f.page = 0;
    f.quote = Default::default();
}

pub(super) fn editor(a: &App, tk: &Tk, f: &Form, inventory: Option<&Value>) -> El {
    let available = inventory
        .into_iter()
        .flat_map(|inv| eligible(a, inv))
        .collect::<Vec<_>>();
    let show_pool = f.selected.is_empty();
    let truncated = inventory.is_some_and(|i| i["summary"]["truncated"] == true);
    let heading = if show_pool {
        t(if truncated {
            "connections:draft.eligiblePage"
        } else {
            "connections:draft.eligible"
        })
    } else {
        format!("{} · {}", t("connections:draft.inputs"), f.selected.len())
    };
    let value = if show_pool {
        available
            .iter()
            .try_fold(0_u64, |sum, (_, coin)| sum.checked_add(*coin))
    } else {
        f.selected
            .values()
            .try_fold(0_u64, |sum, coin| sum.checked_add(*coin))
    };
    let mut list = col()
        .key("payment-inputs")
        .w_full()
        .gap(tk.r(0.65))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(tk.r(0.5))
                .child(ic(&I::COINS, tk.r(1.15), tk.chart_btc))
                .child(workspace::heading(tk, &heading).grow(1.).w(0.))
                .child(
                    text(value.map(sats).unwrap_or_else(|| "—".to_owned()))
                        .font(tk.tbase(600.).mono())
                        .color(tk.fg),
                ),
        )
        .child(workspace::divider(tk));
    if let Some(source) = &f.source {
        list = list
            .child(ui::label(tk, &t("connections:explorer.source")))
            .child(
                crate::ui::address::text(source["address"].as_str().unwrap_or_default())
                    .font(tk.tsm(500.).mono())
                    .color(tk.fg)
                    .wrap()
                    .w_full(),
            );
        if source["more_coins"] == true {
            list = list.child(ui::helper(tk, &t("connections:explorer.limit")));
        }
    }
    if f.source.is_none() && !f.payment.max {
        use super::compose::{segment, segmented};
        let modes = [
            (Some("largest"), "connections:draft.efficient"),
            (Some("privacy"), "connections:draft.private"),
            (None, "connections:draft.manual"),
        ];
        list = list.child(segmented(
            tk,
            modes
                .into_iter()
                .map(|(mode, key)| {
                    segment(
                        tk,
                        &format!("wd-mode-{}", mode.unwrap_or("manual")),
                        t(key),
                        f.automatic == mode,
                    )
                    .grow(1.)
                    .on_press(move |a: &mut App| {
                        if quote::composing(a)
                            && let Some(f) = &mut a.wallets.detail.draft
                            && mode != f.automatic
                            && !f.payment.max
                            && f.payment.bump.is_none()
                        {
                            f.options_open = true;
                            f.automatic = mode;
                            f.show_auto_inputs = false;
                            f.quote = Default::default();
                            f.error = None;
                            f.page = 0;
                            if mode.is_some() {
                                f.selected.clear();
                            }
                            f.choosing = f.selected.is_empty();
                        }
                    })
                })
                .collect(),
        ));
        if let Some(mode) = f.automatic {
            list = list.child(ui::helper(
                tk,
                &t(if mode == "privacy" {
                    "connections:draft.privateHint"
                } else {
                    "connections:draft.efficientHint"
                }),
            ));
            if truncated {
                list = list.child(ui::helper(tk, &t("connections:draft.currentPage")));
            }
            if !f.show_auto_inputs || f.selected.is_empty() {
                return list;
            }
        }
    }
    let choosing = f.choosing || show_pool;
    let mut rows = col().key("wd-coin-rows").w_full();
    let count = if choosing {
        available.len()
    } else {
        f.selected.len()
    };
    let window = Window::new(f.page, count);
    if choosing {
        for (i, &(point, value)) in window.rows(available.iter()) {
            rows = rows.child(coin(tk, f, format!("wd-coin-{i}"), point, value));
        }
    } else {
        for (i, (point, value)) in window.rows(f.selected.iter()) {
            rows = rows.child(coin(tk, f, format!("wd-selected-{i}"), point, *value));
        }
    }
    let mut nav = window.navigation(tk, f).key("wd-coin-actions");
    if f.automatic.is_some() {
        return list.child(rows).child(nav);
    }
    // The local selection can span more than one inventory page. Returning
    // to "selected" must always be possible, even on a fully checked page.
    if !show_pool
        && (choosing
            || available
                .iter()
                .any(|(op, _)| !f.selected.contains_key(*op)))
    {
        nav = nav.child(rune::el().grow(1.)).child(
            button(
                tk,
                "wd-pick-coins",
                Variant::Outline,
                Size::Xs,
                None,
                &t(if choosing {
                    "connections:draft.selectedCoins"
                } else {
                    "connections:draft.addCoins"
                }),
                true,
            )
            .on_press(|a: &mut App| {
                if let Some(form) = &mut a.wallets.detail.draft {
                    form.choosing = !form.choosing;
                    form.page = 0;
                }
            }),
        );
    }
    if f.selected.is_empty() && !f.payment.max && !available.is_empty() && available.len() <= 500 {
        let ready = quote::ready(f) && !quote::selecting(f);
        let mut suggest = row().w_full().center_y().flex_wrap().gap(tk.r(0.45)).child(
            text(t("connections:draft.suggest"))
                .font(tk.txs(500.))
                .color(tk.muted_fg),
        );
        for mode in ["largest", "oldest"] {
            let mut choice = button(
                tk,
                format!("wd-suggest-{mode}"),
                Variant::Outline,
                Size::Xs,
                None,
                &t(&format!("connections:draft.{mode}")),
                ready,
            );
            if ready {
                choice = choice.on_press(move |a: &mut App| quote::suggest(a, mode));
            }
            suggest = suggest.child(choice);
        }
        list = list.child(suggest.key("wd-coin-suggestions"));
    }
    if !f.selected.is_empty() {
        nav = nav.child(
            button(
                tk,
                "wd-clear-selection",
                Variant::Outline,
                Size::Xs,
                None,
                &t("connections:draft.clearSelection"),
                true,
            )
            .on_press(|a: &mut App| {
                if quote::composing(a)
                    && let Some(f) = &mut a.wallets.detail.draft
                {
                    f.selected.clear();
                    f.choosing = true;
                    f.page = 0;
                }
            }),
        );
    }
    list = list.child(rows).child(nav);
    if truncated {
        list = list.child(ui::helper(tk, &t("connections:draft.currentPage")));
    }
    if f.selected.len() > 1 || f.choosing && available.len() > 1 {
        list = list.child(ui::helper(tk, &t("connections:draft.linkCoins")));
    }
    list
}

pub(super) struct Window {
    page: usize,
    pages: usize,
}

impl Window {
    pub fn new(page: usize, count: usize) -> Self {
        let pages = count.div_ceil(PER_PAGE);
        Self {
            page: page.min(pages.saturating_sub(1)),
            pages,
        }
    }

    pub fn rows<I: Iterator>(&self, rows: I) -> impl Iterator<Item = (usize, I::Item)> {
        rows.enumerate().skip(self.page * PER_PAGE).take(PER_PAGE)
    }

    pub fn navigation(&self, tk: &Tk, f: &Form) -> El {
        self.nav(tk, f, false)
    }
    pub fn input_navigation(&self, tk: &Tk, f: &Form) -> El {
        self.nav(tk, f, true)
    }
    fn nav(&self, tk: &Tk, f: &Form, inputs: bool) -> El {
        let mut nav = row().w_full().center_y().gap(tk.r(0.4)).flex_wrap();
        if self.pages < 2 {
            return nav;
        }
        let serial = f.serial;
        let review = f.review.is_some();
        for (delta, icon, key) in [
            (-1, &I::CHEVRON_LEFT, "common:actions.back"),
            (1, &I::CHEVRON_RIGHT, "common:actions.next"),
        ] {
            if delta == 1 {
                nav = nav.child(
                    text(format!("{} / {}", self.page + 1, self.pages))
                        .font(tk.txs(500.))
                        .color(tk.muted_fg),
                );
            }
            let mut item = crate::ui::button::icon_button(
                tk,
                if inputs && !review {
                    format!("wd-bump-inputs-{delta}")
                } else {
                    format!("wd-coins-page-{delta}")
                },
                Variant::Ghost,
                tk.r(1.85),
                icon,
                tk.r(1.),
                t(key),
            );
            if let Some(page) = self
                .page
                .checked_add_signed(delta)
                .filter(|p| *p < self.pages)
            {
                item = item.on_press(move |a: &mut App| {
                    if payment_active(a)
                        && let Some(form) = &mut a.wallets.detail.draft
                        && form.serial == serial
                        && form.review.is_some() == review
                    {
                        if inputs || review {
                            form.review_page = page
                        } else {
                            form.page = page
                        }
                    }
                });
            } else {
                item = item.disabled(true).focusable(false).opacity(0.45);
            }
            nav = nav.child(item);
        }
        nav
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_uses_all_pages_but_respects_manual_picks_and_locks() {
        let mut a = super::super::page::tests::payment();
        super::super::scene(&mut a, 0);
        let d = &mut a.wallets.detail;
        d.utxos = crate::wallets::detail::Read::Ready(
            json!({"wallet":{"id":"w"},"utxos":(0..10).map(|n| json!({"asset":"BTC","amount_sat":10000,"outpoint":format!("op:{n}"),"confirmation_status":if n==9 {"pending"} else {"confirmed"}})).collect::<Vec<_>>()}),
        );
        d.queue.held = json!({"op:8":"other"});
        d.queue.workspace = json!({"coin":{"op:7":{"locked":true}}});
        let f = d.draft.as_mut().unwrap();
        f.automatic = Some("largest");
        f.selected.clear();
        toggle_max(&mut a);
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert!(f.payment.max);
        assert_eq!(f.selected.len(), 7);
        assert!(f.selected.contains_key("op:6"));
        let args = f.payment.request("w", &f.selected).unwrap();
        assert_eq!(args["send_max"], true);
        assert_eq!(args["additional"].as_array().unwrap().len(), 6);
        assert!(args.get("rbf").is_none());
        toggle_max(&mut a);
        let f = a.wallets.detail.draft.as_mut().unwrap();
        assert!(f.selected.is_empty() && f.automatic == Some("largest"));
        f.automatic = None;
        f.selected.insert("op:2".into(), 10000);
        toggle_max(&mut a);
        let f = a.wallets.detail.draft.as_ref().unwrap();
        assert_eq!(f.selected.len(), 1);
        assert!(f.payment.max && f.selected.contains_key("op:2"));
    }

    #[test]
    fn paging_never_changes_which_coins_are_in_the_transaction() {
        for n in [0, 1, PER_PAGE, PER_PAGE + 1, MAX_INPUTS, 500] {
            let rows = (0..n).collect::<Vec<_>>();
            let pages = n.div_ceil(PER_PAGE);
            let mut observed = vec![];
            for page in 0..pages {
                let part = Window::new(page, n);
                let selected = part.rows(rows.iter()).collect::<Vec<_>>();
                assert!(selected.len() <= PER_PAGE);
                observed.extend(selected.into_iter().map(|(i, v)| {
                    assert_eq!(i, *v);
                    i
                }));
            }
            assert_eq!(observed, rows);
            // Removing the last coin on a page clamps to the new last page.
            assert_eq!(Window::new(usize::MAX, n).page, pages.saturating_sub(1));
        }
    }

    #[test]
    fn input_navigation_checks_the_quote_and_does_not_change_or_send_it() {
        let mut a = page::tests::payment();
        let d = &mut a.wallets.detail;
        let f = d.draft.as_mut().unwrap();
        f.selected = (0..MAX_INPUTS)
            .map(|n| (format!("{n:064x}:0"), 2_000))
            .collect();
        let mut reviewed = f.review.take().unwrap();
        reviewed["outpoints"] = json!(f.selected.keys().collect::<Vec<_>>());
        reviewed["input_values_sat"] = json!(vec![2_000; MAX_INPUTS]);
        reviewed["input_sat"] = json!(MAX_INPUTS * 2_000);
        reviewed["change_sat"] = json!(MAX_INPUTS * 2_000 - 125_404);
        f.graph = crate::txdetail::graph::Proposal::from_review(&reviewed);
        assert!(f.graph.as_ref().unwrap().folded());
        f.review = Some(reviewed.clone());
        f.graph_open = Some(true);
        let requests = a.sent.len();
        assert_eq!(reveal_input(&mut a, 7).as_deref(), Some("wd-review-coin-7"));
        assert!(reveal_input(&mut a, MAX_INPUTS).is_none());
        let f = a.wallets.detail.draft.as_mut().unwrap();
        assert_eq!(f.review_page, 1);
        assert!(f.details && same_inputs(f, &reviewed));
        assert_eq!(f.review.as_ref(), Some(&reviewed));
        f.signing = false;
        f.choosing = true;
        quote::scene(f, "w");
        assert_eq!(reveal_input(&mut a, 6).as_deref(), Some("wd-selected-6"));
        let f = a.wallets.detail.draft.as_mut().unwrap();
        assert!(!f.choosing && same_inputs(f, &reviewed));
        assert_eq!(f.page, 1);
        f.selected.pop_last();
        assert!(reveal_input(&mut a, 1).is_none());
        assert_eq!(a.sent.len(), requests);
    }
}
