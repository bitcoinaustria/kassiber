//! Package identity and the desktop's possible disclosures, before any guest UI.
use super::*;
use crate::{icons as I, ui::ic};
use kassiber_extension_sdk::Output;

/// An inspection reply is never an active package. Each import gets a fresh
/// identity so a delayed button press cannot accept a later file selection.
pub(super) struct Pending {
    pkg: Package,
    pub(super) token: Arc<()>,
}

fn desktop_action(manifest: &Manifest, action: &Action) -> bool {
    action.page.is_some()
        || (manifest.records.is_some() && action.input == Scope::Journal && action.name != "probe")
}

impl Pending {
    pub(super) fn new(pkg: Package) -> Self {
        Self {
            pkg,
            token: Arc::new(()),
        }
    }

    fn first_action(&self) -> Option<&Action> {
        let m = &self.pkg.manifest;
        m.actions.iter().find(|action| desktop_action(m, action))
    }

    fn can_open(&self) -> bool {
        self.first_action().is_some()
            || self
                .pkg
                .manifest
                .records
                .as_ref()
                .is_some_and(|schema| schema.read("probe").is_some())
    }

    pub(super) fn view(&self, app: &App, tk: &Tk) -> El {
        let m = &self.pkg.manifest;
        let identity = group()
            .title(t("settings:extensions.declared"))
            .row(srow(
                app,
                tk,
                t("settings:extensions.package"),
                desc(tk, format!("{} · {}", m.id, m.version)),
                vec![],
            ))
            .row(srow(
                app,
                tk,
                t("settings:extensions.publisher"),
                desc(tk, &m.publisher),
                vec![],
            ))
            .build(app, tk);

        let mut access = group().title(t("settings:extensions.access"));
        if self.can_open() {
            access = access
                .row(summary(tk, m))
                .footer(t("settings:extensions.sessionOnly"));
        } else {
            access = access.row(para(tk, t("settings:extensions.noPages"), tk.muted_fg));
        }
        let cancel = button(
            tk,
            "ext-cancel",
            Variant::Outline,
            Size::Sm,
            None,
            &t("common:actions.cancel"),
            true,
        )
        .on_press(|a: &mut App| {
            a.settings.extensions = State::default();
            a.settings.select = None;
        });
        let mut buttons = vec![cancel];
        if self.can_open() {
            let token = self.token.clone();
            buttons.push(
                button(
                    tk,
                    "ext-open",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("settings:extensions.acceptRisk"),
                    true,
                )
                .on_press(move |a: &mut App| accept(a, &token)),
            );
        }
        let decision = row()
            .w_full()
            .gap(tk.r(0.5))
            .justify_end()
            .children(buttons);
        col()
            .w_full()
            .gap(tk.r(0.875))
            .child(warning(tk, false))
            .child(identity)
            .child(
                group()
                    .row(digest(tk, &self.pkg))
                    .footer(t("settings:extensions.verify"))
                    .build(app, tk),
            )
            .child(access.build(app, tk))
            .child(decision)
    }
}

pub(super) fn accept(app: &mut App, token: &Arc<()>) {
    if !active(app) {
        return;
    }
    let st = &mut app.settings.extensions;
    let Some(pending) = &st.pending else { return };
    if !Arc::ptr_eq(token, &pending.token)
        || !pending.can_open()
        || st.ticket.is_some()
        || st.picking.is_some()
    {
        return;
    }
    st.selected = pending
        .first_action()
        .map(|a| a.name.clone())
        .unwrap_or_default();
    st.package = st.pending.take().map(|p| p.pkg);
}

// Describe desktop capabilities only. No package-supplied descriptions, form
// labels or action names belong in the host's decision text.
fn summary(tk: &Tk, m: &Manifest) -> El {
    let items = disclosures(m)
        .into_iter()
        .map(|key| format!("•  {}", t(key)))
        .collect::<Vec<_>>()
        .join("\n");
    para(tk, items, tk.fg)
}

/// A standing reminder of what this package can request, never a saved grant.
pub(super) fn permissions(app: &App, tk: &Tk, pkg: &Package) -> El {
    let mut rows = vec![
        para(tk, t("settings:extensions.once"), tk.muted_fg),
        summary(tk, &pkg.manifest),
    ];
    if let Some(schema) = &pkg.manifest.records {
        for read in schema.reads.iter().filter(|r| r.action != "probe") {
            let scope = t(if read.all {
                "settings:extensions.scopeAll"
            } else {
                "settings:extensions.scopeKey"
            });
            rows.push(srow(
                app,
                tk,
                format!("{} · {}", read.action, scope),
                desc(tk, read.fields.join(", ")),
                vec![],
            ));
        }
    }
    rows.push(digest(tk, pkg));
    super::super::controls::disclosure(
        app,
        tk,
        "ext-permissions",
        text(t("settings:extensions.permissions"))
            .font(tk.tsm(500.0))
            .color(tk.fg),
        false,
        rows,
        None,
    )
}

fn disclosures(m: &Manifest) -> Vec<&'static str> {
    let mut keys = vec![];
    let pages = || m.actions.iter().filter(|a| a.page.is_some());
    if pages().any(|a| a.page.as_ref().is_some_and(|p| !p.fields.is_empty())) {
        keys.push("settings:extensions.accessForm");
    }
    let records = || {
        m.actions
            .iter()
            .filter(|a| a.input == Scope::Journal && desktop_action(m, a))
    };
    if pages()
        .any(|a| a.input == Scope::File && a.page.as_ref().is_some_and(|p| p.fields.is_empty()))
        || records().next().is_some()
    {
        keys.push("settings:extensions.accessFile");
    }
    if let Some(schema) = &m.records {
        if schema.reads.iter().any(|p| p.action != "probe" && p.all) {
            keys.push("settings:extensions.accessAll");
        } else if schema.reads.iter().any(|p| p.action != "probe") {
            keys.push("settings:extensions.accessSelected");
        }
        if records().any(|a| a.outputs.contains(&Output::Append)) {
            keys.push("settings:extensions.accessAppend");
        }
        if schema.read("probe").is_some() {
            keys.push("settings:extensions.accessProbe");
        }
    }
    if keys.is_empty() {
        keys.push("settings:extensions.none");
    }
    keys
}

pub(super) fn digest(tk: &Tk, pkg: &Package) -> El {
    col()
        .w_full()
        .px(tk.r(1.0))
        .py(tk.r(0.75))
        .gap(tk.r(0.25))
        .child(
            text(t("settings:extensions.digest"))
                .font(tk.txs(500.0))
                .color(tk.muted_fg),
        )
        .child(
            text(pkg.sha256.clone())
                .font(tk.txs(500.0).mono())
                .color(tk.fg)
                .wrap_anywhere(),
        )
}

pub(super) fn warning(tk: &Tk, opened: bool) -> El {
    let title = t("settings:extensions.riskTitle");
    let detail = t(if opened {
        "settings:extensions.untrusted"
    } else {
        "settings:extensions.warning"
    });
    row()
        .w_full()
        .items_start()
        .gap(tk.r(0.75))
        .padding(tk.r(1.0))
        .radius(tk.r(0.75))
        .border(1.0, tk.destructive.alpha(0.6))
        .fill(tk.destructive.alpha(0.07))
        .role("alert")
        .child(ic(&I::SHIELD_ALERT, tk.r(1.5), tk.destructive))
        .child(
            col()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .gap(tk.r(0.25))
                .child(text(title).font(tk.tbase(700.0)).color(tk.fg).wrap())
                .child(text(detail).font(tk.tsm(400.0)).color(tk.fg).wrap()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Privacy, tests::quiet_app};

    #[test]
    fn only_desktop_disclosures_are_presented_and_cli_only_packages_stay_closed() {
        let mut m: Manifest = serde_json::from_value(json!({
            "api":1, "id":"test.permissions", "publisher":"Test", "version":"1",
            "actions":[
                {"name":"read","description":"File","input":"file","page":{"title":"File"},"outputs":["tables"]},
                {"name":"report","description":"CLI","input":"wallet","wallet_fields":["asset"],"outputs":["tables"]}
            ]
        })).unwrap();
        assert_eq!(disclosures(&m), ["settings:extensions.accessFile"]);
        m.actions.retain(|a| a.page.is_none());
        let candidate = Pending::new(Package {
            manifest: m,
            sha256: "a".repeat(64),
        });
        let token = candidate.token.clone();
        let mut a = quiet_app();
        a.prefs.privacy = Privacy::Normal;
        super::super::review_scene(&mut a);
        a.settings.extensions.pending = Some(candidate);
        accept(&mut a, &token);
        assert!(a.settings.extensions.package.is_none());
    }

    #[test]
    fn history_access_is_disclosed_before_the_record_picker_is_available() {
        let mut a = quiet_app();
        a.prefs.privacy = Privacy::Normal;
        super::super::review_scene(&mut a);
        let pending = a.settings.extensions.pending.as_ref().unwrap();
        let token = pending.token.clone();
        let access = disclosures(&pending.pkg.manifest);
        assert!(access.contains(&"settings:extensions.accessAll"));
        assert!(access.contains(&"settings:extensions.accessAppend"));
        assert!(access.contains(&"settings:extensions.accessProbe"));
        assert!(a.settings.extensions.record_action().is_none());
        accept(&mut a, &token);
        assert!(a.settings.extensions.record_action().is_some());
        assert!(a.settings.extensions.history.path.is_none());
        assert!(a.sent.iter().all(|(k, _)| !k.starts_with("ui.extensions.")));
    }
}
