//! Sources below the drop area (custom tables already have a button there): what works today, what is still
//! early (its switch is in the developer settings) and what is planned.
use rune::{Cx, El, Tx, col, row, text};

use crate::app::App;
use crate::i18n::t;
use crate::icons as I;
use crate::overview::add_connection::{Art, Frame, Source};
use crate::overview::catalog::{CATEGORIES, DEVICES, SOURCES};
use crate::theme::Tk;
use crate::ui::ic;
use crate::ui::oneline::{Cut, revealed};
use crate::wallets::add;

/// The sources a file can be set up with (dev-only ones need developer tools).
pub(super) fn available(app: &App) -> impl Iterator<Item = &'static Source> + use<> {
    let early = app.prefs.developer_tools;
    let shown = SOURCES.iter().filter(move |s| early || !s.dev_only);
    shown.filter(|s| !add::meta::history_only(s.id))
}

/// The entry that stands for `src` in the list: an exchange has one, for its key and its files.
pub(super) fn entry_of(src: &'static Source) -> &'static Source {
    let id = add::meta::listed_under(src.id);
    let entry = id.and_then(|id| SOURCES.iter().find(|s| s.id == id));
    entry.unwrap_or(src)
}

/// One entry for each source of `category`, the hardware wallets too. What works comes first.
fn listed(app: &App, category: &str) -> Vec<&'static Source> {
    let sources = SOURCES
        .iter()
        .filter(|s| !add::meta::table_source(s.id))
        .filter(|s| !add::meta::history_only(s.id) && add::meta::listed_under(s.id).is_none())
        .chain(DEVICES);
    let mut all: Vec<_> = sources.filter(|s| s.category == category).collect();
    all.sort_by_key(|s| (s.planned, early(app, s)));
    all
}

fn early(app: &App, src: &Source) -> bool {
    src.dev_only && !app.prefs.developer_tools
}

fn open(app: &mut App, id: &'static str) {
    if DEVICES.iter().any(|d| d.id == id) {
        return add::open_brand(app, id);
    }
    let Some(src) = SOURCES.iter().find(|s| s.id == id && !s.planned) else {
        return;
    };
    if early(app, src) {
        // The switch is the gate; the entry only shows where it is.
        crate::settings::open_section(app, "developer#earlyFeatures");
    } else {
        add::open(app, Some(id));
    }
}

fn logo(app: &App, cx: &Cx<App>, tk: &Tk, src: &'static Source) -> El {
    let side = tk.r(1.75);
    let slot = row().size(side, side).center().a11y_hidden();
    if let Art::Icon(icon) = &src.art {
        return slot.child(ic(icon, tk.r(1.125), tk.muted_fg));
    }
    match src.frame {
        Frame::Fill(plate) => slot
            .radius(tk.r(0.375))
            .fill(rune::color::hex(plate).expect("hex"))
            .child(add::picker::art(app, cx, tk, src, tk.r(1.35), side, side)),
        Frame::Default => slot.child(add::picker::art(app, cx, tk, src, tk.r(1.6), side, side)),
    }
}

/// A logo and a name; `tag` says why it cannot be set up yet.
fn entry(tk: &Tk, id: &str, logo: El, title: String, tag: Option<String>) -> El {
    row()
        .key(format!("imports-source-{id}"))
        .w_full()
        .min_w(0.)
        .min_h(tk.r(2.75))
        .px(tk.r(0.5))
        .gap(tk.r(0.625))
        .center_y()
        .radius(tk.r(0.5))
        .role("button")
        .label(match &tag {
            Some(tag) => format!("{title}: {tag}"),
            None => title.clone(),
        })
        .child(logo)
        .child(
            revealed(title, Cut::End)
                .font(tk.tsm(400.))
                .color(tk.fg)
                .shrink(),
        )
        .children(tag.map(|tag| text(tag).font(tk.txs(400.)).color(tk.muted_fg)))
}

fn pressable(tk: &Tk, entry: El, press: impl Fn(&mut App, &mut Tx) + 'static) -> El {
    entry
        .focusable(true)
        .hover(tk.row_hover)
        .focus_highlight(tk.accent)
        .cursor(rune::Cursor::Pointer)
        .on_press(press)
}

fn source(app: &App, cx: &Cx<App>, tk: &Tk, src: &'static Source) -> El {
    let id = src.id;
    let tag = if src.planned {
        Some(t("review:imports.actionPlanned"))
    } else {
        early(app, src).then(|| t("review:imports.early"))
    };
    let logo = logo(app, cx, tk, src);
    let entry = entry(tk, id, logo, src.title(), tag).help(src.description());
    if src.planned {
        return entry.disabled(true).opacity(0.55);
    }
    pressable(tk, entry, move |a: &mut App, _: &mut Tx| open(a, id))
}

/// Bank statements have no setup: Smart Import reads the file and asks for the account.
fn statement(tk: &Tk) -> El {
    let side = tk.r(1.75);
    let logo = row().size(side, side).center().a11y_hidden().child(ic(
        &I::LANDMARK,
        tk.r(1.125),
        tk.muted_fg,
    ));
    let title = t("connections:inbox.statement");
    let entry = entry(tk, "statement", logo, title, None).help(t("review:imports.statementHint"));
    pressable(tk, entry, |a: &mut App, tx: &mut Tx| {
        super::inbox::pick(a, tx, false)
    })
}

pub(super) fn view(app: &App, cx: &Cx<App>, tk: &Tk) -> El {
    let width = cx
        .layout_size("imports-sources")
        .map_or_else(|| tk.r(60.), |[w, _]| w);
    let gap = tk.r(0.5);
    let columns = (((width + gap) / (tk.r(15.) + gap)) as usize).clamp(1, 5);
    let cell = (width - gap * (columns - 1) as f32) / columns as f32;
    let groups = CATEGORIES.iter().map(|category| {
        let mut entries: Vec<El> = listed(app, category.id)
            .into_iter()
            .map(|src| source(app, cx, tk, src))
            .collect();
        if category.id == "files" {
            entries.insert(0, statement(tk));
        }
        let mut entries = entries.into_iter().peekable();
        let mut grid = col().w_full();
        while entries.peek().is_some() {
            grid = grid.child(
                row().w_full().gap(gap).children(
                    (0..columns)
                        .map(|_| entries.next().unwrap_or_else(col).w(cell))
                        .collect::<Vec<_>>(),
                ),
            );
        }
        col()
            .key(format!("imports-group-{}", category.id))
            .w_full()
            .gap(tk.r(0.25))
            .child(
                text(category.label())
                    .font(tk.txs(500.))
                    .color(tk.muted_fg)
                    .role("heading")
                    .pl(tk.r(0.5)),
            )
            .child(grid)
    });
    col()
        .key("imports-sources")
        .w_full()
        .gap(tk.r(1.25))
        .children(groups)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_source_has_one_entry_and_a_gate_where_it_needs_one() {
        let mut app = crate::app::tests::quiet_app();
        let groups = CATEGORIES.iter().flat_map(|c| listed(&app, c.id));
        let ids: Vec<_> = groups.map(|s| s.id).collect();
        for src in SOURCES.iter().chain(DEVICES) {
            let entry = ids.iter().filter(|id| **id == src.id).count();
            let own = !add::meta::table_source(src.id)
                && !add::meta::history_only(src.id)
                && entry_of(src).id == src.id;
            assert_eq!(entry, usize::from(own), "{}", src.id);
        }
        // An early source leads to its switch, a planned one nowhere, the others to their setup.
        open(&mut app, "zeus");
        open(&mut app, "lnd");
        assert!(!app.ov.add_open);
        open(&mut app, "bitstamp");
        assert!(app.ov.add_open);
    }
}
