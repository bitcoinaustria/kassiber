//! Keep layout proportional to the visible page. Filtering runs on edits,
//! and nearby transaction pages reuse the same daemon response.
use super::*;
use crate::format::count;

const WALLETS: usize = 6;
pub(super) const CHANGES: usize = 10;

#[derive(Default)]
pub(super) struct Picker {
    search: TextEdit,
    matches: Option<Vec<usize>>,
    start: usize,
}

impl Picker {
    fn filter(&mut self, wallets: &sm::Wallets) {
        self.start = 0;
        let needle = self.search.text.trim().to_lowercase();
        self.matches = (!needle.is_empty()).then(|| {
            wallets
                .entries
                .iter()
                .enumerate()
                .filter(|(_, (_, name))| name.to_lowercase().contains(&needle))
                .map(|(i, _)| i)
                .collect()
        });
    }

    pub(super) fn visible<'a>(&self, wallets: &'a sm::Wallets) -> Vec<&'a (String, String)> {
        if let Some(matches) = &self.matches {
            matches
                .iter()
                .skip(self.start)
                .take(WALLETS)
                .filter_map(|i| wallets.entries.get(*i))
                .collect()
        } else {
            wallets
                .entries
                .iter()
                .skip(self.start)
                .take(WALLETS)
                .collect()
        }
    }
}

pub(super) fn pager(
    tk: &Tk,
    key: &str,
    start: usize,
    total: usize,
    size: usize,
    enabled: bool,
    go: impl Fn(&mut App, usize) + Copy + 'static,
) -> El {
    let last = total.saturating_sub(1) / size * size;
    let nav = |name: &str, caption: &str, target: usize| {
        let title = if matches!(name, "next" | "prev") {
            sale::label(name)
        } else {
            label(name)
        };
        button(
            tk,
            format!("{key}-{name}"),
            Variant::Outline,
            Size::Xs,
            None,
            caption,
            enabled && target != start,
        )
        .label(title.clone())
        .help(title)
        .on_press(move |a: &mut App| go(a, target))
    };
    row()
        .key(key.to_owned())
        .w_full()
        .center_y()
        .gap(tk.r(0.375))
        .flex_wrap()
        .child(
            note(
                tk,
                &format!(
                    "{}–{} / {}",
                    count(start + 1),
                    count((start + size).min(total)),
                    count(total)
                ),
            )
            .grow(1.0),
        )
        .child(nav("first", "«", 0))
        .child(nav("prev", "‹", start.saturating_sub(size)))
        .child(nav("next", "›", (start + size).min(last)))
        .child(nav("last", "»", last))
}

pub(super) fn search(tk: &Tk, c: &State, base: &Settings, enabled: bool) -> Vec<El> {
    let n = base.wallets.entries.len();
    if n <= WALLETS {
        return vec![];
    }
    let p = &c.picker;
    let total = p.matches.as_ref().map_or(n, Vec::len);
    let search = TextInput::new(&p.search)
        .label(label("searchWallet"))
        .placeholder(label("searchWallet"))
        .height(tk.r(2.25))
        .text_style(tk.tsm(400.0))
        .on_edit(|a: &mut App| &mut form(a).comparison.picker.search)
        .on_change(|a: &mut App, _: &mut Tx| {
            let f = form(a);
            if let Some(base) = &f.base {
                f.comparison.picker.filter(&base.wallets);
            }
        })
        .build(&form_kit(tk))
        .key("books-wallet-search")
        .w_full();
    let mut fields = vec![
        search,
        note(
            tk,
            &tr(
                "onboarding:books.settings.comparison.selectedWallets",
                &[("n", &count(c.group.len()))],
            ),
        ),
    ];
    if total == 0 {
        fields.push(note(tk, &label("noWallets")));
    }
    if total > WALLETS {
        fields.push(pager(
            tk,
            "books-wallet-page",
            p.start,
            total,
            WALLETS,
            enabled,
            |a, start| form(a).comparison.picker.start = start,
        ));
    }
    fields
}

fn block(c: &State, index: usize) -> usize {
    let window = (c.result["activity"]["window"].as_u64().unwrap_or(100) as usize).max(1);
    c.paging
        .filter(|(i, _)| *i == index)
        .map_or(c.positions[index], |(_, start)| start)
        / window
        * window
}

pub(super) fn offsets(c: &State) -> Vec<usize> {
    (0..c.positions.len()).map(|i| block(c, i)).collect()
}

fn go_to(a: &mut App, i: usize, start: usize) {
    let c = &mut form(a).comparison;
    if c.busy() || i >= c.positions.len() {
        return;
    }
    let loaded = block(c, i);
    if let Some(jump) = c.jumps.get_mut(i) {
        *jump = TextEdit::default();
    }
    c.paging = Some((i, start));
    c.expanded = None;
    if block(c, i) != loaded {
        preview(a);
    } else {
        c.paging = None;
        c.positions[i] = start;
    }
}

fn jump_target(text: &str, total: usize) -> Option<usize> {
    let page = text.trim().parse::<usize>().ok()?;
    let pos = page.checked_sub(1)?.checked_mul(CHANGES)?;
    (pos < total).then_some(pos)
}

pub(super) fn entries(tk: &Tk, c: &State, i: usize, start: usize, total: usize) -> El {
    let controls = pager(
        tk,
        &format!("books-entries-{i}"),
        start,
        total,
        CHANGES,
        !c.busy(),
        move |a, pos| go_to(a, i, pos),
    );
    let mut bar = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.5))
        .flex_wrap()
        .child(controls.grow(1.0).min_w(tk.r(15.0)));
    if total > 100
        && let Some(edit) = c.jumps.get(i)
    {
        let input = TextInput::new(edit)
            .label(label("jump"))
            .placeholder((start / CHANGES + 1).to_string())
            .disabled(c.busy())
            .invalid(!edit.text.is_empty() && jump_target(&edit.text, total).is_none())
            .height(tk.r(1.875))
            .text_style(tk.tsm(400.0))
            .on_edit(move |a: &mut App| &mut form(a).comparison.jumps[i])
            .on_submit(move |a: &mut App, _: &mut Tx| {
                if let Some(pos) = jump_target(&form(a).comparison.jumps[i].text, total) {
                    go_to(a, i, pos);
                }
            })
            .build(&form_kit(tk))
            .key(format!("books-page-number-{i}"))
            .w(tk.r(4.0));
        bar = bar.child(
            row()
                .gap(tk.r(0.375))
                .center_y()
                .child(text(label("page")).font(tk.txs(400.0)).color(tk.muted_fg))
                .child(input)
                .child(
                    text(format!("/ {}", count(total.div_ceil(CHANGES))))
                        .font(tk.txs(400.0))
                        .color(tk.muted_fg),
                ),
        );
    }
    if c.paging.is_some_and(|(index, _)| index == i) {
        bar = bar.child(spinner(tk, tk.r(1.0)).key(format!("books-page-loading-{i}")));
    }
    bar
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jump_accepts_only_existing_pages() {
        assert_eq!(jump_target("251", 5001), Some(2500));
        assert_eq!(jump_target("501", 5001), Some(5000));
        for bad in ["0", "-1", "502", "1.2", "18446744073709551615"] {
            assert_eq!(jump_target(bad, 5001), None);
        }
    }
    #[test]
    fn paging_keeps_the_other_scenario_and_avoids_replay_inside_a_window() {
        let mut a = crate::app::tests::quiet_app();
        let c = &mut form(&mut a).comparison;
        c.result = json!({"activity":{"window":100}});
        c.positions = vec![0, 240];
        go_to(&mut a, 0, 90);
        assert!(a.pending.is_empty());
        let c = &mut form(&mut a).comparison;
        assert_eq!(c.positions, vec![90, 240]);
        assert!(c.paging.is_none());
        c.paging = Some((0, 5000));
        assert_eq!(offsets(c), vec![5000, 200]);
    }
    #[test]
    fn large_wallet_picker_bounds_the_view_and_resets_the_page_on_search() {
        let wallets: sm::Wallets = (0..10000)
            .map(|i| (format!("id{i}"), format!("Wallet {i:04}")))
            .collect();
        let mut p = Picker {
            start: 9996,
            ..Default::default()
        };
        assert_eq!(p.visible(&wallets).len(), 4);
        p.search = te(" WAllet 998 ");
        p.filter(&wallets);
        assert_eq!(p.visible(&wallets).len(), WALLETS);
        assert_eq!(p.visible(&wallets)[0].0, "id9980");
        assert_eq!(wallets.name(&json!("id9999")), Some("Wallet 9999"));
        p.search = te("");
        p.filter(&wallets);
        assert_eq!(p.visible(&wallets)[0].0, "id0");
    }
}
