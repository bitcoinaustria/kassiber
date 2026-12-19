//! Native, ephemeral renderer for the public page contract. Guest data is always text.
//! Only the daemon validates a module or starts the isolated worker.
use std::{io::Read, path::Path, sync::Arc};

use kassiber_extension_sdk::{Action, Input, Manifest, Scope, ui::*};
use rune::{El, FileDialogOptions, TextEdit, Tx, col, row, text};
use serde::Deserialize;
use serde_json::{Value, json};

use super::controls::{PressIf, amber_soft, desc, group, input, opt, para, select, srow, switch};
use crate::app::{App, Reply, Ticket};
use crate::i18n::{t, tr};
use crate::theme::Tk;
use crate::ui::button::{Size, Variant, button};

mod import;
mod manage;
mod records;
mod review;
mod write;
#[cfg(test)]
pub(super) use write::receipt_scene;
pub(crate) use write::{WRITE_TAG, WriteReceipt};
const TAG: &str = "settings.extensions";

#[derive(Deserialize)]
struct Package {
    sha256: String,
    manifest: Manifest,
}

#[derive(Default)]
pub(super) struct State {
    drop_hover: bool,
    manage: Option<manage::Manage>,
    history: records::History,
    module: String,
    pending: Option<review::Pending>,
    package: Option<Package>,
    selected: String,
    edits: [TextEdit; MAX_FIELDS],
    file: Option<(String, String)>,
    picking: Option<Arc<()>>,
    ticket: Option<Ticket>,
    error: Option<&'static str>,
    result: Option<PageResult>,
}

impl State {
    pub fn clear_if_active(&mut self) {
        if self.drop_hover
            || self.ticket.is_some()
            || self.manage.is_some()
            || self.picking.is_some()
            || !self.module.is_empty()
            || self.error.is_some()
        {
            *self = Self::default();
        }
    }

    fn action(&self) -> Option<&Action> {
        self.package
            .as_ref()?
            .manifest
            .actions
            .iter()
            .find(|a| a.page.is_some() && a.name == self.selected)
    }

    fn choose(&mut self, name: &str) {
        *self = Self {
            module: std::mem::take(&mut self.module),
            package: self.package.take(),
            selected: name.into(),
            ..Default::default()
        };
    }

    fn edit(&mut self, i: usize) -> &mut TextEdit {
        self.result = None;
        self.error = None;
        &mut self.edits[i]
    }

    fn form(&self, page: &Page) -> Option<Form> {
        page.fields
            .iter()
            .zip(&self.edits)
            .map(|(f, edit)| {
                let value = match f.control {
                    Control::Toggle => Answer::Toggle(edit.text == "true"),
                    _ => Answer::Text(edit.text.clone()),
                };
                f.accepts(&value).then(|| (f.id.clone(), value))
            })
            .collect()
    }

    fn ready(&self, action: &Action, page: &Page) -> bool {
        if page.fields.is_empty() {
            action.input == Scope::None || self.file.is_some()
        } else {
            self.form(page).is_some()
        }
    }

    fn request(&self) -> Option<Value> {
        let action = self.action()?;
        let page = action.page.as_ref()?;
        let mut args = json!({"module_base64": self.module, "sha256": self.package.as_ref()?.sha256, "action": action.name});
        if action.input == Scope::File {
            let encoded = if page.fields.is_empty() {
                self.file.as_ref()?.1.clone()
            } else {
                let Input::File(encoded) = Input::from_form(&self.form(page)?) else {
                    return None;
                };
                encoded
            };
            args["input_base64"] = Value::String(encoded);
        }
        Some(args)
    }
}

fn active(app: &App) -> bool {
    super::showing(app) && super::current(app) == super::EXTENSIONS && !app.prefs.hide_sensitive()
}

fn run(app: &mut App) {
    if !active(app)
        || app.settings.extensions.ticket.is_some()
        || app.settings.extensions.picking.is_some()
    {
        return;
    }
    let Some(args) = app.settings.extensions.request() else {
        return;
    };
    let ticket = app.send_ticket("ui.extensions.run", args, TAG);
    let st = &mut app.settings.extensions;
    st.ticket = Some(ticket);
    st.result = None;
    st.error = None;
}

fn read_file(path: &Path, limit: usize) -> Option<String> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return None;
    }
    let mut bytes = vec![];
    std::fs::File::open(path)
        .ok()?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > limit {
        return None;
    }
    let Input::File(data) = Input::file(&bytes) else {
        return None;
    };
    Some(data)
}

fn pick(app: &mut App, tx: &mut Tx, module: bool) {
    let st = &app.settings.extensions;
    if !active(app)
        || app.settings.extension_write.is_some()
        || st.ticket.is_some()
        || st.picking.is_some()
        || st.pending.is_some()
        || st.manage.is_some()
        || module == st.package.is_some()
    {
        return;
    }
    let token = Arc::new(());
    let st = &mut app.settings.extensions;
    st.drop_hover = false;
    st.picking = Some(token.clone());
    st.error = None;
    let opts = FileDialogOptions {
        title: t(if module {
            "settings:extensions.inspect"
        } else {
            "settings:extensions.choose"
        }),
        ..Default::default()
    };
    let opts = if module {
        opts.filter("WebAssembly", &["wasm"])
    } else {
        opts
    };
    tx.open_file(
        opts,
        move |a: &mut App, r: rune::FileDialogResult, _: &mut Tx| {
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
            if matches!(r, Ok(None)) {
                return;
            }
            let path = r.ok().flatten();
            if module {
                import::inspect(a, path.as_slice());
                return;
            }
            st.history.review = None;
            st.file = None;
            st.result = None;
            let Some((path, bytes)) =
                path.and_then(|path| read_file(&path, FILE_BYTES).map(|b| (path, b)))
            else {
                st.error = Some("settings:extensions.fileError");
                return;
            };
            st.file = Some((
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                bytes,
            ));
        },
    );
}

pub(super) fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    if !matches!(tag, TAG | WRITE_TAG) {
        return;
    }
    let attached = active(app)
        && app
            .settings
            .extensions
            .ticket
            .as_ref()
            .is_some_and(|t| t.answers(app));
    if tag == WRITE_TAG {
        if !write::complete(app, r, attached) {
            return;
        }
    } else if !attached {
        return;
    }
    let st = &mut app.settings.extensions;
    st.ticket = None;
    // Keep the original path visible and block further writes until the user
    // reopens the history or ends the management session.
    if r.error_detail["code"] == "extension_durability_uncertain" {
        st.history.check_file = true;
    }
    if st.manage.is_some() {
        manage::reply(st, r);
    } else if st.package.is_none() {
        if r.error.is_none()
            && let Ok(pkg) = serde_json::from_value::<Package>(r.data.clone())
        {
            st.pending = Some(review::Pending::new(pkg));
        } else {
            st.module.clear();
            st.error = Some("settings:extensions.inspectError");
        }
    } else if st.record_action().is_some() {
        if r.error.is_some() {
            st.error = (!st.history.check_file).then_some("settings:extensions.historyError");
            st.history.review = None;
            st.history.pass = TextEdit::default();
        } else {
            if r.data["applied"] == true || !r.data["approval"].is_string() {
                st.history.pass = TextEdit::default();
            }
            if r.data["applied"] == true {
                st.history.create = false;
            }
            st.history.review = Some(r.data.clone());
        }
    } else {
        st.result = r
            .error
            .is_none()
            .then(|| serde_json::from_value(r.data.clone()).ok())
            .flatten();
        if st.result.is_none() {
            st.error = Some("settings:extensions.runError");
        }
    }
}

pub(super) fn view(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    if !active(app) {
        return para(tk, t("settings:extensions.hidden"), tk.muted_fg);
    }
    let st = &app.settings.extensions;
    if let Some(receipt) = &app.settings.extension_write
        && st.ticket.is_none()
    {
        return receipt.view(app, tk);
    }
    let idle = st.ticket.is_none() && st.picking.is_none();
    if let Some(m) = &st.manage {
        return manage::view(app, tk, layer, m, idle);
    }
    if let Some(pending) = &st.pending {
        return pending.view(app, tk);
    }
    let mut actions = vec![];
    if !st.module.is_empty() || !idle {
        actions.push(
            button(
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
            }),
        );
    }
    let mut body = col()
        .w_full()
        .gap(tk.r(1.0))
        .child(review::warning(tk, st.package.is_some()));
    if let Some(pkg) = &st.package {
        let mut g = group().row(srow(
            app,
            tk,
            t("settings:extensions.session"),
            desc(
                tk,
                format!("{} · {}", pkg.manifest.id, pkg.manifest.version),
            ),
            actions,
        ));
        if idle && !st.history.check_file {
            g = g.row(manage::entry(app, tk));
        }
        body = body
            .child(g.build(app, tk))
            .child(review::permissions(app, tk, pkg));
        if let Some(action) = st.record_action() {
            body = body.child(records::view(app, tk, layer, idle, action));
        } else if let Some(action) = st.action() {
            let page = action.page.as_ref().unwrap();
            let options = pkg
                .manifest
                .actions
                .iter()
                .filter_map(|a| {
                    if pkg.manifest.records.is_some()
                        && a.input == Scope::Journal
                        && a.name != "probe"
                    {
                        Some(opt(&a.name, &a.name))
                    } else {
                        Some(opt(&a.name, &a.page.as_ref()?.title))
                    }
                })
                .collect();
            let picker = select(
                app,
                tk,
                layer,
                "ext-page",
                &t("settings:extensions.page"),
                &action.name,
                options,
                idle,
                None,
                |a, name| a.settings.extensions.choose(name),
            );
            let mut form = group()
                .row(srow(
                    app,
                    tk,
                    t("settings:extensions.page"),
                    None,
                    vec![picker],
                ))
                .row(para(tk, &action.description, tk.muted_fg));
            for (i, f) in page.fields.iter().enumerate() {
                let key = format!("ext-field-{i}");
                let edit = &st.edits[i];
                let control = match &f.control {
                    Control::Choice { options } => select(
                        app,
                        tk,
                        layer,
                        &key,
                        &f.label,
                        &edit.text,
                        options.iter().map(|o| opt(o, o)).collect(),
                        idle,
                        Some(&t("settings:extensions.select")),
                        move |a, v| *a.settings.extensions.edit(i) = TextEdit::new(v.to_owned()),
                    ),
                    Control::Toggle => switch(
                        tk,
                        key,
                        edit.text == "true",
                        &f.label,
                        idle,
                        move |a, on| *a.settings.extensions.edit(i) = TextEdit::new(on.to_string()),
                    ),
                    _ => col().w(tk.r(12.0)).child(input(
                        tk,
                        edit,
                        &key,
                        &f.label,
                        "",
                        false,
                        idle,
                        tk.r(2.0),
                        false,
                        move |a| a.settings.extensions.edit(i),
                    )),
                };
                let hint = if let Control::Decimal { scale } = f.control {
                    desc(
                        tk,
                        tr(
                            "settings:extensions.precision",
                            &[("digits", &scale.to_string())],
                        ),
                    )
                } else {
                    None
                };
                form = form.row(srow(app, tk, &f.label, hint, vec![control]));
            }
            let consent = if action.input == Scope::None {
                "settings:extensions.none"
            } else if page.fields.is_empty() {
                let b = button(
                    tk,
                    "ext-file",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("settings:extensions.choose"),
                    idle,
                );
                let b = if idle {
                    b.on_press(|a: &mut App, tx: &mut Tx| pick(a, tx, false))
                } else {
                    b
                };
                form = form.row(srow(
                    app,
                    tk,
                    t("settings:extensions.file"),
                    st.file.as_ref().and_then(|f| desc(tk, &f.0)),
                    vec![b],
                ));
                "settings:extensions.shareFile"
            } else {
                "settings:extensions.shareForm"
            };
            let ready = idle && st.ready(action, page);
            let submit = button(
                tk,
                "ext-run",
                Variant::Default,
                Size::Sm,
                None,
                &t("settings:extensions.run"),
                ready,
            )
            .press_if(ready, run);
            body = body.child(
                form.row(srow(app, tk, t(consent), None, vec![submit]))
                    .build(app, tk),
            );
        } else {
            body = body.child(para(tk, t("settings:extensions.noPages"), tk.muted_fg));
        }
    } else if idle {
        body = body.child(import::drop_zone(app, tk));
    } else {
        body = body.child(row().w_full().justify_end().children(actions));
    }
    if st.ticket.is_some() {
        body = body.child(para(tk, t("settings:extensions.loading"), tk.muted_fg));
    }
    if let Some(key) = st.error {
        body = body.child(para(tk, t(key), amber_soft(tk)));
    }
    if idle && st.package.is_none() {
        body = body
            .child(import::authoring(app, tk))
            .child(group().row(manage::entry(app, tk)).build(app, tk));
    }
    if let Some(result) = &st.result {
        body = body.child(results(app, tk, result));
    }
    body
}

fn results(app: &App, tk: &Tk, result: &PageResult) -> El {
    let mut body = col().w_full().gap(tk.r(0.75)).child(para(
        tk,
        t("settings:extensions.advisory"),
        amber_soft(tk),
    ));
    if result.positions.is_empty() && result.tables.is_empty() {
        return body.child(para(tk, t("settings:extensions.empty"), tk.muted_fg));
    }
    if !result.positions.is_empty() {
        let mut g = group().title(t("settings:extensions.positions"));
        for p in &result.positions {
            let value = match (&p.market_value, &p.currency) {
                (Some(n), Some(c)) => format!("{n} {c}"),
                _ => t("settings:extensions.unpriced"),
            };
            g = g.row(para(
                tk,
                format!(
                    "{} · {} · {} · {}",
                    p.account, p.asset_id, p.quantity, value
                ),
                tk.fg,
            ));
        }
        body = body.child(g.build(app, tk));
    }
    for table in &result.tables {
        let mut g = group().row(para(tk, &table.title, tk.fg));
        for (i, cells) in std::iter::once(&table.columns)
            .chain(&table.rows)
            .enumerate()
        {
            let mut line = row().w_full().px(tk.r(1.0)).py(tk.r(0.5)).gap(tk.r(0.5));
            for cell in cells {
                line = line.child(
                    col().grow(1.0).w(0.0).min_w(0.0).child(
                        text(cell.clone())
                            .font(tk.tsm(if i == 0 { 600.0 } else { 400.0 }))
                            .color(tk.fg)
                            .wrap_anywhere(),
                    ),
                );
            }
            g = g.row(line);
        }
        body = body.child(g.build(app, tk));
    }
    body
}

/// Synthetic import review. No module is loaded or run.
#[cfg(test)]
pub(super) fn review_scene(a: &mut App) {
    super::open_scene(a, super::EXTENSIONS);
    a.settings.extensions.module = "AA==".into();
    a.settings.extensions.pending = Some(review::Pending::new(Package {
        sha256: "a7".repeat(32),
        manifest: serde_json::from_str(include_str!(
            "../../../extensions/tests/fixtures/history.json"
        ))
        .unwrap(),
    }));
}

/// Synthetic page for the offline scene checker. No module is loaded or run.
#[cfg(test)]
pub(super) fn form_scene(a: &mut App) {
    super::open_scene(a, super::EXTENSIONS);
    let st = &mut a.settings.extensions;
    st.module = "AA==".into();
    st.package = Some(Package {
        sha256: "a".repeat(64),
        manifest: serde_json::from_str(include_str!(
            "../../../extensions/tests/fixtures/pages.json"
        ))
        .unwrap(),
    });
    st.selected = "convert".into();
    for (i, s) in ["Demo", "0.001", "sat", "true"].into_iter().enumerate() {
        *st.edit(i) = TextEdit::new(s);
    }
    st.result = Some(PageResult {
        tables: vec![kassiber_extension_sdk::Table {
            title: "Bitcoin units".into(),
            columns: vec!["Reference".into(), "msat".into()],
            rows: vec![vec!["Demo".into(), "-1".into()]],
        }],
        positions: vec![],
    });
}
#[cfg(test)]
pub(super) fn check_file_scene(a: &mut App, export: bool) {
    if export {
        manage_scene(a);
    } else {
        record_scene(a);
    }
    let history = &mut a.settings.extensions.history;
    history.review = None;
    history.check_file = true;
}

#[cfg(test)]
pub(super) fn manage_scene(a: &mut App) {
    super::open_scene(a, super::EXTENSIONS);
    manage::scene(a);
}
#[cfg(test)]
pub(super) fn erase_scene(a: &mut App) {
    super::open_scene(a, super::EXTENSIONS);
    manage::erase_scene(a);
}
#[cfg(test)]
pub(super) fn upgrade_scene(a: &mut App) {
    record_scene(a);
    manage::upgrade_scene(a);
}
#[cfg(test)]
pub(super) fn record_scene(a: &mut App) {
    super::open_scene(a, super::EXTENSIONS);
    let st = &mut a.settings.extensions;
    st.module = "AA==".into();
    st.package = Some(Package {
        sha256: "b".repeat(64),
        manifest: serde_json::from_str(include_str!(
            "../../../extensions/tests/fixtures/history.json"
        ))
        .unwrap(),
    });
    st.selected = "receive".into();
    st.history.path = Some("demo.age".into());
    let Input::File(bytes) = Input::file(include_bytes!(
        "../../../extensions/tests/fixtures/partial.json"
    )) else {
        unreachable!()
    };
    st.file = Some(("receipt.json".into(), bytes));
    st.history.review = Some(
        json!({"approval":"test","destination":"demo.age","proposed":{"action":"receive","data":{"key":"E7WY9QN3","msat":"300000000"}},"result":{"tables":[]}}),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy,
        tests::{answer, inject_ticket, quiet_app},
    };

    fn pending() -> App {
        let mut a = quiet_app();
        a.onboarding.identity = Some(Default::default());
        a.prefs.privacy = Privacy::Normal;
        super::super::open_index(&mut a, super::super::EXTENSIONS);
        super::super::step(&mut a);
        assert!(a.sent.iter().all(|(k, _)| !k.starts_with("ui.extensions.")));
        let kind = "ui.extensions.inspect";
        let (id, ticket) = inject_ticket(&mut a, kind, TAG);
        a.settings.extensions.module = "AA==".into();
        a.settings.extensions.ticket = Some(ticket);
        let manifest: Value = serde_json::from_str(include_str!(
            "../../../extensions/tests/fixtures/pages.json"
        ))
        .unwrap();
        answer(
            &mut a,
            &id,
            kind,
            json!({"sha256":"pin","manifest": manifest}),
        );
        a.pump();
        assert!(a.settings.extensions.pending.is_some());
        assert!(a.settings.extensions.package.is_none());
        assert!(a.settings.extensions.selected.is_empty());
        assert!(a.read(kind).is_none());
        assert!(a.sent.iter().all(|(k, _)| k != "ui.extensions.run"));
        a
    }

    fn inspected() -> App {
        let mut a = pending();
        let token = a
            .settings
            .extensions
            .pending
            .as_ref()
            .unwrap()
            .token
            .clone();
        review::accept(&mut a, &token);
        assert_eq!(a.settings.extensions.selected, "convert");
        assert!(a.settings.extensions.pending.is_none());
        assert!(a.sent.iter().all(|(k, _)| k != "ui.extensions.run"));
        a
    }

    #[test]
    fn pending_import_is_inert_and_confirmation_is_specific_to_one_selection() {
        let mut a = pending();
        let token = a
            .settings
            .extensions
            .pending
            .as_ref()
            .unwrap()
            .token
            .clone();
        let st = &mut a.settings.extensions;
        st.selected = "count".into();
        st.file = Some(("fixture".into(), "YQ==".into()));
        run(&mut a);
        assert!(a.sent.iter().all(|(k, _)| k != "ui.extensions.run"));
        a.prefs.privacy = Privacy::HideAmounts;
        review::accept(&mut a, &token);
        assert!(a.settings.extensions.package.is_none());
        super::super::step(&mut a);
        assert!(a.settings.extensions.pending.is_none());
        assert!(a.settings.extensions.module.is_empty());

        let mut b = pending();
        review::accept(&mut b, &token);
        assert!(b.settings.extensions.package.is_none());
        assert!(b.settings.extensions.pending.is_some());
    }

    #[test]
    fn exact_form_shared_only_on_run_and_cleared_on_page_change() {
        let mut a = inspected();
        let st = &mut a.settings.extensions;
        assert!(st.request().is_none());
        for (i, s) in ["work", "0.000000000001", "BTC", "true"]
            .into_iter()
            .enumerate()
        {
            *st.edit(i) = TextEdit::new(s.to_owned());
        }
        assert!(st.request().is_none());
        *st.edit(1) = TextEdit::new("0.00000000001");
        run(&mut a);
        let (kind, args) = a.sent.last().unwrap();
        assert_eq!(kind, "ui.extensions.run");
        assert_eq!(args["sha256"], "pin");
        let bytes = Input::File(args["input_base64"].as_str().unwrap().into())
            .bytes()
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            json!({"amount":"0.00000000001","unit":"BTC","label":"work","out":true})
        );
        let st = &mut a.settings.extensions;
        st.choose("count");
        assert!(st.request().is_none());
        assert!(st.edits[0].text.is_empty());
        st.file = Some(("private-name".into(), "YQ==".into()));
        assert_eq!(
            st.request().unwrap(),
            json!({"action":"count","module_base64":"AA==","input_base64":"YQ==","sha256":"pin"})
        );
        a.prefs.privacy = Privacy::HideAmounts;
        super::super::step(&mut a);
        assert!(a.settings.extensions.module.is_empty());
        assert!(a.settings.extensions.file.is_none());
    }

    #[test]
    fn only_the_current_ticket_sees_results_and_the_shared_cache_never_does() {
        for close in [true, false] {
            let mut a = inspected();
            let kind = "ui.extensions.run";
            let (id, ticket) = inject_ticket(&mut a, kind, TAG);
            a.settings.extensions.ticket = Some(ticket);
            if close {
                super::super::close(&mut a);
            }
            answer(&mut a, &id, kind, json!({"tables":[],"positions":[]}));
            a.pump();
            assert!(a.read(kind).is_none());
            assert_eq!(a.settings.extensions.result.is_some(), !close);
            a.settings.extensions.edit(0);
            assert!(a.settings.extensions.result.is_none());
        }
    }
}
