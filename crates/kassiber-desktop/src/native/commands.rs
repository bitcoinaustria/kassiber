//! The native command list doubles as the keyboard reference on every platform.
use super::menu::{self, Entry, MenuState};
use crate::{app::App, i18n::t, settings::controls, shell, theme::Tk};
use rune::{El, Key, KeyEvent, TextEdit, Tx, col, text};
use rune_kit::TextInput;

#[derive(Default)]
pub struct Panel {
    filter: TextEdit,
    selected: Option<&'static str>,
    shortcuts: bool,
}

pub fn root(body: El, layer: Vec<El>, native: bool) -> El {
    let root = rune_kit::root(body, layer).on_window_focus(super::lifecycle::focus);
    if native || cfg!(target_os = "macos") {
        root
    } else {
        root.on_menu_bar_key(menu_key)
    }
}

fn menu_key(a: &mut App, ev: &KeyEvent, _: &mut Tx) -> bool {
    if ev.mods.ctrl
        || ev.mods.cmd
        || ev.mods.shift
        || !matches!(
            ev.key,
            Key::Function(10)
                | Key::Modifier {
                    modifier: rune::Modifier::AltLeft,
                    pressed: false
                }
        )
    {
        return false;
    }
    open(a, false);
    true
}

pub fn open(a: &mut App, shortcuts: bool) {
    if a.native.prompt.is_some() || crate::wallets::private_dialog_open(a) {
        return;
    }
    a.shell.close_popups();
    a.native.find = None;
    let mut p = Panel {
        shortcuts,
        ..Default::default()
    };
    p.filter.focused = true;
    p.selected = rows(a, &p).first().map(|e| e.id);
    a.native.commands = Some(p);
}
fn close(a: &mut App) {
    a.native.commands = None;
}

pub fn shortcut(e: &Entry) -> Option<String> {
    let s = e.accel?;
    Some(if let Some(k) = s.strip_prefix("cmd+") {
        shell::sidebar::shortcut(
            &k.trim_start_matches("shift+").to_uppercase(),
            k.starts_with("shift+"),
        )
    } else {
        s.to_uppercase()
    })
}

fn section(e: &Entry, a: &App) -> String {
    match e.place {
        menu::Place::App => "Kassiber".to_owned(),
        menu::Place::Menu(m) => {
            menu::rune_label(rune::Label::Menu(m), a.prefs.lang).unwrap_or_else(|| m.to_owned())
        }
    }
}

pub fn fields(e: &Entry, a: &App) -> String {
    let section = section(e, a);
    let aliases = match e.id {
        "kassiber:toggle-sensitive" => "hide amounts privacy verbergen ausblenden beträge",
        "kassiber:settings:backends" => "bitcoin server node electrum rpc verbindungen",
        "kassiber:workflow:data-backup" => "backup sicherung",
        menu::SHORTCUTS => "keyboard keys tastatur kürzel shortcuts",
        menu::LOCK => "lock sperren",
        _ => "",
    };
    format!(
        "{} {} {} {}",
        section,
        e.text.get(a.prefs.lang),
        shortcut(e).unwrap_or_default(),
        aliases
    )
    .to_lowercase()
}

fn rows(a: &App, p: &Panel) -> Vec<&'static Entry> {
    matching(a, p, false)
}

// Keep unavailable wallet actions discoverable without making them keyboard targets.
fn matching(a: &App, p: &Panel, show_disabled: bool) -> Vec<&'static Entry> {
    let lower = p.filter.text.to_lowercase();
    let state = MenuState::of(a);
    menu::ENTRIES
        .iter()
        .filter(|e| {
            !e.id.is_empty()
                && (!p.shortcuts || e.accel.is_some())
                && (state.enabled(e.gate)
                    || (show_disabled
                        && state.enabled(menu::Gate::Workspace)
                        && matches!(e.gate, menu::Gate::Wallet(_) | menu::Gate::Maintenance)))
        })
        .filter(|e| {
            let words = fields(e, a);
            lower.split_whitespace().all(|w| words.contains(w))
        })
        .collect()
}

pub fn key(a: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(p) = &a.native.commands else {
        return false;
    };
    if ev.key == Key::Escape {
        close(a);
        return true;
    }
    // Tab can leave the filter for the dialog close control. Respect that focus.
    if tx.focused().is_some() && !tx.focus_within("command-filter") {
        return false;
    }
    let list = rows(a, p);
    let len = list.len();
    let current = list.iter().position(|e| Some(e.id) == p.selected);
    match ev.key {
        Key::Up | Key::Down if len > 0 => {
            let i = match (current, ev.key == Key::Down) {
                (Some(i), true) => (i + 1) % len,
                (Some(i), false) => (i + len - 1) % len,
                (None, true) => 0,
                (None, false) => len - 1,
            };
            let id = list[i].id;
            a.native.commands.as_mut().unwrap().selected = Some(id);
            tx.scroll_into_view(format!("command-{id}"));
        }
        Key::Enter => {
            if let Some(e) = current.map(|i| list[i])
                && !p.shortcuts
            {
                close(a);
                menu::fire(a, tx, e.id);
            }
        }
        _ => return false,
    }
    true
}

pub fn overlay(a: &App, tk: &Tk, layer: &mut Vec<El>) {
    let Some(p) = &a.native.commands else { return };
    let label = t(if p.shortcuts {
        "chrome:desktop.shortcuts"
    } else {
        "chrome:desktop.commands"
    });
    let state = MenuState::of(a);
    let entries = matching(a, p, true);
    let active = entries
        .iter()
        .find(|e| Some(e.id) == p.selected && state.enabled(e.gate))
        .map(|e| format!("command-{}", e.id));
    let input = TextInput::new(&p.filter)
        .active_descendant(active)
        .label(label.clone())
        .placeholder(t("chrome:desktop.keywords"))
        .on_edit_opt(|a: &mut App| a.native.commands.as_mut().map(|p| &mut p.filter))
        .on_change(|a: &mut App, tx: &mut Tx| {
            let first = a
                .native
                .commands
                .as_ref()
                .and_then(|p| rows(a, p).first().map(|e| e.id));
            if let Some(p) = a.native.commands.as_mut() {
                p.selected = first;
            }
            tx.scroll_to_y("command-list", 0.);
        })
        .on_key(key)
        .build(&tk.kit())
        .key("command-filter")
        .autofocus()
        .w_full();
    let mut list = col()
        .key("command-list")
        .role("listbox")
        .label(label.clone())
        .w_full()
        .h(tk
            .r(17.)
            .min((shell::window_h(a) - tk.r(13.)).max(tk.r(6.))))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    if entries.is_empty() {
        list = list.child(
            text(t("chrome:shell.searchNoMatches"))
                .font(tk.tsm(400.))
                .color(tk.muted_fg)
                .padding(tk.r(0.75)),
        );
    }
    let mut group = None;
    for e in entries {
        if group != Some(e.place) {
            group = Some(e.place);
            list = list.child(shell::menu_label(tk, &section(e, a)));
        }
        let id = e.id;
        let mut r = shell::menu_row(
            tk,
            format!("command-{id}"),
            None,
            &e.text.get(a.prefs.lang),
            shortcut(e).as_deref(),
        );
        let enabled = state.enabled(e.gate);
        let selected = enabled && Some(id) == p.selected;
        r = r.role("option").a11y_selected(selected).focusable(false);
        if selected {
            r = r.fill(tk.row_active);
        }
        if !enabled {
            r = r.disabled(true).opacity(0.55);
        } else if !p.shortcuts {
            r = r.on_press(move |a: &mut App, tx: &mut Tx| {
                if a.native
                    .commands
                    .as_ref()
                    .is_some_and(|p| !p.shortcuts && rows(a, p).iter().any(|e| e.id == id))
                {
                    close(a);
                    menu::fire(a, tx, id)
                }
            });
        }
        list = list.child(r);
    }
    let body = col()
        .w_full()
        .gap(tk.r(0.75))
        .child(controls::dialog_title(tk, label))
        .child(input)
        .child(list);
    controls::dialog(a, tk, layer, "commands", tk.r(32.), body, close, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace() -> App {
        let mut a = crate::app::tests::quiet_app();
        a.onboarding.identity = Some(Default::default());
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::scene_reply(serde_json::json!({"activeProfileId":"p"}), None),
        );
        a
    }

    #[test]
    fn unavailable_selection_cannot_activate_its_new_neighbor() {
        let mut a = workspace();
        open(&mut a, false);
        a.native.commands.as_mut().unwrap().selected = Some(menu::REFRESH);
        assert!(
            rows(&a, a.native.commands.as_ref().unwrap())
                .iter()
                .any(|e| e.id == menu::REFRESH)
        );
        a.locked = true;
        let before = a.sent.len();
        let event = KeyEvent {
            key: Key::Enter,
            mods: Default::default(),
        };
        assert!(key(&mut a, &event, &mut Tx::default()));
        assert!(a.native.commands.is_some());
        assert_eq!(a.sent.len(), before);
    }

    #[test]
    fn lock_precedes_the_command_panel_and_confirmation() {
        for prompt in [false, true] {
            let mut a = workspace();
            if prompt {
                a.native.prompt = Some(super::super::lifecycle::Prompt::Quit);
            } else {
                open(&mut a, false);
            }
            let event = KeyEvent {
                key: Key::Command('l'),
                mods: Default::default(),
            };
            assert!(crate::on_key_app(&mut a, &event, &mut Tx::default()));
            assert!(a.locked && a.native.prompt.is_none() && a.native.commands.is_none());
        }
    }
}
