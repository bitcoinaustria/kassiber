//! Package intake and authoring live outside the untrusted extension surface.
use super::super::controls::copy_button;
use super::*;
use std::path::PathBuf;

/// Both native selection and a drop inspect exactly one local file. A late
/// event cannot replace an inspection, an open history or an active session.
pub(super) fn inspect(app: &mut App, paths: &[PathBuf]) {
    let st = &app.settings.extensions;
    if !active(app)
        || app.settings.extension_write.is_some()
        || st.manage.is_some()
        || st.pending.is_some()
        || st.package.is_some()
        || st.picking.is_some()
        || st.ticket.is_some()
        || !st.module.is_empty()
    {
        return;
    }
    app.settings.extensions = State::default();
    app.settings.select = None;
    let bytes = match paths {
        [path]
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm")) =>
        {
            read_file(path, MODULE_BYTES)
        }
        _ => None,
    };
    let Some(bytes) = bytes.filter(|b| !b.is_empty()) else {
        app.settings.extensions.error = Some("settings:extensions.packageError");
        return;
    };
    let ticket = app.send_ticket("ui.extensions.inspect", json!({"module_base64":bytes}), TAG);
    app.settings.extensions.module = bytes;
    app.settings.extensions.ticket = Some(ticket);
}

pub(super) fn drop_zone(app: &App, tk: &Tk) -> El {
    let over = app.settings.extensions.drop_hover;
    let pick_file = button(
        tk,
        "ext-inspect",
        Variant::Default,
        Size::Sm,
        Some(&crate::icons::FILE_UP),
        &t("settings:extensions.inspect"),
        true,
    )
    .on_press(|a: &mut App, tx: &mut Tx| pick(a, tx, true));
    col()
        .key("ext-drop")
        .w_full()
        .radius(tk.r(0.75))
        .border(1.0, if over { tk.ring } else { tk.border })
        .border_dash(4.0, 3.0)
        .fill(if over {
            tk.accent
        } else {
            tk.muted.alpha(0.35)
        })
        .on_drop_files(|a: &mut App, paths: &[PathBuf], _: &mut Tx| {
            a.settings.extensions.drop_hover = false;
            inspect(a, paths);
        })
        .on_drop_hover(|a: &mut App, over: bool, _: &mut Tx| {
            a.settings.extensions.drop_hover = over && active(a);
        })
        .child(srow(
            app,
            tk,
            t("settings:extensions.local"),
            desc(tk, t("settings:extensions.limits")),
            vec![pick_file],
        ))
}

// Only a fixed, localized example and the public SDK guide go on the clipboard.
// No draft, chat, imported file, publisher text or book is consulted.
pub(super) fn authoring(app: &App, tk: &Tk) -> El {
    let idea = t("settings:extensions.idea");
    let guide = include_str!("../../../../ai/skill_references/extension-authoring.md");
    let assistant = format!("/extension {idea}");
    let external = format!("{idea}\n\n{guide}");
    let copy = |key: &str, title: &'static str, detail: &'static str, value: String| {
        srow(
            app,
            tk,
            t(title),
            desc(tk, t(detail)),
            vec![copy_button(app, tk, key, value, t(title))],
        )
    };
    group()
        .title(t("settings:extensions.authoring"))
        .row(para(tk, idea, tk.fg))
        .row(copy(
            "ext-copy-chat",
            "settings:extensions.chat",
            "settings:extensions.chatHint",
            assistant,
        ))
        .row(copy(
            "ext-copy-agent",
            "settings:extensions.agent",
            "settings:extensions.agentHint",
            external,
        ))
        .footer(t("settings:extensions.private"))
        .build(app, tk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Privacy, tests::quiet_app};

    #[test]
    fn only_a_single_wasm_reaches_inspection_and_drops_never_run_code() {
        let mut a = quiet_app();
        a.onboarding.identity = Some(Default::default());
        a.prefs.privacy = Privacy::Normal;
        super::super::super::open_index(&mut a, super::super::super::EXTENSIONS);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("private.WASM");
        let text = dir.path().join("other.txt");
        std::fs::write(&path, b"test").unwrap();
        std::fs::write(&text, b"test").unwrap();
        let single = std::slice::from_ref(&path);
        let count = a.sent.len();
        inspect(&mut a, &[]);
        inspect(&mut a, &[path.clone(), text.clone()]);
        inspect(&mut a, std::slice::from_ref(&text));
        std::fs::write(&path, []).unwrap();
        inspect(&mut a, single);
        assert!(a.settings.extensions.ticket.is_none());
        std::fs::write(&path, vec![0; MODULE_BYTES + 1]).unwrap();
        inspect(&mut a, single);
        assert!(a.settings.extensions.error.is_some());
        std::fs::write(&path, b"test").unwrap();
        a.prefs.privacy = Privacy::HideAmounts;
        inspect(&mut a, single);
        a.prefs.privacy = Privacy::Normal;
        a.locked = true;
        inspect(&mut a, single);
        a.locked = false;
        a.settings.extensions.picking = Some(Arc::new(()));
        inspect(&mut a, single);
        a.settings.extensions.picking = None;
        assert_eq!(a.sent.len(), count);
        inspect(&mut a, single);
        inspect(&mut a, single);
        assert_eq!(a.sent.len(), count + 1);
        let (kind, args) = a.sent.last().unwrap();
        assert_eq!(kind, "ui.extensions.inspect");
        assert_eq!(args, &json!({"module_base64":"dGVzdA=="}));
        assert!(a.settings.extensions.package.is_none());
        assert!(a.settings.extensions.error.is_none());
        // Even a pending inspection without bytes must be invalidated when hidden.
        a.settings.extensions.module.clear();
        a.prefs.privacy = Privacy::HideAmounts;
        super::super::super::step(&mut a);
        assert!(a.settings.extensions.ticket.is_none());
    }
}
