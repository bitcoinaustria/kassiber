//! Shell keyboard shortcuts ("mod" = ⌘ on macOS, Ctrl elsewhere), as AppShell.tsx,
//! appWorkflowHotkeys.ts, shellNavigation.ts and the native menu accelerators bind them.

use rune::{Key, KeyEvent, Tx};

use crate::app::App;

pub fn on_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = ev.mods;
    if m.alt && matches!(ev.key, Key::Text(_) | Key::Command(_)) {
        return false;
    }
    // ⌘L locks from anywhere; locked, only the passphrase unlocks (the menu item is disabled).
    if ev.is_command('l') && !m.shift {
        super::overlays::lock(app);
        return true;
    }
    if app.locked {
        return super::overlays::on_lock_key(app, ev, tx);
    }
    if tx.focused().is_none() && crate::assistant::panel::cycle_key(app, ev, tx) {
        return true;
    }
    match &ev.key {
        Key::Escape if app.shell.donate_confirm => {
            app.shell.donate_confirm = false;
            true
        }
        Key::Escape if app.shell.popup.is_some() => {
            app.shell.popup = None;
            true
        }
        Key::Escape if super::sidebar::escape(app) => true,
        Key::Left if m.alt && !m.cmd => {
            app.go_back();
            true
        }
        Key::Right if m.alt && !m.cmd => {
            app.go_forward();
            true
        }
        Key::BrowserBack => {
            app.go_back();
            true
        }
        Key::BrowserForward => {
            app.go_forward();
            true
        }
        Key::Command('[') => {
            app.go_back();
            true
        }
        Key::Command(']') => {
            app.go_forward();
            true
        }
        Key::Command('s') if m.shift => {
            crate::native::menu::fire(app, tx, crate::native::menu::REFRESH);
            true
        }
        Key::Command('-' | '=' | '+' | '0' | 'h') if crate::settings::showing(app) => {
            crate::native::menu::fire_accelerator(app, ev, tx)
        }
        Key::Command(_) => crate::native::menu::on_key(app, ev, tx),
        _ => false,
    }
}
