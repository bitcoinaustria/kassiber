//! Search only the current page. Never index inputs, overlay contents or hidden balances.
//! Keep targets, not a second copy of the page text.
use crate::{app::App, i18n::t, icons as I, theme::Tk, ui::icon_button};
use rune::{El, Key, KeyEvent, TextEdit, Tx, row, text};
use rune_kit::TextInput;
use std::cell::RefCell;

#[derive(Default)]
pub struct Find {
    edit: TextEdit,
    previous: Option<(String, String)>,
    selected: usize,
    targets: RefCell<Vec<String>>,
    rows: RefCell<RowHits>,
    reveal: bool,
    awaiting_layout: std::cell::Cell<bool>,
}

// Keep only indices into this book's current list. A hover, scroll, or
// animation frame must not lowercase a whole transaction history again.
#[derive(Default)]
struct RowHits {
    query: String,
    stamp: (u64, u64, usize),
    indices: Vec<usize>,
}
impl RowHits {
    fn update(&mut self, a: &App, query: &str) {
        let ui = &a.txs;
        let stamp = (ui.generation, ui.order_version, ui.filtered.len());
        if self.stamp == stamp && self.query == query {
            return;
        }
        self.stamp = stamp;
        query.clone_into(&mut self.query);
        self.indices.clear();
        if query.is_empty() {
            return;
        }
        self.indices
            .extend(ui.filtered.iter().copied().filter(|&i| {
                ui.rows.get(i).is_some_and(|row| {
                    [
                        &row.txn_id,
                        &row.label,
                        &row.date,
                        &row.wallet,
                        &row.counterparty,
                        &row.asset,
                        &row.payment_method,
                    ]
                    .iter()
                    .any(|s| s.to_lowercase().contains(query))
                })
            }));
    }
}
impl Find {
    fn count(&self) -> usize {
        self.targets.borrow().len() + self.rows.borrow().indices.len()
    }
    fn selected_id<'a>(&self, ui: &'a crate::transactions::TxUi) -> Option<&'a str> {
        let hit = self.selected.checked_sub(self.targets.borrow().len())?;
        let rows = self.rows.borrow();
        if rows.stamp != (ui.generation, ui.order_version, ui.filtered.len()) {
            return None;
        }
        Some(ui.rows.get(*rows.indices.get(hit)?)?.id.as_str())
    }
}

pub fn open(a: &mut App, tx: &mut Tx) {
    if a.locked || crate::settings::showing(a) || crate::wallets::private_dialog_open(a) {
        return;
    }
    if a.prefs.hide_sensitive() {
        a.toast(
            crate::app::ToastTone::Info,
            &t("chrome:desktop.hidden"),
            None,
            Some("find-private"),
        );
        return;
    }
    a.shell.close_popups();
    if a.native.find.is_none() {
        let mut f = Find {
            previous: tx.focused_path().zip(tx.focused()).map(|(path, key)| {
                let parent = path.rsplit_once('/').map_or("", |(p, _)| p);
                (parent.to_owned(), key.to_owned())
            }),
            ..Default::default()
        };
        f.edit.focused = true;
        a.native.find = Some(f);
    }
    tx.focus_when_shown("find-input", true);
}
fn close(a: &mut App, tx: &mut Tx) {
    if let Some(f) = a.native.find.take() {
        match f.previous {
            Some((scope, key)) if !scope.is_empty() => tx.focus_in_path(scope, key, true),
            Some((_, key)) => tx.focus(key, true),
            None => tx.focus("app-main", true),
        }
    }
}
fn step(a: &mut App, prev: bool) {
    if let Some(f) = a.native.find.as_mut() {
        let n = f.count();
        if n > 0 {
            f.selected = (f.selected + if prev { n - 1 } else { 1 }) % n;
            f.reveal = true;
        }
    }
}

pub fn key(a: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if a.native.find.is_none() {
        return false;
    }
    match ev.key {
        Key::Enter if tx.focus_within("find-input") => step(a, ev.mods.shift),
        Key::Escape => close(a, tx),
        Key::Function(3) => step(a, ev.mods.shift),
        _ => return false,
    }
    true
}

pub fn poll(a: &mut App, tx: &mut Tx) -> bool {
    if a.locked
        || a.prefs.hide_sensitive()
        || crate::settings::showing(a)
        || crate::wallets::private_dialog_open(a)
        || a.shell.popup.is_some()
    {
        return a.native.find.take().is_some();
    }
    if let Some(f) = a.native.find.as_mut()
        && !f.awaiting_layout.get()
    {
        let count = f.count();
        let selected = f.selected.min(count.saturating_sub(1));
        if selected != f.selected {
            f.selected = selected;
            f.reveal = true;
        }
        if !std::mem::take(&mut f.reveal) {
            return false;
        }
        if let Some(k) = f.targets.borrow().get(f.selected) {
            tx.scroll_center(k.clone());
        } else if let Some(id) = f.selected_id(&a.txs) {
            tx.scroll_center_in_instant("txs-scroll", id.to_owned());
        }
        return true;
    }
    false
}

fn has_table(el: &El) -> bool {
    el.key.as_deref() == Some("txs-scroll") || el.children.iter().any(has_table)
}

fn visit(el: &mut El, query: &str, hits: &mut Vec<String>, selected: usize, tk: &Tk) {
    if el.cold.input.is_some()
        || el.cold.a11y.secure
        || el.cold.a11y.hidden
        || el.vis.opacity <= 0.
        || el.vis.layer_opacity <= 0.
        || el.vis.blur > 0.
        || el.flags.has(rune::el::ElFlags::INERT)
    {
        return;
    }
    if let Some(label) = &el.text
        && label.content_str().to_lowercase().contains(query)
    {
        let n = hits.len();
        if el.key.as_deref().is_none() {
            *el = std::mem::replace(el, rune::el()).key(format!("find-hit-{n}"));
        }
        hits.push(el.key.as_deref().unwrap().to_owned());
        *el = std::mem::replace(el, rune::el())
            .fill(if n == selected {
                tk.primary
            } else {
                tk.row_active
            })
            .color(if n == selected { tk.primary_fg } else { tk.fg });
    }
    for child in &mut el.children {
        visit(child, query, hits, selected, tk)
    }
}

pub fn selected_row(a: &App, id: &str) -> bool {
    a.native
        .find
        .as_ref()
        .is_some_and(|f| f.selected_id(&a.txs) == Some(id))
}

pub fn mount(a: &App, tk: &Tk, page: &mut El, layer: &mut Vec<El>) {
    let Some(f) = &a.native.find else { return };
    if a.locked
        || a.prefs.hide_sensitive()
        || crate::settings::showing(a)
        || crate::wallets::private_dialog_open(a)
    {
        return;
    }
    let mut hits = f.targets.borrow_mut();
    hits.clear();
    let q = f.edit.text.trim().to_lowercase();
    if !q.is_empty() {
        visit(page, &q, &mut hits, f.selected, tk);
    }
    f.rows.borrow_mut().update(
        a,
        if a.route.path() == "/transactions" && !q.is_empty() && has_table(page) {
            &q
        } else {
            ""
        },
    );
    drop(hits);
    f.awaiting_layout.set(false);
    let count = f.count();
    let label = t("chrome:desktop.find");
    let field = TextInput::new(&f.edit)
        .plain()
        .label(label.clone())
        .placeholder(label)
        .on_edit_opt(|a: &mut App| a.native.find.as_mut().map(|f| &mut f.edit))
        .on_change(|a: &mut App, tx: &mut Tx| {
            if let Some(f) = a.native.find.as_mut() {
                f.selected = 0;
                f.targets.get_mut().clear();
                *f.rows.get_mut() = Default::default();
                f.awaiting_layout.set(true);
                f.reveal = true;
                tx.wake_after(std::time::Duration::from_millis(16));
            }
        })
        .on_key(key)
        .build(&tk.kit())
        .key("find-input")
        .min_w(0.)
        .grow(1.);
    let position = if q.is_empty() {
        String::new()
    } else {
        format!("{} / {}", (f.selected + 1).min(count), count)
    };
    let bar = row()
        .key("find-bar")
        .w(tk.r(24.))
        .center_y()
        .gap(tk.r(0.25))
        .pl(tk.r(0.75))
        .pr(tk.r(0.25))
        .py(tk.r(0.25))
        .child(field)
        .child(text(position).font(tk.txs(500.)).color(tk.muted_fg))
        .child(
            icon_button(
                tk,
                "find-previous",
                &I::CHEVRON_UP,
                &t("chrome:desktop.previous"),
            )
            .disabled(count == 0)
            .on_press(|a: &mut App| step(a, true)),
        )
        .child(
            icon_button(tk, "find-next", &I::CHEVRON_DOWN, &t("chrome:desktop.next"))
                .disabled(count == 0)
                .on_press(|a: &mut App| step(a, false)),
        )
        .child(icon_button(tk, "find-close", &I::X, &t("common:actions.close")).on_press(close));
    layer.push(super::glass(tk, bar).pin(
        None,
        Some(super::titlebar::height() + tk.r(0.5)),
        Some(tk.r(1.)),
        None,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Privacy, tests::quiet_app};

    #[test]
    fn expanded_assistant_searches_the_conversation_instead_of_the_page() {
        use crate::assistant::model::{Msg, Role};
        let size = (1440., 900.);
        let spec = rune::AppSpec::new("Find", size, quiet_app, crate::view);
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        rt.update(|a, tx| {
            a.locked = false;
            a.onboarding.identity = Some(Default::default());
            a.route = crate::app::Route("/overview".into());
            a.prefs.privacy = Privacy::Normal;
            a.prefs.ai_features = true;
            a.assistant
                .messages
                .push(Msg::new("question", Role::User, "Unique chat phrase"));
            crate::assistant::expand(a);
            open(a, tx);
            a.native.find.as_mut().unwrap().edit.text = "Unique chat phrase".into();
        });
        rt.frame(1. / 60.);
        assert_eq!(rt.state.native.find.as_ref().unwrap().count(), 1);
        rt.update(|a, _| a.go_back());
        rt.frame(1. / 60.);
        assert_eq!(rt.state.native.find.as_ref().unwrap().count(), 0);
    }

    #[test]
    fn cached_row_matches_track_appends_replacements_and_filter_changes() {
        let mut a = quiet_app();
        let mut row = crate::transactions::model::Row::parse(&serde_json::json!({"id":"a"}));
        row.label = "Übertrag".into();
        a.txs.rows.push(row);
        let mut hits = RowHits::default();
        hits.update(&a, "über");
        assert!(hits.indices.is_empty());
        a.txs.filtered.push(0);
        hits.update(&a, "über");
        assert_eq!(hits.indices, [0]);
        a.txs.rows[0].label = "Other".into();
        a.txs.generation += 1;
        hits.update(&a, "über");
        assert!(hits.indices.is_empty());
        hits.update(&a, "other");
        assert_eq!(hits.indices, [0]);
        a.txs.filtered.clear();
        a.txs.order_version += 1;
        hits.update(&a, "other");
        assert!(hits.indices.is_empty());
    }

    #[test]
    fn excludes_concealed_subtrees_and_forgets_the_query_in_privacy_mode() {
        let mut a = quiet_app();
        a.prefs.privacy = Privacy::Normal;
        let mut tx = Tx::default();
        open(&mut a, &mut tx);
        a.native.find.as_mut().unwrap().edit.text = "test".into();
        let mut page = row()
            .child(text("Test"))
            .child(text("test").secure())
            .child(row().inert().child(text("test")))
            .child(text("test").blur(8.))
            .child(text("test").opacity(0.));
        mount(&a, &Tk::new(false, 1.), &mut page, &mut vec![]);
        assert_eq!(a.native.find.as_ref().unwrap().targets.borrow().len(), 1);
        a.prefs.privacy = Privacy::HideAmounts;
        assert!(poll(&mut a, &mut tx));
        open(&mut a, &mut tx);
        assert!(a.native.find.is_none());
    }
}
