//! Choose a database on the lock card, before unlocking it.
use super::*;
use crate::ui::popup::{self, Popup};
use rune::{Key, KeyEvent, Tx};

const ROW_HEIGHT: f32 = 2.5;
const VISIBLE_ROWS: f32 = 7.;
const KEY: &str = "sh-lock-sets";
const LIST: &str = "sh-lock-set-list";
const SEARCH: &str = "sh-lock-set-search";

#[derive(Default)]
pub(crate) struct Catalog {
    choices: Vec<Choice>,
    pub(super) open: bool,
    query: TextEdit,
    cursor: usize,
}

struct Choice {
    id: String,
    alias: String,
    root: String,
    encrypted: bool,
    security_key: bool,
    current: bool,
}

impl Catalog {
    fn searchable(&self) -> bool {
        self.choices.len() >= 6
    }

    fn matches(&self) -> Vec<&Choice> {
        let q = self.query.text.trim().to_lowercase();
        self.choices
            .iter()
            .filter(|c| q.is_empty() || c.alias.to_lowercase().contains(&q))
            .collect()
    }

    fn close(&mut self) {
        self.open = false;
        self.query = TextEdit::default();
        self.cursor = 0;
    }

    pub fn available(&self) -> bool {
        self.choices.len() > 1
    }
}

/// Keep only the public catalog fields needed by the selector and the existing
/// per-root unlock flow. Never use a profile snapshot as a fallback.
pub(crate) fn catalog(app: &App) -> Catalog {
    if app.onboarding.seed_explicit || app.demo.active.is_some() {
        return Catalog::default();
    }
    let choices = app
        .read("ui.projects.list")
        .and_then(|v| v["projects"].as_array())
        .map(|sets| crate::shell::books::ordered_sets(sets))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            let field = |key: &str| {
                p[key]
                    .as_str()
                    .filter(|v| !v.trim().is_empty())
                    .map(str::to_owned)
            };
            Some(Choice {
                id: field("id")?,
                alias: field("name")?,
                root: field("data_root")?,
                encrypted: p["encrypted"].as_bool()?,
                security_key: p["security_key"] == true,
                current: crate::onboarding::current_project(p, app.daemon.data_root()),
            })
        })
        .collect();
    Catalog {
        choices,
        ..Default::default()
    }
}

fn selected(app: &App, choice: &Choice) -> bool {
    app.lock
        .pending_project
        .as_ref()
        .map_or(choice.current, |p| p["id"] == choice.id)
}

fn choose(app: &mut App, id: &str) {
    if !app.locked || app.lock.submitting || app.lock.touch_submitting || app.demo.busy() {
        return;
    }
    app.lock.sets.close();
    let Some(choice) = app.lock.sets.choices.iter().find(|c| c.id == id) else {
        return;
    };
    if selected(app, choice) {
        return;
    }
    // Returning to the daemon's own database must use daemon.unlock. A
    // pending selection elsewhere may have left its previous handle open.
    let pending_project = (!choice.current).then(|| serde_json::json!({
        "id": choice.id, "name": choice.alias, "data_root": choice.root, "encrypted": choice.encrypted
    }));
    app.encrypted = choice.encrypted;
    app.daemon_auth_required = false;
    app.secrets.status = None;
    // Choosing a target cancels any queued launch prompt. Only Unlock may open it.
    app.secrets.auto_prompt_pending = false;
    let security_key = choice.security_key;
    *app.lock = LockUi {
        security_key,
        sets: std::mem::take(&mut app.lock.sets),
        pending_project,
        ..Default::default()
    };
}

pub(super) fn selector(app: &App, tk: &Tk, layer: &mut Vec<El>, title: El) -> El {
    let encrypted = app.passphrase_required();
    let state = t(if encrypted {
        "chrome:lock.encrypted"
    } else {
        "onboarding:stepper.summary.plaintext"
    });
    let folder = ic(
        crate::shell::books::folder(encrypted),
        tk.r(1.25),
        tk.muted_fg,
    )
    .key("sh-lock-book")
    .role("img")
    .label(state.clone())
    .help(state.clone());
    let catalog = &app.lock.sets;
    if !catalog.available() {
        return row()
            .center_y()
            .gap(tk.r(0.625))
            .child(folder)
            .child(title.max_w(250.));
    }
    let label = t("onboarding:books.sets.choose");
    let enabled = !app.lock.submitting && !app.lock.touch_submitting && !app.demo.busy();
    let open = catalog.open && enabled;
    if open && catalog.searchable() {
        search_popup(app, tk, layer, &label);
    } else if open {
        let mut menu = Popup::menu(KEY, |a: &mut App| a.lock.sets.close());
        for c in &catalog.choices {
            menu.item(
                choice_row(app, tk, c),
                format!("sh-lock-set-{}", c.id),
                c.alias.clone(),
                true,
                selected(app, c),
            );
        }
        menu.mount(
            tk,
            layer,
            col().w(300.).padding(tk.r(0.25)).label(label.clone()),
            |list| glass(tk, col().min_h(0.).child(list)),
            rune_kit::Placement::Bottom,
            tk.r(0.375),
        );
    }
    let trigger = row()
        .key(KEY)
        .role("button")
        .label(format!(
            "{label} · {} · {state}",
            book_name(app).unwrap_or_default()
        ))
        .help(label)
        .focusable(enabled)
        .disabled(!enabled)
        .center_y()
        .gap(tk.r(0.5))
        .radius(tk.r(0.5))
        .px(tk.r(0.625))
        .hover(tk.accent)
        .focus_highlight(tk.accent)
        .child(folder)
        .child(title.max_w(220.))
        .child(ic(&I::CHEVRONS_UP_DOWN, tk.r(1.125), tk.muted_fg));
    popup::trigger_tx(trigger, popup::Kind::Menu, open, move |a, tx| {
        let sets = &mut a.lock.sets;
        sets.close();
        sets.open = !open;
        if sets.open && sets.searchable() {
            tx.focus(SEARCH, tx.by_keys());
            tx.scroll_to_instant(LIST, 0., 0.);
        }
    })
}

fn choice_row(app: &App, tk: &Tk, c: &Choice) -> El {
    let checked = selected(app, c);
    let id = c.id.clone();
    let state = t(if c.encrypted {
        "chrome:lock.encrypted"
    } else {
        "onboarding:stepper.summary.plaintext"
    });
    row()
        .w_full()
        .center_y()
        .gap(tk.r(0.625))
        .h(tk.r(ROW_HEIGHT))
        .px(tk.r(0.75))
        .radius(tk.r(0.5))
        .hover(tk.accent)
        .focus_highlight(tk.accent)
        .role("menuitem")
        .label(format!("{} · {state}", c.alias))
        .child(ic(
            crate::shell::books::folder(c.encrypted),
            tk.r(1.),
            tk.muted_fg,
        ))
        .child(
            text(c.alias.clone())
                .font(tk.tsm(500.))
                .color(tk.fg)
                .grow(1.)
                .min_w(0.)
                .truncate(),
        )
        .children(checked.then(|| ic(&I::CHECK, tk.r(1.), tk.chart_btc)))
        .on_press(move |a: &mut App| choose(a, &id))
}

fn search_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let sets = &mut app.lock.sets;
    if ev.key == Key::Escape {
        sets.close();
        return true;
    }
    if !matches!(
        ev.key,
        Key::Up | Key::Down | Key::Enter | Key::PageUp | Key::PageDown
    ) {
        return false;
    }
    let choices = sets.matches();
    if choices.is_empty() {
        return true;
    }
    let i = sets.cursor.min(choices.len() - 1);
    if ev.key == Key::Enter {
        let id = choices[i].id.clone();
        choose(app, &id);
        return true;
    }
    let next = popup::step(&vec![true; choices.len()], Some(i), &ev.key).unwrap_or(i);
    tx.scroll_into_view(format!("sh-lock-set-{}", choices[next].id));
    sets.cursor = next;
    true
}

fn search_popup(app: &App, tk: &Tk, layer: &mut Vec<El>, label: &str) {
    let sets = &app.lock.sets;
    let hint = t("onboarding:books.sets.search");
    let input = TextInput::new(&sets.query)
        .label(hint.clone())
        .placeholder(hint)
        .on_edit(|a: &mut App| &mut a.lock.sets.query)
        .on_change(|a: &mut App, tx: &mut Tx| {
            a.lock.sets.cursor = 0;
            tx.scroll_to_instant(LIST, 0., 0.);
        })
        .on_key(search_key);
    let search = crate::ui::search_input(tk, input).key(SEARCH).autofocus();
    let choices = sets.matches();
    let mut list = col()
        .key(LIST)
        .w_full()
        .min_h(0.)
        .max_h(tk.r(VISIBLE_ROWS * ROW_HEIGHT))
        .role("listbox")
        .label(label.to_owned())
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    if choices.is_empty() {
        list = list.child(
            text(t("onboarding:books.sets.noMatches"))
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .padding(tk.r(0.75)),
        );
    }
    for (i, c) in choices.into_iter().enumerate() {
        let mut item = choice_row(app, tk, c)
            .key(format!("sh-lock-set-{}", c.id))
            .role("option")
            .checked(selected(app, c))
            .on_hover(move |a: &mut App| a.lock.sets.cursor = i);
        if i == sets.cursor {
            item = item.fill(tk.fg.alpha(0.10));
        }
        list = list.child(item);
    }
    let close = |a: &mut App| a.lock.sets.close();
    layer.push(rune_kit::scrim("sh-lock-set-scrim", close));
    let surface = glass(
        tk,
        col()
            .w(320.)
            .min_h(0.)
            .padding(tk.r(0.25))
            .child(col().w_full().padding(tk.r(0.25)).child(search))
            .child(el().w_full().h(1.).fill(tk.border))
            .child(list),
    )
    .role("dialog")
    .label(label.to_owned())
    .modal(true, close)
    .focus_return(KEY);
    layer.push(crate::shell::anchored(
        tk,
        surface,
        KEY,
        rune_kit::Placement::Bottom,
        tk.r(0.375),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{answer, inject, quiet_app};
    use serde_json::json;

    fn locked() -> App {
        let mut a = quiet_app();
        a.onboarding.seed_explicit = false;
        a.onboarding.identity = Some(Default::default());
        let id = inject(&mut a, "ui.projects.list", "app.projects");
        answer(
            &mut a,
            &id,
            "ui.projects.list",
            json!({"projects":[
                {"id":"a","name":"First","data_root":"/a","selected":true,"encrypted":true},
                {"id":"b","name":"Second","data_root":"/b","encrypted":true},
                {"id":"c","name":"Third","data_root":"/c","encrypted":false},
                {"id":"incomplete","name":"No encryption flag","data_root":"/d"}
            ]}),
        );
        a.pump();
        a.encrypted = true;
        a.lock_session(false);
        a
    }

    fn refused(a: &mut App, code: &str, seconds: Value) {
        let id = inject(a, "daemon.unlock", "app.unlock");
        crate::app::tests::answer_error(
            a,
            &id,
            json!({
                "code":code, "message":"sensitive path", "hint":"private hint",
                "details":{"retry_after_seconds":seconds}
            }),
        );
        a.pump();
    }

    #[test]
    fn security_key_unlock_requires_explicit_factor_and_drops_it_on_submit() {
        for recovery in [true, false] {
            let mut a = locked();
            a.lock.security_key = true;
            a.lock.recovery = recovery;
            a.lock.passphrase = TextEdit::new("synthetic passphrase");
            let before = a.sent.len();
            a.submit_unlock();
            assert!(a.lock.factor_pass.is_some() && a.lock.passphrase.text.is_empty());
            assert!(!a.lock.submitting);
            if recovery || !cfg!(windows) {
                a.submit_unlock();
            }
            assert_eq!(a.sent.len(), before);
            a.lock.factor = TextEdit::new("synthetic factor");
            a.submit_unlock();
            let (kind, args) = a.sent.last().unwrap();
            assert_eq!(kind, "daemon.unlock");
            assert!(a.lock.factor.text.is_empty());
            let auth = &args["auth_response"];
            assert_eq!(auth["passphrase_secret"], "synthetic passphrase");
            assert_eq!(auth.get("recovery_secret").is_some(), recovery);
            assert_eq!(
                auth.get("pin_secret").is_some(),
                !recovery && !cfg!(windows)
            );
            assert_eq!(auth["windows_security"] == true, !recovery && cfg!(windows));
        }
    }

    #[test]
    fn changing_method_discards_the_factor_and_back_or_sleep_drops_the_passphrase() {
        let mut a = locked();
        a.lock.security_key = true;
        a.lock.rotating = true;
        let before = a.sent.len();
        for sleep in [false, true] {
            a.lock.passphrase = TextEdit::new("synthetic passphrase");
            a.lock.revealed = true;
            super::super::unlock(&mut a);
            assert!(a.lock.factor_pass.is_some() && !a.lock.revealed);
            a.lock.factor = TextEdit::new("1234");
            a.lock.choose_factor(true, false);
            assert!(a.lock.recovery && a.lock.factor.text.is_empty());
            a.lock.factor = TextEdit::new("synthetic recovery");
            a.lock.choose_factor(false, true);
            assert!(a.lock.previous && !a.lock.recovery && a.lock.factor.text.is_empty());
            a.lock.factor_options = true;
            a.submit_unlock();
            a.lock.back();
            assert!(a.lock.factor_pass.is_some() && a.lock.previous);
            if sleep {
                crate::native::lifecycle::power(
                    &mut a,
                    rune::PowerEvent::WillSleep,
                    &mut rune::Tx::default(),
                );
            } else {
                a.lock.back();
            }
            assert!(a.lock.factor_pass.is_none() && a.lock.passphrase.text.is_empty());
            assert!(!a.lock.recovery && !a.lock.previous && !a.lock.factor_options);
            assert_eq!(a.sent.len(), before);
        }
    }

    #[test]
    fn retry_wait_blocks_both_unlock_methods_and_never_resubmits() {
        let mut a = locked();
        a.clock = 10.25;
        refused(&mut a, "local_auth_rate_limited", json!(5));
        assert_eq!(a.lock.retry_seconds, 5);
        assert!(a.lock.error.is_none());
        let sent = a.sent.len();
        a.lock.passphrase = TextEdit::new("edited");
        super::super::unlock(&mut a);
        a.submit_unlock();
        crate::secrets::start_touch_unlock(&mut a);
        assert!(!a.lock.submitting && !a.lock.touch_submitting);
        let mut tx = rune::Tx::default();
        assert!(!a.lock.poll_retry(11.0, &mut tx));
        assert!(a.lock.poll_retry(14.75, &mut tx));
        assert_eq!(a.lock.retry_seconds, 1);
        assert!(a.lock.poll_retry(15.25, &mut tx));
        assert_eq!(a.lock.retry_seconds, 0);
        assert_eq!(a.lock.passphrase.text, "edited");
        assert_eq!(a.sent.len(), sent);
        a.submit_unlock();
        assert!(a.lock.submitting);
    }

    #[test]
    fn retry_wait_belongs_to_the_selected_set() {
        let mut a = locked();
        refused(&mut a, "local_auth_rate_limited", json!(30));
        assert_eq!(a.lock.retry_seconds, 30);
        choose(&mut a, "b");
        assert_eq!(a.lock.retry_seconds, 0);
        assert!(a.locked && a.lock.error.is_none());
    }

    #[test]
    fn unlock_messages_use_local_copy_and_only_trust_valid_delays() {
        let mut a = locked();
        for (code, seconds, key) in [
            ("local_auth_rate_limited", Value::Null, "retryLater"),
            ("local_auth_rate_limited", json!(900), "retryLater"),
            ("local_auth_denied", json!(5), "passphraseFailed"),
            ("project_in_use", Value::Null, "setInUse"),
            ("missing_database", Value::Null, "setMissing"),
            ("unknown", Value::Null, "unlockFailed"),
        ] {
            refused(&mut a, code, seconds);
            assert_eq!(a.lock.error, Some(t(&format!("chrome:lock.{key}"))));
            assert_eq!(a.lock.retry_seconds, 0);
        }
    }

    #[test]
    fn large_catalog_searches_only_aliases_and_forgets_the_query() {
        let mut a = quiet_app();
        a.onboarding.seed_explicit = false;
        let projects: Vec<_> = (0..50).rev().map(|n| json!({
            "id":format!("hidden-{n}"),"name":format!("Set {n:02}"),"data_root":format!("/private/{n}"),
            "encrypted":true,"last_opened_at":format!("2026-01-01T10:00:{n:02}Z")
        })).collect();
        let id = inject(&mut a, "ui.projects.list", "app.projects");
        answer(
            &mut a,
            &id,
            "ui.projects.list",
            json!({"projects":projects}),
        );
        a.pump();
        a.lock_session(false);
        let sets = &mut a.lock.sets;
        assert_eq!(sets.choices.len(), 50);
        let labels: Vec<_> = sets
            .choices
            .iter()
            .take(5)
            .map(|c| c.alias.as_str())
            .collect();
        assert_eq!(labels, ["Set 49", "Set 48", "Set 47", "Set 00", "Set 01"]);
        sets.query = TextEdit::new("hidden");
        assert!(sets.matches().is_empty());
        sets.query = TextEdit::new("private");
        assert!(sets.matches().is_empty());
        sets.query = TextEdit::new("  SET 2 ");
        assert_eq!(sets.matches().len(), 10);
        sets.choices.truncate(6);
        assert!(sets.searchable());
        sets.choices.pop();
        assert!(!sets.searchable());
        sets.close();
        assert_eq!(sets.matches().len(), 5);
    }

    #[test]
    fn changing_target_clears_the_draft_and_waits_for_explicit_unlock() {
        let mut a = locked();
        crate::secrets::poll(&mut a, &mut Tx::default());
        assert_eq!(a.lock.sets.choices.len(), 3);
        assert!(a.read("ui.projects.list").is_none());
        a.lock.passphrase = TextEdit::new("discarded");
        a.lock.revealed = true;
        a.lock.error = Some("old".into());
        a.lock.enroll_touch_id = Some(true);
        let sent = a.sent.len();
        a.secrets.auto_prompt_pending = true;
        choose(&mut a, "b");
        crate::secrets::poll(&mut a, &mut Tx::default());
        assert!(a.locked && a.passphrase_required());
        assert!(!a.secrets.auto_prompt_pending);
        assert_eq!(book_name(&a).as_deref(), Some("Second"));
        assert_eq!(a.sent.len(), sent);
        assert!(a.lock.passphrase.text.is_empty() && !a.lock.revealed);
        assert!(a.lock.enroll_touch_id.is_none() && a.lock.error.is_none());
        a.submit_unlock();
        assert_eq!(a.sent.len(), sent);
        a.lock.passphrase = TextEdit::new("new draft");
        a.submit_unlock();
        let (kind, args) = a.sent.last().unwrap();
        assert_eq!(kind, "ui.projects.select");
        assert_eq!(args["project_id"], "b");
        assert_eq!(args["require_existing_project"], true);
        choose(&mut a, "a");
        assert_eq!(book_name(&a).as_deref(), Some("Second"));
    }

    #[test]
    fn returning_to_the_current_set_restores_normal_unlock() {
        let mut a = locked();
        a.lock.touch_submitting = true;
        choose(&mut a, "c");
        assert!(a.lock.pending_project.is_none());
        a.lock.touch_submitting = false;
        choose(&mut a, "c");
        assert!(!a.passphrase_required());
        choose(&mut a, "a");
        assert!(a.lock.pending_project.is_none());
        assert!(a.passphrase_required());
        assert_eq!(book_name(&a).as_deref(), Some("First"));
        a.lock.passphrase = TextEdit::new("first");
        a.submit_unlock();
        assert_eq!(a.sent.last().unwrap().0, "daemon.unlock");
    }
}
