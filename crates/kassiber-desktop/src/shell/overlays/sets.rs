//! Choose a database on the lock card, before unlocking it.
use super::*;
use crate::ui::popup::{Popup, TriggerExt};

#[derive(Default)]
pub(crate) struct Catalog {
    choices: Vec<Choice>,
    open: bool,
}

struct Choice {
    id: String,
    alias: String,
    root: String,
    encrypted: bool,
    current: bool,
}

impl Catalog {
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
        .into_iter()
        .flatten()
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
                current: crate::onboarding::current_project(p, app.daemon.data_root()),
            })
        })
        .collect();
    Catalog {
        choices,
        open: false,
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
    app.lock.sets.open = false;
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
    app.lock = LockUi {
        sets: std::mem::take(&mut app.lock.sets),
        pending_project,
        ..Default::default()
    };
}

pub(super) fn selector(app: &App, tk: &Tk, layer: &mut Vec<El>, title: El) -> El {
    const KEY: &str = "sh-lock-sets";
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
    if open {
        let mut menu = Popup::menu(KEY, |a: &mut App| a.lock.sets.open = false);
        for c in &catalog.choices {
            let checked = selected(app, c);
            let id = c.id.clone();
            let state = t(if c.encrypted {
                "chrome:lock.encrypted"
            } else {
                "onboarding:stepper.summary.plaintext"
            });
            let item = row()
                .w_full()
                .center_y()
                .gap(tk.r(0.625))
                .padding(tk.r(0.75))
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
                .on_press(move |a: &mut App| choose(a, &id));
            menu.item(
                item,
                format!("sh-lock-set-{}", c.id),
                c.alias.clone(),
                true,
                checked,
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
    row()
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
        .child(ic(&I::CHEVRONS_UP_DOWN, tk.r(1.125), tk.muted_fg))
        .menu_trigger(open, move |a: &mut App| a.lock.sets.open = !open)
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

    #[test]
    fn changing_target_clears_the_draft_and_waits_for_explicit_unlock() {
        let mut a = locked();
        assert_eq!(a.lock.sets.choices.len(), 3);
        assert!(a.read("ui.projects.list").is_none());
        a.lock.passphrase = TextEdit::new("discarded");
        a.lock.revealed = true;
        a.lock.error = Some("old".into());
        a.lock.enroll_touch_id = Some(true);
        let sent = a.sent.len();
        choose(&mut a, "b");
        assert!(a.locked && a.passphrase_required());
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
