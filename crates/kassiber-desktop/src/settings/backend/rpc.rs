//! Local Core file suggestions edit only an untouched draft. Testing stays explicit.
use std::sync::Arc;

use super::*;
use crate::core_rpc;

pub(super) const TAG: &str = "settings.backend_detect_core";

#[derive(Default)]
pub(in crate::settings) struct Discovery {
    auto_network: Option<String>,
    folder: Option<String>,
    picker: Option<Arc<()>>,
    pub(super) pending: Option<Ticket>,
    candidates: Vec<Candidate>,

    pub(in crate::settings) selected: Option<Candidate>,
}

#[derive(Hash)]
pub(in crate::settings) struct Candidate {
    url: String,
    network: String,
    reference: String,
    cookie: Option<String>,
}

pub(super) fn defaults(f: &mut BackendForm, network: &str) {
    if f.initial.is_none() {
        f.url = te(&core_rpc::default_url(network));
    }
    f.auth = "cookiefile".into();
    f.auth_val = te(&core_rpc::default_cookie(network));
    f.rpc.auto_network = Some(network.to_owned());
}

pub(super) fn fixup(f: &mut BackendForm, d: &Derived) -> bool {
    if f.rpc
        .auto_network
        .as_deref()
        .is_some_and(|network| network != d.network)
    {
        f.rpc = Default::default();
        defaults(f, &d.network);
        reset_test(f);
        return true;
    }
    if f.rpc.selected.is_some() && !active(f, d) {
        changed(f);
        return true;
    }
    false
}

pub(super) fn endpoint_changed(app: &mut App) {
    let d = derive(app);
    let f = &mut app.settings.backend;
    changed(f);
    if d.is_rpc && f.auth == "basic" {
        // A typed login belongs only to the endpoint where it was entered.
        f.auth_val = te("");
        f.auth_val2 = te("");
    }
}

pub(super) fn changed(f: &mut BackendForm) {
    f.rpc = Discovery::default();
    if f.auth == "detected" {
        f.auth = if core_rpc::direct(f.url.text.trim(), f.use_proxy) {
            "cookiefile"
        } else {
            "basic"
        }
        .into();
    }
    reset_test(f);
}

pub(super) fn active(f: &BackendForm, d: &Derived) -> bool {
    d.is_rpc
        && f.auth == "detected"
        && core_rpc::direct(&d.effective_url, f.use_proxy)
        && f.rpc
            .selected
            .as_ref()
            .is_some_and(|c| c.url == d.effective_url && c.network == d.network)
}

pub(super) fn add_reference(f: &BackendForm, args: &mut Value) {
    if let Some(selected) = &f.rpc.selected {
        args["credential_ref"] = json!(selected.reference);
        if let Some(folder) = &f.rpc.folder {
            args["core_folder"] = json!(folder);
        }
    }
}

fn available(f: &BackendForm) -> bool {
    f.open && !f.saving && f.test != "testing" && core_rpc::direct(f.url.text.trim(), f.use_proxy)
}

pub(super) fn find(app: &mut App) {
    let f = &app.settings.backend;
    if !available(f)
        || !derive(app).is_rpc
        || f.auth != "cookiefile"
        || (keep_login(f) && f.rpc.folder.is_none())
    {
        return;
    }
    let args = match &f.rpc.folder {
        Some(folder) => json!({"core_folder":folder}),
        None => json!({}),
    };
    let ticket = app.send_ticket(core_rpc::FILES, args, TAG);
    let rpc = &mut app.settings.backend.rpc;
    rpc.picker = None;

    rpc.candidates.clear();
    rpc.pending = Some(ticket);
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    if !app
        .settings
        .backend
        .rpc
        .pending
        .as_ref()
        .is_some_and(|ticket| ticket.answers(app))
    {
        return;
    }
    let d = derive(app);
    let f = &mut app.settings.backend;
    f.rpc.pending = None;
    if !available(f) || !d.is_rpc {
        return;
    }
    f.rpc.candidates = core_rpc::file_candidates(r, &d.network)
        .into_iter()
        .filter_map(|v| {
            let url = v["url"].as_str()?;
            if (f.initial.is_some() || d.effective_url != core_rpc::default_url(&d.network))
                && url != d.effective_url
            {
                return None;
            }
            Some(Candidate {
                url: url.into(),
                network: d.network.clone(),
                reference: v["credential_ref"].as_str().unwrap_or_default().into(),
                cookie: v["cookiefile"].as_str().map(str::to_owned),
            })
        })
        .collect();
    if f.rpc.candidates.len() == 1 {
        select_candidate(app, 0);
    }
}

pub(super) fn select_candidate(app: &mut App, index: usize) {
    let d = derive(app);
    let f = &mut app.settings.backend;
    if !d.is_rpc
        || !available(f)
        || f.rpc
            .candidates
            .get(index)
            .is_none_or(|c| c.network != d.network)
    {
        return;
    }
    let automatic = f.rpc.candidates.len() == 1;
    let chosen = f.rpc.candidates.swap_remove(index);
    f.rpc.candidates.clear();
    if !automatic {
        f.rpc.auto_network = None;
    }
    f.rpc.picker = None;
    f.url = te(&chosen.url);
    f.auth_val2 = te("");
    if let Some(path) = chosen.cookie {
        f.auth = "cookiefile".into();
        f.auth_val = te(&path);
        f.rpc.selected = None;
    } else {
        f.auth = "detected".into();
        f.auth_val = te("");
        f.rpc.selected = Some(chosen);
    }
    reset_test(f);
}

pub(super) fn set_folder(app: &mut App, folder: &str) {
    let d = derive(app);
    let path = core_rpc::cookie_in(std::path::Path::new(folder), &d.network);
    if let Some(path) = path.to_str() {
        let f = &mut app.settings.backend;
        changed(f);
        f.rpc.folder = Some(folder.into());

        f.auth = "cookiefile".into();
        f.auth_val = te(path);
        f.auth_val2 = te("");
        find(app);
    }
}

fn picker(f: &mut BackendForm) -> Arc<()> {
    f.rpc.pending = None;
    let ticket = Arc::new(());
    f.rpc.picker = Some(ticket.clone());
    ticket
}

fn current(f: &BackendForm, ticket: &Arc<()>) -> bool {
    available(f)
        && f.rpc
            .picker
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(ticket, p))
}

fn pick_folder(app: &mut App, tx: &mut rune::Tx) {
    let ticket = picker(&mut app.settings.backend);
    tx.open_folder(
        rune::FileDialogOptions {
            title: t("connections:add.core.pickDataTitle"),
            add_to_recent: false,
            ..Default::default()
        },
        move |app: &mut App, result: rune::FileDialogResult, _: &mut rune::Tx| {
            if current(&app.settings.backend, &ticket)
                && let Ok(Some(path)) = result
                && let Some(path) = path.to_str()
            {
                set_folder(app, path);
            }
        },
    );
}

fn pick_file(app: &mut App, tx: &mut rune::Tx) {
    let ticket = picker(&mut app.settings.backend);
    core_rpc::pick_cookie(tx, move |app, path| {
        let f = &mut app.settings.backend;
        if current(f, &ticket) && f.auth == "cookiefile" {
            changed(f);
            f.auth_val = te(&path);
        }
    });
}

pub(super) fn actions(tk: &Tk, f: &BackendForm) -> Option<El> {
    if f.rpc.candidates.is_empty() {
        return None;
    }
    let enabled = available(f);
    let mut list = col().w_full().gap(tk.r(0.5));
    for (index, c) in f.rpc.candidates.iter().enumerate() {
        list = list.child(
            row()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(tk.r(0.5))
                .child(
                    button(
                        tk,
                        format!("set-be-core-use-{index}"),
                        Variant::Outline,
                        Size::Sm,
                        None,
                        &tr("settings:backendModal.useCore", &[("url", &c.url)]),
                        enabled,
                    )
                    .press_if(enabled, move |a| select_candidate(a, index)),
                )
                .child(muted(
                    tk,
                    c.cookie
                        .clone()
                        .unwrap_or_else(|| t("connections:add.core.authBasicBitcoinConf")),
                )),
        );
    }
    Some(list)
}

pub(super) fn path_button(tk: &Tk, app: &App, layer: &mut Vec<El>) -> El {
    core_rpc::PathPicker {
        key: "set-be-core-cookie",
        select: |a| &mut a.settings.select,
        folder: pick_folder,
        file: pick_file,
    }
    .build(
        tk,
        layer,
        app.settings.select.as_deref(),
        available(&app.settings.backend),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(app: &mut App, tag: &'static str, data: Value) {
        let (id, (_, kind, _)) = app.pending.iter().find(|(_, (t, _, _))| *t == tag).unwrap();
        let (id, kind) = (id.clone(), kind.clone());
        crate::app::tests::drop_answers(app);
        crate::app::tests::answer(app, &id, &kind, data);
        app.pump();
    }

    fn home() -> Backend {
        model::backend_from_row(&json!({
            "name":"home", "kind":"bitcoinrpc", "chain":"bitcoin", "network":"main",
            "url":"http://127.0.0.1:8332"
        }))
    }

    #[test]
    fn add_core_follows_the_book_until_edited_without_contacting_core() {
        let mut a = crate::app::tests::quiet_app();
        open_add_own(&mut a, "bitcoin");
        a.settings.backend.preset = "core".into();
        apply_preset(&mut a);
        assert_eq!(a.settings.backend.url.text, core_rpc::default_url("main"));
        a.reads.insert(
            "ui.networks.binding".into(),
            crate::scene_reply(
                json!({
                    "state":"bound","domains":[{"chain":"bitcoin","network":"signet"}]
                }),
                None,
            ),
        );
        assert!(super::super::fixup(&mut a));
        assert_eq!(a.settings.backend.url.text, core_rpc::default_url("signet"));
        assert_eq!(a.settings.backend.auth, "cookiefile");
        assert_eq!(
            a.settings.backend.auth_val.text,
            core_rpc::default_cookie("signet")
        );
        let folder = std::env::temp_dir().join("Custom Core");
        set_folder(&mut a, folder.to_str().unwrap());
        assert_eq!(
            a.settings.backend.auth_val.text,
            folder.join("signet").join(".cookie").to_str().unwrap()
        );
        assert!(can_add(&a, &derive(&a)));
        assert!(
            a.sent.iter().any(|(kind, _)| kind == core_rpc::FILES)
                && !a
                    .sent
                    .iter()
                    .any(|(kind, _)| kind == "ui.backends.bitcoinrpc.test"
                        || kind == "ui.backends.detect_core")
        );
    }

    #[test]
    fn selecting_core_applies_an_editable_cookie_without_probing_or_saving() {
        let mut a = crate::app::tests::quiet_app();
        open_add_own(&mut a, "bitcoin");
        a.settings.backend.preset = "core".into();
        apply_preset(&mut a);
        let path = std::env::temp_dir().join("local").join(".cookie");
        let url = "http://127.0.0.1:19872";
        answer(
            &mut a,
            TAG,
            json!({"candidates":[
                {"url":url,"network":"main","cookiefile":path,"auth_source":"cookiefile"}
            ]}),
        );
        assert_eq!(a.settings.backend.url.text, url);
        assert_eq!(a.settings.backend.auth, "cookiefile");
        assert_eq!(
            std::path::Path::new(&a.settings.backend.auth_val.text),
            path
        );
        assert_eq!(a.settings.backend.test, "idle");
        assert!(!a.sent.iter().any(|(k, _)| matches!(
            k.as_str(),
            "ui.backends.bitcoinrpc.test" | "ui.backends.detect_core" | "ui.backends.create"
        )));
    }

    #[test]
    fn discovery_uses_only_the_chosen_reference_and_rejects_another_network() {
        let mut a = crate::app::tests::quiet_app();
        open_rpc_credentials(&mut a, &home());
        answer(&mut a, TAG, json!({"candidates":[]}));
        let folder = std::env::temp_dir().join("Custom Core");
        let folder = folder.to_str().unwrap();
        set_folder(&mut a, folder);

        assert_eq!(
            a.sent.last(),
            Some(&(core_rpc::FILES.into(), json!({"core_folder":folder})))
        );
        answer(
            &mut a,
            TAG,
            json!({"candidates":[
                {"url":home().url,"network":"signet","auth_source":"basic","credential_ref":"local-core:wrong-chain"},
                {"url":"http://node.example","network":"main","auth_source":"basic","credential_ref":"local-core:remote"},
                {"url":"http://127.0.0.1:1234","network":"main","auth_source":"basic","credential_ref":"local-core:other-port"},
                {"url":home().url,"network":"main","auth_source":"basic","credential_ref":"local-core:chosen"}
            ]}),
        );
        assert_eq!(a.settings.backend.auth, "detected");
        save(&mut a);
        assert_eq!(
            a.sent.last(),
            Some(&(
                "ui.backends.bitcoinrpc.test".into(),
                json!({"core_folder":folder,"credential_ref":"local-core:chosen"})
            ))
        );
        answer(
            &mut a,
            "settings.backend_test_rpc",
            json!({"reachable":true,"chain":"main","wallet_rpc":{"available":true}}),
        );
        let (kind, payload) = a.sent.last().unwrap();
        assert_eq!(kind, "ui.backends.update");
        assert_eq!(payload["credential_ref"], "local-core:chosen");
        assert_eq!(payload["core_folder"], folder);
        assert_eq!(payload["url"], home().url);
        for k in ["cookiefile", "username", "password"] {
            assert!(payload["config"].get(k).is_none());
            assert!(!payload["clear"].as_array().unwrap().contains(&json!(k)));
        }
        assert!(
            payload["clear"]
                .as_array()
                .unwrap()
                .contains(&json!("tor_proxy"))
        );
    }

    #[test]
    fn ignored_old_search_and_wrong_network_never_save() {
        let mut a = crate::app::tests::quiet_app();
        open_edit(&mut a, &home());

        choose_auth(&mut a.settings.backend, "basic");
        answer(
            &mut a,
            TAG,
            json!({"candidates":[
                {"url":home().url,"network":"main","auth_source":"basic","credential_ref":"local-core:stale"}
            ]}),
        );
        assert!(a.settings.backend.rpc.candidates.is_empty());
        a.settings.backend.auth_val = te("user");
        a.settings.backend.auth_val2 = te("test");
        save(&mut a);
        answer(
            &mut a,
            "settings.backend_test_rpc",
            json!({"reachable":true,"chain":"testnet4"}),
        );
        assert_eq!(a.settings.backend.test, "fail");
        assert!(!a.settings.backend.saving);
        save(&mut a);
        answer(
            &mut a,
            "settings.backend_test_rpc",
            json!({"reachable":true,"chain":"main","wallet_rpc":{"available":false}}),
        );
        assert_eq!(a.settings.backend.test, "fail");
        assert!(!a.sent.iter().any(|(kind, _)| kind == "ui.backends.update"));
    }
}
