//! Native history picker and review. No extension labels or guest results
//! appear in the host's credential or approval controls.
use super::*;
use kassiber_extension_sdk::Output;

#[derive(Default)]
pub(super) struct History {
    pub path: Option<String>,
    pub create: bool,
    pub check_file: bool,
    pub pass: TextEdit,
    pub review: Option<Value>,
}

impl State {
    pub(super) fn record_action(&self) -> Option<&Action> {
        let m = &self.package.as_ref()?.manifest;
        m.records.as_ref()?;
        m.actions
            .iter()
            .find(|a| a.input == Scope::Journal && a.name != "probe" && a.name == self.selected)
    }

    fn record_ready(&self, apply: bool) -> bool {
        let Some(a) = self.record_action() else {
            return false;
        };
        let projection = self
            .package
            .as_ref()
            .and_then(|pkg| pkg.manifest.records.as_ref())
            .and_then(|s| s.read(&a.name));
        !self.history.check_file
            && self.history.path.is_some()
            && !self.history.pass.text.trim().is_empty()
            && (self.file.is_some()
                || (!a.outputs.contains(&Output::Append) && projection.is_none_or(|p| p.all)))
            && (!apply
                || self
                    .history
                    .review
                    .as_ref()
                    .is_some_and(|r| r["approval"].is_string()))
    }

    fn record_args(&self, apply: bool) -> Option<Value> {
        if !self.record_ready(apply) {
            return None;
        }
        let a = self.record_action()?;
        let pkg = self.package.as_ref()?;
        let projection = pkg.manifest.records.as_ref()?.read(&a.name);
        let mut args = json!({"module_base64":self.module,"sha256":pkg.sha256,"action":a.name,
            "history_mode":if self.history.create { "create" } else { "open" },
            "state":self.history.path.as_ref()?,"passphrase_secret":self.history.pass.text});
        if let Some(p) = projection {
            args["grant"] = p.grant().into();
        }
        if let Some((_, data)) = &self.file {
            args["input_base64"] = data.clone().into();
        }
        if apply {
            args["approval"] = self.history.review.as_ref()?["approval"].as_str()?.into();
        }
        Some(args)
    }
}

fn submit(app: &mut App, apply: bool) {
    let st = &app.settings.extensions;
    if !active(app) || st.ticket.is_some() || st.picking.is_some() {
        return;
    }
    let Some(args) = st.record_args(apply) else {
        return;
    };
    let kind = if apply {
        "ui.extensions.apply"
    } else {
        "ui.extensions.preview"
    };
    let ticket = app.send_ticket(kind, args, TAG);
    let st = &mut app.settings.extensions;
    st.ticket = Some(ticket);
    st.history.review = None;
    st.error = None;
}

pub(super) fn select_history(app: &mut App, tx: &mut Tx, new: bool) {
    if !active(app) || (new && app.settings.extensions.history.check_file) {
        return;
    }
    let token = Arc::new(());
    app.settings.extensions.picking = Some(token.clone());
    let opts = FileDialogOptions {
        title: t("settings:extensions.history"),
        ..Default::default()
    }
    .filter("age", &["age"]);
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
        if let Ok(Some(path)) = r {
            if new && path.try_exists().unwrap_or(true) || path.to_str().is_none() {
                if !st.history.check_file {
                    st.history = History::default();
                }
                st.error = Some("settings:extensions.fileError");
            } else {
                st.history = History {
                    path: path.to_str().map(str::to_owned),
                    create: new,
                    ..Default::default()
                };
                st.error = None;
            }
        }
    };
    if new {
        tx.save_file(opts, selected);
    } else {
        tx.open_file(opts, selected);
    }
}

pub(super) fn view(app: &App, tk: &Tk, layer: &mut Vec<El>, idle: bool, action: &Action) -> El {
    let st = &app.settings.extensions;
    let m = &st.package.as_ref().unwrap().manifest;
    let options = m
        .actions
        .iter()
        .filter(|a| (a.input == Scope::Journal && a.name != "probe") || a.page.is_some())
        .map(|a| opt(&a.name, &a.name))
        .collect();
    let picker = select(
        app,
        tk,
        layer,
        "ext-page",
        &t("settings:extensions.action"),
        &action.name,
        options,
        idle && !st.history.check_file,
        None,
        |a, name| a.settings.extensions.choose(name),
    );
    let mut group = group().row(srow(
        app,
        tk,
        t("settings:extensions.action"),
        None,
        vec![picker],
    ));
    let mut paths = vec![];
    for (new, label) in [
        (false, "settings:extensions.openHistory"),
        (true, "settings:extensions.newHistory"),
    ] {
        if new && (st.history.check_file || !action.outputs.contains(&Output::Append)) {
            continue;
        }
        let b = button(tk, label, Variant::Outline, Size::Sm, None, &t(label), idle);
        paths.push(if idle {
            b.on_press(move |a: &mut App, tx: &mut Tx| select_history(a, tx, new))
        } else {
            b
        });
    }
    group = group.row(srow(app, tk, t("settings:extensions.history"), None, paths));
    if let Some(path) = &st.history.path {
        group = group.row(para(tk, path, tk.fg));
    }
    if st.history.check_file {
        return group
            .row(para(
                tk,
                t("settings:extensions.checkHistory"),
                amber_soft(tk),
            ))
            .build(app, tk);
    }
    let choose = button(
        tk,
        "ext-command",
        Variant::Outline,
        Size::Sm,
        None,
        &t("settings:extensions.choose"),
        idle,
    );
    let choose = if idle {
        choose.on_press(|a: &mut App, tx: &mut Tx| pick(a, tx, false))
    } else {
        choose
    };
    group = group.row(srow(
        app,
        tk,
        t("settings:extensions.file"),
        st.file.as_ref().and_then(|f| desc(tk, &f.0)),
        vec![choose],
    ));
    if let Some((_, encoded)) = &st.file
        && let Ok(bytes) = Input::File(encoded.clone()).bytes()
        && let Ok(data) = serde_json::from_slice::<Value>(&bytes)
        && let Some(key) = data["key"].as_str()
    {
        group = group.row(para(
            tk,
            format!("{}  {}", t("settings:extensions.recordKey"), json!(key)),
            tk.fg,
        ));
    }
    let grant = m.records.as_ref().unwrap().read(&action.name);
    let msg = match grant {
        Some(p) if p.all => "settings:extensions.allRecords",
        Some(_) => "settings:extensions.selectedRecords",
        None => "settings:extensions.commandOnly",
    };
    group = group.row(para(tk, t(msg), amber_soft(tk)));
    if let Some(p) = grant {
        group = group.row(para(tk, p.fields.join(", "), tk.fg));
    }
    let pass = t("settings:extensions.passphrase");
    let edit = input(
        tk,
        &st.history.pass,
        "ext-pass",
        &pass,
        "",
        true,
        idle,
        tk.r(2.0),
        false,
        |a| {
            let h = &mut a.settings.extensions.history;
            h.review = None;
            &mut h.pass
        },
    );
    let ready = idle && st.record_ready(false);
    let preview = button(
        tk,
        "ext-preview",
        Variant::Outline,
        Size::Sm,
        None,
        &t("settings:extensions.preview"),
        ready,
    )
    .press_if(ready, |a| submit(a, false));
    group = group.row(srow(
        app,
        tk,
        pass,
        None,
        vec![col().w(tk.r(12.0)).child(edit), preview],
    ));
    if let Some(v) = &st.history.review {
        if v["applied"] == true {
            group = group.row(para(tk, t("settings:extensions.saved"), tk.fg));
        }
        if v["approval"].is_string() {
            let ready = idle && st.record_ready(true);
            let apply = button(
                tk,
                "ext-apply",
                Variant::Default,
                Size::Sm,
                None,
                &t("settings:extensions.apply"),
                ready,
            )
            .press_if(ready, |a| submit(a, true));
            group = group
                .row(para(tk, t("settings:extensions.review"), tk.fg))
                .row(para(
                    tk,
                    v["destination"].as_str().unwrap_or_default(),
                    tk.fg,
                ))
                .row(para(
                    tk,
                    serde_json::to_string_pretty(&v["proposed"]).unwrap_or_default(),
                    tk.fg,
                ))
                .row(srow(
                    app,
                    tk,
                    t("settings:extensions.confirm"),
                    None,
                    vec![apply],
                ));
        }
        group = group
            .row(para(tk, t("settings:extensions.advisory"), amber_soft(tk)))
            .row(para(
                tk,
                serde_json::to_string_pretty(&v["result"]["tables"]).unwrap_or_default(),
                tk.muted_fg,
            ));
    }
    group.build(app, tk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy,
        tests::{answer, answer_error, inject_ticket, quiet_app},
    };

    #[test]
    fn first_append_distinguishes_refusal_from_a_published_history() {
        for (code, published) in [
            ("extension_error", false),
            ("extension_durability_uncertain", true),
        ] {
            let mut a = quiet_app();
            a.prefs.privacy = Privacy::Normal;
            super::super::record_scene(&mut a);
            let st = &mut a.settings.extensions;
            st.history.create = true;
            st.history.pass = TextEdit::new("temporary");
            submit(&mut a, true);
            let kind = "ui.extensions.apply";
            assert_eq!(a.sent.last().unwrap().1["history_mode"], "create");
            let (id, ticket) = inject_ticket(&mut a, kind, TAG);
            a.settings.extensions.ticket = Some(ticket);
            answer_error(&mut a, &id, json!({"code":code,"message":"write error"}));
            a.pump();
            let st = &mut a.settings.extensions;
            assert_eq!(st.history.path.as_deref(), Some("demo.age"));
            assert!(st.history.pass.text.is_empty() && st.history.review.is_none());
            assert_eq!(st.history.check_file, published);
            assert_eq!(st.error.is_none(), published);
            st.history.pass = TextEdit::new("temporary");
            assert!(st.record_args(true).is_none());
            if published {
                assert!(st.record_args(false).is_none());
            } else {
                assert_eq!(st.record_args(false).unwrap()["history_mode"], "create");
            }
        }
    }

    #[test]
    fn history_review_requires_a_live_ticket_and_never_enters_shared_reads() {
        let mut a = quiet_app();
        a.prefs.privacy = Privacy::Normal;
        super::super::record_scene(&mut a);
        let st = &mut a.settings.extensions;
        assert!(st.record_args(true).is_none());
        st.history.pass = TextEdit::new("disposable".to_string());
        let args = st.record_args(true).unwrap();
        assert_eq!(args["approval"], "test");
        assert_eq!(args["history_mode"], "open");
        st.history.create = true;
        assert_eq!(st.record_args(false).unwrap()["history_mode"], "create");
        assert!(args["grant"].as_str().unwrap().starts_with("selected:"));
        assert!(!args["grant"].as_str().unwrap().contains("customer"));
        let kind = "ui.extensions.preview";
        let (id, ticket) = inject_ticket(&mut a, kind, TAG);
        a.settings.extensions.ticket = Some(ticket);
        a.prefs.privacy = Privacy::HideAmounts;
        super::super::super::step(&mut a);
        a.prefs.privacy = Privacy::Normal;
        answer(&mut a, &id, kind, json!({"approval":"late","proposed":{}}));
        a.pump();
        let st = &a.settings.extensions;
        assert!(
            st.history.review.is_none()
                && st.history.path.is_none()
                && st.history.pass.text.is_empty()
        );
        assert!(a.read(kind).is_none());
    }
}
