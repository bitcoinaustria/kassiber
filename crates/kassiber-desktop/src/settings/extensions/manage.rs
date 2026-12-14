//! Host-only review. All inputs except the independent invoice terms freeze
//! on preview. The daemon verifies both upgrade decisions against the source.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Invoice,
    Sale,
    Recover,
    Erase,
    Upgrade,
}
use Mode::*;

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Invoice => "settings:extensions.invoice",
            Sale => "settings:extensions.sale",
            Recover => "settings:extensions.recover",
            Erase => "settings:extensions.erase",
            Upgrade => "settings:extensions.upgrade",
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Invoice | Sale => "ui.extensions.share",
            Recover => "ui.extensions.recover",
            Erase => "ui.extensions.erase",
            Upgrade => "ui.extensions.upgrade",
        }
    }

    fn keyed(self) -> bool {
        matches!(self, Invoice | Sale | Erase)
    }
}

pub(super) struct Manage {
    mode: Mode,
    destination: Option<String>,
    terms: Option<String>,
    access: Option<String>,
    done: bool,
}

fn enter(app: &mut App, mode: Mode) {
    if !active(app) {
        return;
    }
    let st = &mut app.settings.extensions;
    let mut next = State {
        manage: Some(Manage {
            mode,
            destination: None,
            terms: None,
            access: None,
            done: false,
        }),
        ..Default::default()
    };
    if mode == Upgrade {
        next.package = st.package.take();
        next.module = std::mem::take(&mut st.module);
    }
    *st = next;
    app.settings.select = None;
}

pub(super) fn entry(app: &App, tk: &Tk) -> El {
    let mut actions = vec![
        button(
            tk,
            "ext-manage",
            Variant::Outline,
            Size::Sm,
            None,
            &t("settings:extensions.manage"),
            true,
        )
        .on_press(|a: &mut App| enter(a, Invoice)),
    ];
    if app
        .settings
        .extensions
        .package
        .as_ref()
        .and_then(|p| p.manifest.records.as_ref())
        .and_then(|s| s.read("probe"))
        .is_some()
    {
        actions.push(
            button(
                tk,
                "ext-upgrade",
                Variant::Outline,
                Size::Sm,
                None,
                &t(Upgrade.label()),
                true,
            )
            .on_press(|a: &mut App| enter(a, Upgrade)),
        );
    }
    srow(app, tk, t("settings:extensions.history"), None, actions)
}

impl Manage {
    fn ready(&self, st: &State) -> bool {
        !self.done
            && !st.history.check_file
            && st.history.path.is_some()
            && !st.history.pass.text.trim().is_empty()
            && (!self.mode.keyed() || !st.edits[0].text.trim().is_empty())
            && (self.mode == Erase || self.destination.is_some())
            && (self.mode != Invoice || st.history.review.is_none() || self.terms.is_some())
    }

    fn request(&self, st: &State) -> Option<Value> {
        if !self.ready(st) {
            return None;
        }
        let mut args =
            json!({"state":st.history.path.as_ref()?,"passphrase_secret":st.history.pass.text});
        if self.mode.keyed() {
            args["record_key"] = st.edits[0].text.clone().into();
        }
        if self.mode != Erase {
            args["destination"] = self.destination.as_ref()?.clone().into();
        }
        match self.mode {
            Upgrade => {
                args["module_base64"] = st.module.clone().into();
                args["sha256"] = st.package.as_ref()?.sha256.clone().into();
                if let Some(access) = &self.access {
                    args["access"] = access.clone().into();
                }
            }
            Invoice | Sale => {
                args["document"] = if self.mode == Invoice {
                    "invoice"
                } else {
                    "sale"
                }
                .into();
                if let Some(terms) = &self.terms {
                    args["confirmation"] = terms.clone().into();
                }
            }
            _ => {}
        }
        if let Some(review) = &st.history.review {
            if let Some(token) = review["approval"].as_str() {
                args["approval"] = token.into();
            } else if self.mode != Upgrade || self.access.is_none() {
                return None;
            }
        }
        Some(args)
    }
}

fn submit(app: &mut App) {
    let st = &app.settings.extensions;
    if !active(app) || st.ticket.is_some() || st.picking.is_some() {
        return;
    }
    let Some(m) = &st.manage else { return };
    let Some(args) = m.request(st) else { return };
    let ticket = app.send_ticket(m.mode.kind(), args, TAG);
    let st = &mut app.settings.extensions;
    st.ticket = Some(ticket);
    st.error = None;
}

pub(super) fn reply(st: &mut State, r: &Reply) {
    let m = st.manage.as_mut().unwrap();
    let v = &r.data;
    let final_step = st
        .history
        .review
        .as_ref()
        .is_some_and(|p| p["approval"].is_string());
    if r.error.is_none() {
        if final_step {
            let field = match m.mode {
                Erase => "erased",
                Upgrade => "created",
                _ => "exported",
            };
            m.done = v[field] == true;
        } else if m.mode == Upgrade && m.access.is_none() {
            if let Some(access) = v["access"].as_str() {
                m.access = Some(access.into());
                st.history.review = Some(v.clone());
                return;
            }
        } else if v["approval"].is_string() {
            st.history.review = Some(v.clone());
            return;
        }
    }
    if !m.done && !st.history.check_file {
        st.error = Some("settings:extensions.manageError");
    }
    m.access = None;
    m.terms = None;
    st.history.pass = TextEdit::default();
    st.history.review = None;
    st.edits[0] = TextEdit::default();
}

fn pick_file(app: &mut App, tx: &mut Tx, terms: bool) {
    let st = &app.settings.extensions;
    let Some(m) = &st.manage else { return };
    if !active(app)
        || st.ticket.is_some()
        || st.picking.is_some()
        || m.done
        || st.history.check_file
        || terms != st.history.review.is_some()
        || (terms && m.mode != Invoice)
    {
        return;
    }
    let ext = match (terms, m.mode) {
        (false, Invoice) => "html",
        (_, Upgrade) => "age",
        _ => "json",
    };
    let opts = FileDialogOptions {
        title: t(if terms {
            "settings:extensions.terms"
        } else {
            "settings:extensions.destination"
        }),
        ..Default::default()
    }
    .filter(ext, &[ext]);
    let token = Arc::new(());
    app.settings.extensions.picking = Some(token.clone());
    let selected = move |a: &mut App, r: rune::FileDialogResult, _: &mut Tx| {
        if !active(a)
            || !a
                .settings
                .extensions
                .picking
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(p, &token))
        {
            return;
        }
        let st = &mut a.settings.extensions;
        st.picking = None;
        let Some(m) = st.manage.as_mut() else { return };
        if matches!(r, Ok(None)) {
            return;
        }
        let path = r
            .ok()
            .flatten()
            .filter(|p| terms || !p.try_exists().unwrap_or(true))
            .and_then(|p| p.into_os_string().into_string().ok());
        st.error = path.is_none().then_some("settings:extensions.manageError");
        if terms {
            m.terms = path;
        } else {
            m.destination = path;
        }
    };
    if terms {
        tx.open_file(opts, selected);
    } else {
        tx.save_file(opts, selected);
    }
}

const OPS: [Mode; 4] = [Invoice, Sale, Recover, Erase];

pub(super) fn view(app: &App, tk: &Tk, layer: &mut Vec<El>, m: &Manage, idle: bool) -> El {
    let st = &app.settings.extensions;
    let mode = m.mode;
    let clear = button(
        tk,
        "ext-clear",
        Variant::Outline,
        Size::Sm,
        None,
        &t("settings:extensions.clear"),
        true,
    )
    .on_press(|a: &mut App| {
        a.settings.extensions = State::default();
        a.settings.select = None;
    });
    let mut g = group().row(srow(
        app,
        tk,
        t("settings:extensions.manage"),
        None,
        vec![clear],
    ));
    if st.history.check_file {
        let (key, path) = if mode == Erase {
            ("settings:extensions.checkHistory", &st.history.path)
        } else {
            ("settings:extensions.checkDestination", &m.destination)
        };
        return g
            .row(para(tk, t(key), amber_soft(tk)))
            .row(para(tk, path.as_deref().unwrap_or_default(), tk.fg))
            .build(app, tk);
    }
    if m.done {
        return g
            .row(para(
                tk,
                t(if mode == Erase {
                    "settings:extensions.erased"
                } else {
                    "settings:extensions.written"
                }),
                tk.fg,
            ))
            .build(app, tk);
    }
    let editing = idle && st.history.review.is_none();
    if mode == Upgrade {
        g = g.row(para(tk, t(mode.label()), tk.fg));
        if let Some(pkg) = &st.package {
            g = g.row(review::digest(tk, pkg));
        }
    } else {
        let label = t("settings:extensions.action");
        let choices = OPS
            .iter()
            .map(|op| opt(op.label(), t(op.label())))
            .collect();
        let picker = select(
            app,
            tk,
            layer,
            "ext-op",
            &label,
            mode.label(),
            choices,
            editing,
            None,
            |a, name| {
                if let Some(op) = OPS.into_iter().find(|op| op.label() == name) {
                    enter(a, op);
                }
            },
        );
        g = g.row(srow(app, tk, label, None, vec![picker]));
    }
    let warning = match mode {
        Erase => "settings:extensions.eraseWarning",
        Upgrade => "settings:extensions.upgradeWarning",
        Recover => "settings:extensions.recoverWarning",
        _ => "settings:extensions.exportWarning",
    };
    g = g.row(para(tk, t(warning), amber_soft(tk)));
    if st.history.review.is_none() {
        let open = button(
            tk,
            "ext-open",
            Variant::Outline,
            Size::Sm,
            None,
            &t("settings:extensions.openHistory"),
            editing,
        );
        let open = if editing {
            open.on_press(|a: &mut App, tx: &mut Tx| records::select_history(a, tx, false))
        } else {
            open
        };
        g = g.row(srow(
            app,
            tk,
            t("settings:extensions.history"),
            None,
            vec![open],
        ));
        if let Some(path) = &st.history.path {
            g = g.row(para(tk, path, tk.fg));
        }
        if mode.keyed() {
            let label = t("settings:extensions.recordKey");
            let field = input(
                tk,
                &st.edits[0],
                "ext-key",
                &label,
                "",
                false,
                editing,
                tk.r(2.0),
                false,
                |a| &mut a.settings.extensions.edits[0],
            );
            g = g.row(srow(
                app,
                tk,
                label,
                None,
                vec![col().w(tk.r(12.0)).child(field)],
            ));
        }
        let label = t("settings:extensions.passphrase");
        let field = input(
            tk,
            &st.history.pass,
            "ext-pass",
            &label,
            "",
            true,
            editing,
            tk.r(2.0),
            false,
            |a| &mut a.settings.extensions.history.pass,
        );
        g = g.row(srow(
            app,
            tk,
            label,
            None,
            vec![col().w(tk.r(12.0)).child(field)],
        ));
    }
    let reviewing = st.history.review.is_some();
    if let Some(v) = &st.history.review {
        // Labels are fixed by the host. A document is inert text, never a web view.
        // Keep the approval digests private and put the decision before long schemas.
        for (pointer, label) in [
            ("/source", "settings:extensions.history"),
            ("/destination", "settings:extensions.destination"),
            ("/key", "settings:extensions.recordKey"),
            ("/terms/due_msat", "settings:extensions.dueMsat"),
            (
                "/terms/payment_instructions",
                "settings:extensions.instructions",
            ),
            ("/count", "settings:extensions.removeCount"),
            ("/affected_sha256", "settings:extensions.groupHash"),
            ("/records", "settings:extensions.liveCount"),
            ("/erased_slots", "settings:extensions.erasedCount"),
            ("/plaintext_sha256", "settings:extensions.fileHash"),
            ("/package", "settings:extensions.packageHash"),
            ("/from", "settings:extensions.packageHash"),
            ("/diff/copied", "settings:extensions.copyCount"),
        ] {
            if let Some(value) = v.pointer(pointer).filter(|v| !v.is_null()) {
                let display = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string());
                g = g.row(srow(app, tk, t(label), desc(tk, display), vec![]));
            }
        }
        for (field, label) in [
            ("document", "settings:extensions.contents"),
            ("affected", "settings:extensions.affected"),
            ("affected_counts", "settings:extensions.groupCounts"),
            ("schema", "settings:extensions.schema"),
            ("old_schema", "settings:extensions.schema"),
            ("new_schema", "settings:extensions.newSchema"),
            ("diff", "settings:extensions.changes"),
        ] {
            if let Some(value) = v.get(field) {
                let display = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| serde_json::to_string_pretty(value).unwrap_or_default());
                g = g
                    .row(srow(app, tk, t(label), None, vec![]))
                    .row(para(tk, display, tk.fg));
            }
        }
    }
    if (!reviewing && mode != Erase) || (reviewing && mode == Invoice) {
        let (label, path) = if reviewing {
            ("settings:extensions.terms", &m.terms)
        } else {
            ("settings:extensions.destination", &m.destination)
        };
        let choose = button(
            tk,
            "ext-target",
            Variant::Outline,
            Size::Sm,
            None,
            &t("settings:extensions.choose"),
            idle,
        );
        let choose = if idle {
            choose.on_press(move |a: &mut App, tx: &mut Tx| pick_file(a, tx, reviewing))
        } else {
            choose
        };
        g = g.row(srow(app, tk, t(label), None, vec![choose]));
        if let Some(path) = path {
            g = g.row(para(tk, path, tk.fg));
        }
    }
    let label = match (reviewing, mode) {
        (false, _) => "settings:extensions.preview",
        (true, Erase) => "settings:extensions.erase",
        (true, Upgrade)
            if st
                .history
                .review
                .as_ref()
                .is_some_and(|v| v["access"].is_string()) =>
        {
            "settings:extensions.stage"
        }
        (true, Upgrade) => "settings:extensions.copy",
        _ => "settings:extensions.export",
    };
    let ready = idle && m.ready(st);
    let variant = if reviewing && mode == Erase {
        Variant::Destructive
    } else {
        Variant::Default
    };
    let b =
        button(tk, "ext-submit", variant, Size::Sm, None, &t(label), ready).press_if(ready, submit);
    if let Some(key) = st.error {
        g = g.row(para(tk, t(key), amber_soft(tk)));
    }
    if st.ticket.is_some() {
        g = g.row(para(tk, t("settings:extensions.loading"), tk.muted_fg));
    }
    g.row(srow(app, tk, t(mode.label()), None, vec![b]))
        .build(app, tk)
}

#[cfg(test)]
pub(super) fn erase_scene(a: &mut App) {
    enter(a, Erase);
    let st = &mut a.settings.extensions;
    st.history.path = Some("demo.age".into());
    st.edits[0] = TextEdit::new("DEMO");
    st.history.pass = TextEdit::new("fixture");
    st.history.review = Some(json!({"source":"demo.age","package":"a".repeat(64),
        "key":"DEMO","approval":"demo","count":1,"affected":[{"action":"issue","data":{"key":"DEMO"}}]}));
}

#[cfg(test)]
pub(super) fn upgrade_scene(a: &mut App) {
    enter(a, Upgrade);
    let st = &mut a.settings.extensions;
    st.history.path = Some("demo.age".into());
    st.history.pass = TextEdit::new("fixture");
    let m = st.manage.as_mut().unwrap();
    m.destination = Some("copy.age".into());
    m.access = Some("demo".into());
    st.history.review = Some(
        json!({"source":"demo.age","destination":"copy.age","from":"c".repeat(64),
        "approval":"demo","old_schema":{"version":1},"new_schema":{"version":2},
        "diff":{"copied":1,"changed":0,"removed":0,"records_sha256":"d".repeat(64)}}),
    );
}

#[cfg(test)]
pub(super) fn scene(a: &mut App) {
    enter(a, Invoice);
    let st = &mut a.settings.extensions;
    st.history.path = Some("demo.age".into());
    st.edits[0] = TextEdit::new("DEMO");
    st.manage.as_mut().unwrap().destination = Some("demo.html".into());
    st.history.review = Some(
        json!({"approval":"demo","destination":"demo.html","terms":{"due_msat":"45000"},"document":"<p>45 sat</p>"}),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy,
        tests::{answer, answer_error, inject_ticket, quiet_app},
    };

    fn send_reply(a: &mut App, kind: &str, data: Value) {
        let (id, ticket) = inject_ticket(a, kind, TAG);
        a.settings.extensions.ticket = Some(ticket);
        answer(a, &id, kind, data);
        a.pump();
        assert!(a.read(kind).is_none());
    }

    #[test]
    fn published_management_writes_keep_the_path_and_retire_the_approval() {
        for mode in [Erase, Upgrade, Invoice, Sale, Recover] {
            let mut a = quiet_app();
            a.prefs.privacy = Privacy::Normal;
            super::super::record_scene(&mut a);
            enter(&mut a, mode);
            let st = &mut a.settings.extensions;
            st.history.path = Some("original.age".into());
            st.history.pass = TextEdit::new("temporary");
            st.history.review = Some(json!({"approval":"reviewed"}));
            st.edits[0] = TextEdit::new("key");
            let m = st.manage.as_mut().unwrap();
            m.destination = (mode != Erase).then(|| "destination".into());
            m.access = (mode == Upgrade).then(|| "access".into());
            m.terms = (mode == Invoice).then(|| "terms.json".into());
            submit(&mut a);
            assert_eq!(a.sent.last().unwrap().1["approval"], "reviewed");
            let (id, ticket) = inject_ticket(&mut a, mode.kind(), TAG);
            a.settings.extensions.ticket = Some(ticket);
            answer_error(
                &mut a,
                &id,
                json!({
                    "code":"extension_durability_uncertain","message":"write error"
                }),
            );
            a.pump();
            let st = &mut a.settings.extensions;
            let m = st.manage.as_ref().unwrap();
            assert!(st.history.check_file && st.error.is_none() && !m.done);
            assert_eq!(st.history.path.as_deref(), Some("original.age"));
            if mode != Erase {
                assert_eq!(m.destination.as_deref(), Some("destination"));
            }
            assert!(st.history.pass.text.is_empty() && st.history.review.is_none());
            assert!(m.access.is_none() && m.terms.is_none() && st.edits[0].text.is_empty());
            st.history.pass = TextEdit::new("temporary");
            st.edits[0] = TextEdit::new("key");
            assert!(m.request(st).is_none());
        }
    }

    #[test]
    fn erasure_commits_only_the_reviewed_key_and_forgets_its_fields() {
        let mut a = quiet_app();
        a.prefs.privacy = Privacy::Normal;
        super::super::record_scene(&mut a);
        erase_scene(&mut a);
        submit(&mut a);
        let (kind, args) = a.sent.last().unwrap();
        assert_eq!(kind, Erase.kind());
        assert_eq!(
            *args,
            json!({"state":"demo.age","record_key":"DEMO",
            "passphrase_secret":"fixture","approval":"demo"})
        );
        send_reply(&mut a, Erase.kind(), json!({"erased":true,"count":1}));
        let st = &a.settings.extensions;
        assert!(st.manage.as_ref().unwrap().done);
        assert!(st.history.review.is_none() && st.history.pass.text.is_empty());
        assert!(st.edits[0].text.is_empty());
    }

    #[test]
    fn upgrade_requires_two_decisions_and_drops_authority_on_completion() {
        let mut a = quiet_app();
        a.prefs.privacy = Privacy::Normal;
        super::super::record_scene(&mut a);
        enter(&mut a, Upgrade);
        let st = &mut a.settings.extensions;
        st.history.path = Some("old.age".into());
        st.history.pass = TextEdit::new("temporary");
        st.manage.as_mut().unwrap().destination = Some("new.age".into());
        let kind = Upgrade.kind();
        submit(&mut a);
        let (k, args) = a.sent.last().unwrap();
        assert_eq!(k, kind);
        assert!(args.get("access").is_none() && args.get("approval").is_none());
        assert_eq!(args["sha256"], "b".repeat(64));
        send_reply(&mut a, kind, json!({"access":"first"}));
        submit(&mut a);
        let args = &a.sent.last().unwrap().1;
        assert_eq!(args["access"], "first");
        assert!(args.get("approval").is_none());
        send_reply(
            &mut a,
            kind,
            json!({"approval":"second","diff":{"copied":1}}),
        );
        submit(&mut a);
        let args = &a.sent.last().unwrap().1;
        assert_eq!(args["access"], "first");
        assert_eq!(args["approval"], "second");
        send_reply(&mut a, kind, json!({"created":true}));
        let st = &a.settings.extensions;
        let m = st.manage.as_ref().unwrap();
        assert!(m.done && m.access.is_none() && st.history.review.is_none());
        assert!(m.request(st).is_none() && st.history.pass.text.is_empty());
    }

    #[test]
    fn invoice_confirmation_is_separate_and_privacy_discards_pending_results() {
        let mut a = quiet_app();
        a.prefs.privacy = Privacy::Normal;
        super::super::record_scene(&mut a);
        scene(&mut a);
        let st = &mut a.settings.extensions;
        assert!(st.package.is_none() && st.module.is_empty());
        st.history.pass = TextEdit::new("temporary");
        assert!(st.manage.as_ref().unwrap().request(st).is_none());
        st.manage.as_mut().unwrap().terms = Some("confirmation.json".into());
        submit(&mut a);
        let (kind, args) = a.sent.last().unwrap();
        assert_eq!(kind, Invoice.kind());
        assert_eq!(args["confirmation"], "confirmation.json");
        assert_eq!(args["approval"], "demo");
        assert!(args.get("module_base64").is_none());
        let (id, ticket) = inject_ticket(&mut a, Invoice.kind(), TAG);
        a.settings.extensions.ticket = Some(ticket);
        a.prefs.privacy = Privacy::HideAmounts;
        super::super::super::step(&mut a);
        a.prefs.privacy = Privacy::Normal;
        answer(&mut a, &id, Invoice.kind(), json!({"exported":true}));
        a.pump();
        let st = &a.settings.extensions;
        assert!(
            st.manage.is_none() && st.history.review.is_none() && st.history.pass.text.is_empty()
        );
        assert!(a.read(Invoice.kind()).is_none());
    }
}
