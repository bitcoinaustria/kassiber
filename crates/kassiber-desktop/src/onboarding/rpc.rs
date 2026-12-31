//! Manual Bitcoin Core setup. One active login is used for both Test and Finish.
use super::{
    BackendKind, BackendMode, Form, Test,
    fields::{self as f, Text},
    reset_test,
};
use crate::{
    app::{App, Reply},
    core_rpc,
    i18n::t,
    theme::Tk,
    ui::button::{Size, Variant, button},
};
use rune::{El, TextEdit, col, row};
use serde_json::{Value, json};

pub(super) const TAG: &str = "onboarding.core_test";

#[derive(Clone, Default)]
pub struct Login {
    basic: bool,
    explicit_basic: bool,
    pub cookie: TextEdit,
    username: TextEdit,
    password: TextEdit,
}

impl Login {
    pub fn complete(&self, form: &Form) -> bool {
        if self.basic {
            !self.username.text.trim().is_empty() && !self.password.text.trim().is_empty()
        } else {
            core_rpc::direct(&form.backend_url.text, form.use_proxy)
                && core_rpc::valid_cookie_path(&core_rpc::cookie_path(&self.cookie.text, "main"))
        }
    }

    pub fn hint(&self) -> &'static str {
        if self.basic {
            "onboarding:connections.rpcRequired"
        } else {
            "onboarding:connections.cookieRequired"
        }
    }

    pub fn config(&self) -> Value {
        if self.basic {
            json!({"username":self.username.text.trim(),"password":self.password.text.trim()})
        } else {
            json!({"cookiefile":core_rpc::cookie_path(&self.cookie.text,"main")})
        }
    }
}

impl Form {
    pub fn external_core(&self) -> bool {
        self.backend_mode == Some(BackendMode::Custom)
            && self.backend_kind == BackendKind::BitcoinRpc
            && !super::node::selected(self)
    }
    pub fn manual_core(&self) -> bool {
        self.backend_mode == Some(BackendMode::Custom)
            && self.backend_kind == BackendKind::BitcoinRpc
            && self.detected_ref().is_none()
    }
}

pub(super) fn needs_test(app: &App) -> bool {
    let ui = &app.onboarding;
    ui.form.external_core()
        && ui.test != Test::Ok
        && !ui.previous_locked
        && !crate::shell::offline(app)
}

pub(super) fn test(app: &mut App) {
    let ui = &mut app.onboarding;
    if ui.test == Test::Testing {
        return;
    }
    let f = &ui.form;
    let mut args = if let Some(reference) = f.detected_ref() {
        let mut args = json!({"credential_ref":reference});
        if let Some(folder) = &f.core_folder {
            args["core_folder"] = json!(folder);
        }
        args
    } else {
        json!({"url":f.custom_endpoint(),"network":"main","config":f.rpc.config()})
    };

    if let Some(proxy) = f.backend_proxy() {
        args["proxy"] = json!(proxy);
    }
    ui.node.cancel_search();
    ui.test = Test::Testing;
    ui.test_log.clear();
    app.onboarding.test_ticket = Some(app.send_ticket("ui.backends.bitcoinrpc.test", args, TAG));
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    let ui = &app.onboarding;
    if !ui
        .test_ticket
        .as_ref()
        .is_some_and(|ticket| ticket.answers(app))
    {
        return;
    }
    let ui = &mut app.onboarding;
    ui.test_ticket = None;
    if ui.step != 1 || !ui.form.external_core() {
        reset_test(app);
        return;
    }
    let Some(error) = core_rpc::test_error(r, "main") else {
        ui.test = Test::Ok;
        ui.core_health = Some(r.data.clone());
        super::submit(app);
        return;
    };
    ui.test = Test::Fail;
    ui.test_log = t(error);
}

/// Continue with the existing offline setup path. Never save a rejected login.
pub(super) fn later(a: &mut App) {
    if a.onboarding.step != 1
        || !a.onboarding.form.external_core()
        || a.onboarding.test != Test::Fail
        || a.onboarding.submitting
    {
        return;
    }
    a.onboarding.form.backend_mode = Some(BackendMode::Skip);
    reset_login(a);
    super::submit(a);
}

pub(super) fn changed(app: &mut App) {
    app.onboarding.node.clear_detection();
    reset_test(app);
}

pub(super) fn reset_login(app: &mut App) {
    let ui = &mut app.onboarding;
    ui.form.core_ref = None;
    ui.form.core_folder = None;
    ui.reveal.remove("corePassword");
    ui.form.rpc = Login::default();
    if ui.form.manual_core() {
        if core_rpc::direct(&ui.form.backend_url.text, ui.form.use_proxy) {
            ui.form.rpc.cookie = TextEdit::new(core_rpc::default_cookie("main"));
        } else {
            ui.form.rpc.basic = true;
        }
    }
    changed(app);
}

pub(super) fn endpoint_changed(app: &mut App) {
    let ui = &mut app.onboarding;
    let f = &mut ui.form;
    if f.backend_kind == BackendKind::BitcoinRpc {
        let direct = core_rpc::direct(&f.backend_url.text, f.use_proxy);
        f.core_ref = None;
        f.core_folder = None;
        f.rpc.basic = f.rpc.explicit_basic || !direct;
        f.rpc.username = Default::default();
        f.rpc.password = Default::default();
        ui.reveal.remove("corePassword");
        if !f.rpc.basic && f.rpc.cookie.text.is_empty() {
            f.rpc.cookie = TextEdit::new(core_rpc::default_cookie("main"));
        }
        ui.node.cancel_search();
        reset_test(app);
    } else {
        reset_test(app);
    }
}

pub(super) fn set_mode(app: &mut App, mode: &str) {
    if app.onboarding.form.rpc.basic == (mode == "basic") {
        return;
    }
    reset_login(app);
    if mode == "basic" {
        app.onboarding.form.rpc = Login {
            basic: true,
            explicit_basic: true,
            ..Default::default()
        };
    }
}

pub(super) fn use_cookie(app: &mut App, path: String) {
    reset_login(app);
    app.onboarding.form.rpc.cookie = TextEdit::new(path);
}

pub(super) fn fields(app: &App, tk: &Tk, layer: &mut Vec<El>) -> El {
    let ui = &app.onboarding;
    let form = &ui.form;
    let login = &form.rpc;
    // Swapping authentication must retire the previous fields immediately,
    // including any revealed password.
    let mut view = col()
        .key(if form.detected_ref().is_some() {
            "onb-core-detected"
        } else if login.basic {
            "onb-core-password-fields"
        } else {
            "onb-core-cookie-fields"
        })
        .transition(rune::Transition::none())
        .mount_whole()
        .w_full()
        .gap(tk.r(0.75));
    if form.detected_ref().is_some() {
        return view.child(
            row().child(
                button(
                    tk,
                    "onb-core-edit",
                    Variant::Outline,
                    Size::Sm,
                    None,
                    &t("connections:add.core.editAuth"),
                    true,
                )
                .on_press(reset_login),
            ),
        );
    }
    if core_rpc::direct(&form.backend_url.text, form.use_proxy) {
        view = view.child(f::select(
            app,
            tk,
            layer,
            "onb-core-auth",
            &t("connections:add.core.authMode"),
            if login.basic { "basic" } else { "cookiefile" },
            vec![
                f::opt("cookiefile", t("connections:add.core.authCookiefile")),
                f::opt("basic", t("connections:add.core.authBasic")),
            ],
            set_mode,
        ));
    }
    if login.basic {
        if form.use_proxy {
            view = view.child(f::note(
                tk,
                &crate::icons::INFO,
                &t("connections:add.core.cookieLocal"),
            ));
        }
        let mut user = Text::new(
            "coreUsername",
            t("connections:add.core.username"),
            &login.username,
            String::new(),
            |a| &mut a.onboarding.form.rpc.username,
        );
        let mut pass = Text::new(
            "corePassword",
            t("connections:add.core.password"),
            &login.password,
            String::new(),
            |a| &mut a.onboarding.form.rpc.password,
        );
        user.on_change = Some(changed);
        pass.on_change = Some(changed);
        pass.secure = true;
        pass.revealed = ui.reveal.contains("corePassword");
        let view = view.child(
            row()
                .w_full()
                .gap(tk.r(0.75))
                .child(col().grow(1.).min_w(0.).child(user.build(tk)))
                .child(col().grow(1.).min_w(0.).child(pass.build(tk))),
        );
        if core_rpc::direct(&form.backend_url.text, form.use_proxy)
            && core_rpc::cookie_user(&login.username.text)
        {
            view.child(core_rpc::cookie_advice(tk, reset_login))
        } else {
            view
        }
    } else {
        let mut file = Text::new(
            "coreCookie",
            t("connections:add.core.cookiefile"),
            &login.cookie,
            String::new(),
            |a| &mut a.onboarding.form.rpc.cookie,
        );
        file.on_change = Some(changed);
        let pick = core_rpc::PathPicker {
            key: "onb-core-cookie",
            select: |a| &mut a.onboarding.select,
            folder: super::node::pick_core_folder,
            file: |a, tx| {
                let token = super::node::picker(a);
                core_rpc::pick_cookie(tx, move |a, path| {
                    if super::node::current_picker(a, &token) {
                        use_cookie(a, path);
                    }
                });
            },
        }
        .build(tk, layer, ui.select.as_deref(), ui.test != Test::Testing);
        view.child(
            row()
                .w_full()
                .items_end()
                .gap(tk.r(0.5))
                .child(col().grow(1.).min_w(0.).child(file.build(tk)))
                .child(pick),
        )
        .child(f::note(
            tk,
            &crate::icons::INFO,
            &t("connections:add.core.cookieHint"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::tests::{answer, drop_answers, quiet_app},
        onboarding::{SECURITY_STEP, choose_existing, choose_protocol, go_back, submit},
    };

    const KIND: &str = "ui.backends.bitcoinrpc.test";
    fn setup() -> App {
        let mut a = quiet_app();
        a.onboarding.step = 1;
        choose_existing(&mut a);
        choose_protocol(&mut a, BackendKind::BitcoinRpc);
        a
    }

    fn result(a: &mut App, data: Value) {
        drop_answers(a);
        let id = a
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == TAG)
            .unwrap()
            .0
            .clone();
        answer(a, &id, KIND, data);
        a.pump();
    }

    #[test]
    fn default_names_skip_saved_names_without_changing_user_input() {
        let mut a = quiet_app();
        a.reads.insert(
            "ui.backends.settings.list".into(),
            crate::scene_reply(
                json!({"backends":[{"name":"MY NODE"},{"name":"My node-2"}]}),
                None,
            ),
        );
        choose_existing(&mut a);
        assert_eq!(a.onboarding.form.backend_name.text, "My node-3");
        a.onboarding.named_server = true;
        a.onboarding.form.backend_name = TextEdit::new("home-node");
        choose_existing(&mut a);
        assert_eq!(a.onboarding.form.backend_name.text, "home-node");
    }
    #[test]
    fn returning_to_an_edited_local_endpoint_does_not_replace_it() {
        let mut a = setup();
        a.onboarding.form.backend_url = TextEdit::new("http://127.0.0.1:19872");
        endpoint_changed(&mut a);
        a.sent.clear();
        choose_existing(&mut a);
        assert!(!a.sent.iter().any(|(kind, _)| kind == core_rpc::FILES));
        assert_eq!(
            a.onboarding.form.custom_endpoint(),
            "http://127.0.0.1:19872"
        );
    }

    #[test]
    fn selecting_core_prefills_local_files_and_tests_only_on_continue() {
        let mut a = setup();
        let id = a
            .pending
            .iter()
            .find(|(_, (_, kind, _))| kind == core_rpc::FILES)
            .unwrap()
            .0
            .clone();
        let path = std::env::temp_dir().join("chosen").join(".cookie");
        let url = "http://127.0.0.1:19872";
        drop_answers(&mut a);
        answer(
            &mut a,
            &id,
            core_rpc::FILES,
            json!({"candidates":[
                {"url":url,"network":"main","cookiefile":path,"auth_source":"cookiefile"},
                {"url":"http://127.0.0.1:1234","network":"signet","cookiefile":path,"auth_source":"cookiefile"}
            ]}),
        );
        a.pump();
        assert_eq!(a.onboarding.form.backend_url.text, url);
        assert_eq!(
            std::path::Path::new(&a.onboarding.form.rpc.cookie.text),
            path
        );
        assert_eq!(a.onboarding.test, Test::Idle);
        assert!(
            !a.sent
                .iter()
                .any(|(k, _)| k == KIND || k == "ui.backends.detect_core")
        );
        submit(&mut a);
        assert_eq!(
            a.sent.last().unwrap(),
            &(
                KIND.into(),
                json!({"url":url,"network":"main","config":{"cookiefile":path}})
            )
        );
    }

    #[test]
    fn only_a_current_mainnet_wallet_probe_advances_manual_setup() {
        let mut a = setup();
        let path = core_rpc::default_cookie("main");
        a.onboarding.form.backend_url = TextEdit::new("127.0.0.1:8332");
        endpoint_changed(&mut a);
        use_cookie(
            &mut a,
            std::path::Path::new(&path)
                .parent()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        );
        assert!(
            a.sent
                .iter()
                .all(|(k, _)| k == core_rpc::FILES || !k.starts_with("ui.backends."))
        );
        submit(&mut a);
        assert_eq!(a.onboarding.step, 1);
        assert_eq!(
            a.sent.last().unwrap(),
            &(
                KIND.into(),
                json!({"url":"http://127.0.0.1:8332","network":"main","config":{"cookiefile":path}})
            )
        );
        result(
            &mut a,
            json!({"reachable":true,"chain":"regtest","wallet_rpc":{"available":true}}),
        );
        assert_eq!(a.onboarding.test, Test::Fail);
        assert_eq!(a.onboarding.step, 1);
        submit(&mut a);
        result(
            &mut a,
            json!({"reachable":true,"chain":"main","wallet_rpc":{"available":false}}),
        );
        assert_eq!(a.onboarding.test, Test::Fail);
        submit(&mut a);
        result(
            &mut a,
            json!({"reachable":true,"chain":"main","wallet_rpc":{"available":true}}),
        );
        assert_eq!(a.onboarding.step, SECURITY_STEP);
        let args = a
            .onboarding
            .form
            .complete_args(BackendMode::Custom, 0, "FIFO");
        assert_eq!(args["backend"]["cookiefile"], path);
        assert!(args["backend"].get("password").is_none());
        go_back(&mut a);
        set_mode(&mut a, "basic");
        assert!(needs_test(&a));
        assert!(!a.onboarding.form.connections_complete());
    }

    #[test]
    fn a_failed_login_can_continue_offline_without_saving_a_bad_backend() {
        let mut a = setup();
        submit(&mut a);
        result(&mut a, json!({"reachable":false}));
        later(&mut a);
        assert_eq!(a.onboarding.form.backend_mode, Some(BackendMode::Skip));
        assert_eq!(a.onboarding.step, SECURITY_STEP);
        assert_eq!(a.onboarding.test, Test::Idle);
    }

    #[test]
    fn mode_and_endpoint_changes_drop_stale_probes_and_passwords() {
        let mut a = setup();
        submit(&mut a);
        drop_answers(&mut a);
        let id = a
            .pending
            .iter()
            .find(|(_, (tag, _, _))| *tag == TAG)
            .unwrap()
            .0
            .clone();
        set_mode(&mut a, "basic");
        answer(
            &mut a,
            &id,
            KIND,
            json!({"reachable":true,"chain":"main","wallet_rpc":{"available":true}}),
        );
        a.pump();
        assert_eq!(a.onboarding.step, 1);
        assert_eq!(a.onboarding.test, Test::Idle);
        let f = &mut a.onboarding.form;
        f.rpc.username = TextEdit::new("user");
        f.rpc.password = TextEdit::new("rpc-secret");
        let args = f.complete_args(BackendMode::Custom, 0, "FIFO");
        assert_eq!(args["backend"]["password"], "rpc-secret");
        assert!(args["backend"].get("cookiefile").is_none());
        assert!(
            f.complete_args(BackendMode::Skip, 0, "FIFO")
                .get("backend")
                .is_none()
        );
        f.backend_url = TextEdit::new("https://node.example");
        endpoint_changed(&mut a);
        assert!(a.onboarding.form.rpc.password.text.is_empty());
        assert!(!a.onboarding.form.connections_complete());
    }

    #[test]
    fn port_edits_keep_the_mode_and_path_but_never_forward_a_cookie_to_a_remote_host() {
        let mut a = setup();
        use_cookie(&mut a, "~/custom/.cookie".into());
        a.onboarding.form.backend_url = TextEdit::new("https://node.example");
        endpoint_changed(&mut a);
        assert!(a.onboarding.form.rpc.basic);
        assert!(!a.onboarding.form.connections_complete());
        a.onboarding.form.backend_url = TextEdit::new("http://localhost:9332");
        endpoint_changed(&mut a);
        assert_eq!(a.onboarding.form.rpc.cookie.text, "~/custom/.cookie");
        assert!(!a.onboarding.form.rpc.basic);
        set_mode(&mut a, "basic");
        a.onboarding.form.backend_url = TextEdit::new("http://localhost:8332");
        endpoint_changed(&mut a);
        assert!(a.onboarding.form.rpc.basic);
    }

    #[test]
    fn locked_setup_does_not_probe_the_previous_project() {
        let mut a = setup();
        a.onboarding.previous_locked = true;
        submit(&mut a);
        assert_eq!(a.onboarding.step, SECURITY_STEP);
        assert!(
            a.sent
                .iter()
                .all(|(k, _)| k == core_rpc::FILES || !k.starts_with("ui.backends."))
        );
    }
}
