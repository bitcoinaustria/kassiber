//! Bitcoin import has two distinct user actions. Review is local and can
//! never start a job. Save uses the canonical account shown in that review.
use super::{Step, libs::wallet_material, scanner, selected, st, stm, submitting};
use crate::{
    app::{App, Reply},
    i18n::{Lang, t_in},
};
use kassiber_qr_frames::{Refusal, is_frame};
use rune::{TextEdit, Tx};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Deserialize)]
pub(super) struct Address {
    pub branch: String,
    pub address: String,
}

#[derive(Clone, Deserialize)]
pub(super) struct Account {
    pub wallet_material: String,
    pub script: String,
    pub policy: Option<String>,
    pub origins: Vec<String>,
    pub addresses: Vec<Address>,
}

#[derive(Default)]
pub(super) struct Import {
    pub accounts: Vec<Account>,
    pub chosen: Option<usize>,
    pub advanced: bool,
    pub hover: bool,
    pub brand: Option<&'static str>,
    scope: Value,
    script_type: String,
    generation: u64,
}

pub(super) fn available(a: &App) -> bool {
    a.ov.add_open
        && !a.locked
        && !a.prefs.hide_sensitive()
        && !super::history_import(a)
        && selected(a).id == "descriptor"
        && st(a).step == Step::Setup
}

pub(super) fn stale(a: &App) -> bool {
    let s = st(a);
    (!s.import.accounts.is_empty() || s.preview_pending)
        && (s.import.scope != a.expected_scope() || s.import.generation != a.book_generation)
}

pub(super) fn review(a: &App) -> Option<&Account> {
    let s = st(a);
    let account = s.import.accounts.get(s.import.chosen?)?;
    (available(a)
        && !stale(a)
        && s.form.import_network.is_some()
        && s.form.script_type == s.import.script_type
        && s.form.wallet_material.text == account.wallet_material)
        .then_some(account)
}

pub(super) fn reset(a: &mut App) {
    let s = stm(a);
    s.form.import_network = None;
    s.form.sync_after = false;
    s.preview_req = None;
    s.preview_pending = false;
    s.preview_gen += 1;
    s.preview_error = None;
    s.setup_error = None;
    s.import = Import {
        brand: s.import.brand,
        ..Default::default()
    };
    s.select = None;
    s.date_picker = None;
    s.required_hint = None;
    super::submit::coverage_inputs_changed(a);
}

pub(super) fn edited(a: &mut App) {
    stm(a).form.inbox = None;
    reset(a);
}

pub(super) fn editable(a: &App) -> bool {
    available(a)
        && !submitting(a)
        && !scanner::is_open(a)
        && !st(a).preview_pending
        && !super::usb::busy(a)
        && review(a).is_none()
}

/// Whether the field holds captured QR code frames, which only this import can read.
pub(super) fn frames(a: &App) -> bool {
    available(a) && is_frame(&st(a).form.wallet_material.text)
}

pub(super) fn ready(a: &App) -> bool {
    let f = &st(a).form;
    if !editable(a) || !st(a).import.accounts.is_empty() {
        return false;
    }
    if frames(a) {
        return true;
    }
    match wallet_material::detect(&f.wallet_material.text).kind {
        wallet_material::Kind::Empty | wallet_material::Kind::Unknown => false,
        wallet_material::Kind::BareXpub => !f.script_type.is_empty(),
        _ => true,
    }
}

pub(super) fn preview(a: &mut App) {
    if !ready(a) {
        return;
    }
    let f = &st(a).form;
    request(
        a,
        json!({"wallet_material":f.wallet_material.text,"script_type":f.script_type}),
    );
}

fn request(a: &mut App, args: Value) {
    reset(a);
    let scope = a.expected_scope();
    let generation = a.book_generation;
    let sent = a.send_ticket_id(
        "ui.wallets.read_public_export",
        super::scoped(a, args),
        "wallets.add.public",
    );
    let s = stm(a);
    s.import.scope = scope;
    s.import.generation = generation;
    s.import.script_type = s.form.script_type.clone();
    s.preview_pending = true;
    s.preview_req = Some((s.preview_gen, Some(sent)));
}

// A file or daemon reply can arrive before the first translated frame.
pub(super) fn refuse(a: &mut App) {
    stm(a).setup_error = Some(t_in("connections:walletImport.invalid", a.prefs.lang));
}

/// Why a captured QR code or its frames were refused.
pub(super) fn refusal(why: Refusal, lang: Lang) -> String {
    t_in(
        &format!("connections:walletImport.refused.{}", why.code()),
        lang,
    )
}

pub(super) fn file(a: &mut App, path: Option<&Path>) {
    if !editable(a) {
        return;
    }
    let Some(path) = path.and_then(Path::to_str).filter(|s| *s == s.trim()) else {
        refuse(a);
        return;
    };
    replace_export(a, json!({"source_file":path}));
}

/// An export read by a connected device or the camera. It is checked like any other, and only
/// what passes gets into the form.
pub(super) fn from_reader(a: &mut App, export: String) {
    if !editable(a) {
        return;
    }
    replace_export(a, json!({"wallet_material":export}));
}

fn replace_export(a: &mut App, args: Value) {
    let s = stm(a);
    s.form.inbox = None;
    s.form.script_type.clear();
    s.form.wallet_material = TextEdit::default();
    request(a, args);
}

/// A file of a Smart Import preview, by its paths, index and digest.
pub(super) fn from_inbox(a: &mut App, selection: Value) {
    if editable(a) {
        request(a, json!({"inbox":selection}));
    }
}

pub(super) fn pick(a: &mut App, tx: &mut Tx) {
    if !editable(a) {
        return;
    }
    let Some(token) = super::begin_file_dialog(a) else {
        return;
    };
    let binding = |a: &App| (a.book_generation, st(a).preview_gen);
    let initial = binding(a);
    tx.open_file(
        rune::FileDialogOptions::default(),
        move |a: &mut App, result, _: &mut Tx| {
            if super::finish_file_dialog(a, token)
                && initial == binding(a)
                && !matches!(result, Ok(None))
            {
                file(a, result.ok().flatten().as_deref());
            }
        },
    );
}

pub(super) fn choose(a: &mut App, index: usize, epoch: u64) {
    if !editable(a)
        || epoch != st(a).preview_gen
        || st(a).import.scope != a.expected_scope()
        || st(a).import.generation != a.book_generation
    {
        return;
    }
    let s = stm(a);
    let Some(account) = s.import.accounts.get(index) else {
        return;
    };
    s.form.wallet_material = TextEdit::new(&account.wallet_material);
    s.import.chosen = Some(index);
    s.form_gen += 1;
    s.select = None;
}

pub(super) fn answer(a: &mut App, r: &Reply) {
    let Some((epoch, Some((_, ticket)))) = st(a).preview_req.as_ref() else {
        return;
    };
    if *epoch != st(a).preview_gen || !ticket.answers(a) {
        return;
    }
    let epoch = *epoch;
    let s = stm(a);
    s.preview_req = None;
    s.preview_pending = false;
    if !editable(a)
        || st(a).import.scope != a.expected_scope()
        || st(a).import.generation != a.book_generation
    {
        return;
    }
    if r.error.is_none() {
        if let Some(key) = r.data["bare_key"].as_str() {
            // The account still comes from the same export. Only its script
            // type needs to be chosen before the next review.
            super::set_material(a, key.to_owned());
            return;
        }
        if let Some(network) = r.data["network"].as_str().filter(|n| !n.is_empty())
            && let Ok(accounts) = serde_json::from_value::<Vec<Account>>(r.data["accounts"].clone())
            && !accounts.is_empty()
            && accounts.iter().all(|c| {
                !c.wallet_material.is_empty()
                    && !c.addresses.is_empty()
                    && c.addresses.iter().all(|v| !v.address.is_empty())
            })
        {
            let s = stm(a);
            s.form.import_network = Some(network.to_owned());
            s.import.accounts = accounts;
            if s.import.accounts.len() == 1 {
                choose(a, 0, epoch);
            }
            return;
        }
    }
    let why = r.error_detail["details"]["reason"].as_str();
    match why.and_then(Refusal::from_code) {
        Some(why) => {
            if why == Refusal::PrivateKey {
                stm(a).form.wallet_material = TextEdit::default();
            }
            stm(a).setup_error = Some(refusal(why, a.prefs.lang));
        }
        None => refuse(a),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{close, open, picker, setup_back, submit};
    use super::*;
    use crate::app::Privacy;
    fn start() -> App {
        let mut a = crate::app::tests::quiet_app();
        a.locked = false;
        open(&mut a, None);
        picker::open_device(&mut a, "ledger");
        assert_eq!(selected(&a).id, "descriptor");
        assert!(!st(&a).form.sync_after);
        a
    }

    fn result(a: &mut App, id: &str, accounts: Value) {
        a.deliver_as(
            "wallets.add.public",
            id,
            Reply {
                kind: "ui.wallets.read_public_export".into(),
                data: json!({"network":"testnet4","accounts":accounts}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
    }
    fn account() -> Value {
        json!({"script":"P2WPKH","wallet_material":"xpubExample","origins":[],"addresses":[{"branch":"receive","address":"tb1qexample"}]})
    }
    fn request_id(a: &App) -> String {
        st(a)
            .preview_req
            .as_ref()
            .unwrap()
            .1
            .as_ref()
            .unwrap()
            .0
            .clone()
    }
    #[test]
    fn no_backend_survives_late_options_and_save_until_form_reset() {
        let mut a = start();
        let options = Reply {
            kind: "ui.backends.options".into(),
            data: json!({"backends":[{"name":"public","chain":"bitcoin","kind":"electrum","is_default":true}]}),
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        a.reads.insert(options.kind.clone(), options.clone());
        submit::apply_default_backend(&mut a);
        assert_eq!(st(&a).form.backend, "public");
        stm(&mut a).form.sync_after = true;
        submit::choose_backend(&mut a, "");
        assert!(!st(&a).form.sync_after);
        stm(&mut a).form.wallet_material = TextEdit::new("xpubExample");
        stm(&mut a).form.script_type = "p2wpkh".into();
        submit::submit(&mut a);
        let id = request_id(&a);
        result(&mut a, &id, json!([account()]));
        submit::on_reply(&mut a, "wallets.add.backends", &options);
        assert!(st(&a).form.backend.is_empty());
        submit::submit(&mut a);
        let job = st(&a).job.as_ref().unwrap();
        let (kind, args) = job.sent.as_ref().unwrap();
        assert_eq!(kind, "ui.wallets.create");
        assert!(args.get("backend").is_none());
        assert!(job.syncs.is_empty());

        let source = selected(&a);
        super::super::reset_form(&mut a, source);
        assert_eq!(st(&a).form.backend, "public");
        assert!(!st(&a).form.sync_after);
        submit::choose_backend(&mut a, "");
        submit::choose_backend(&mut a, "public");
        assert!(!st(&a).form.no_backend_selected);
        assert!(!st(&a).form.sync_after);
    }

    #[test]
    fn bare_keys_need_an_explicit_type_then_a_local_review_then_save() {
        let mut a = start();
        stm(&mut a).form.wallet_material = TextEdit::new("xpubExample");
        submit::submit(&mut a);
        assert!(st(&a).job.is_none() && !st(&a).preview_pending);
        stm(&mut a).form.script_type = "p2wpkh".into();
        submit::submit(&mut a);
        let id = request_id(&a);
        assert!(st(&a).job.is_none());
        result(&mut a, &id, json!([account()]));
        assert!(review(&a).is_some());
        assert!(a.read("ui.wallets.read_public_export").is_none());
        submit::submit(&mut a);
        let job = st(&a).job.as_ref().unwrap();
        let (kind, args) = job.sent.as_ref().unwrap();
        assert_eq!(kind, "ui.wallets.create");
        assert_eq!(args["script_types"], json!(["p2wpkh"]));
        assert_eq!(args["network"], "testnet4");
        assert!(job.syncs.is_empty());
    }
    #[test]
    fn refusals_follow_the_book_language_even_before_the_first_frame() {
        let mut a = start();
        a.prefs.lang = crate::i18n::Lang::De;
        file(&mut a, None);
        assert_eq!(
            st(&a).setup_error.as_deref(),
            Some(t_in("connections:walletImport.invalid", crate::i18n::Lang::De).as_str())
        );
    }

    fn refused(a: &mut App, id: &str, reason: &str) {
        a.deliver_as(
            "wallets.add.public",
            id,
            Reply {
                kind: "ui.wallets.read_public_export".into(),
                data: Value::Null,
                error: Some("refused".into()),
                error_detail: json!({"code":"validation","details":{"reason":reason}}),
                elapsed: std::time::Duration::ZERO,
            },
        );
    }

    #[test]
    fn a_refused_qr_capture_says_why() {
        let mut a = start();
        for (reason, key) in [
            ("missing_frames", "walletImport.refused.missing_frames"),
            ("something new", "walletImport.invalid"),
        ] {
            file(&mut a, Some(Path::new("/synthetic")));
            let id = request_id(&a);
            refused(&mut a, &id, reason);
            let expected = t_in(&format!("connections:{key}"), a.prefs.lang);
            assert_eq!(st(&a).setup_error, Some(expected));
        }
    }

    #[test]
    fn a_pasted_private_code_leaves_the_field_and_a_damaged_one_stays() {
        for (reason, kept) in [("private_key", false), ("unreadable", true)] {
            let mut a = start();
            stm(&mut a).form.wallet_material = TextEdit::new("ur:crypto-seed/oeadgd");
            assert!(frames(&a) && ready(&a));
            preview(&mut a);
            let id = request_id(&a);
            refused(&mut a, &id, reason);
            assert_eq!(!st(&a).form.wallet_material.text.is_empty(), kept);
            assert!(st(&a).setup_error.is_some());
        }
    }

    #[test]
    fn frames_count_only_where_the_public_import_reads_them() {
        let text = "ur:crypto-account/1-3/oead";
        let mut a = start();
        stm(&mut a).form.wallet_material = TextEdit::new(text);
        assert!(frames(&a));
        // A source without that import, and the edit form's detector.
        a.ov.add_selected = Some("liquid-descriptor");
        assert!(!frames(&a) && !ready(&a));
        assert_eq!(
            wallet_material::detect(text).kind,
            wallet_material::Kind::Unknown
        );
    }

    #[test]
    fn replacing_a_public_export_does_not_finish_the_inbox_file() {
        for replacement in ["unchanged", "file", "reader", "scan", "paste"] {
            let mut a = crate::app::tests::quiet_app();
            a.route = crate::app::Route("/imports".into());
            a.locked = false;
            a.prefs.privacy = Privacy::Normal;
            super::super::open_inbox_export(&mut a, json!({}), "original".into());
            let id = request_id(&a);
            let mut original = account();
            original["wallet_material"] = json!(super::super::PUBLIC_SAMPLE);
            result(&mut a, &id, json!([original]));
            assert!(review(&a).is_some());
            if replacement != "unchanged" {
                setup_back(&mut a);
                let material = super::super::PUBLIC_SAMPLE.replace("4ba43603", "4ba43604");
                match replacement {
                    "file" => file(&mut a, Some(Path::new("/replacement"))),
                    "reader" => from_reader(&mut a, material.clone()),
                    "scan" => {
                        super::super::on_material_scanned(&mut a, material.clone());
                        preview(&mut a);
                    }
                    _ => {
                        stm(&mut a).form.wallet_material = TextEdit::new(&material);
                        edited(&mut a);
                        preview(&mut a);
                    }
                }
                let id = request_id(&a);
                let mut other = account();
                other["wallet_material"] = json!(material);
                result(&mut a, &id, json!([other]));
            }
            stm(&mut a).form.label = TextEdit::new("Reviewed account");
            submit::submit(&mut a);
            let job = st(&a).job.as_ref().expect(replacement);
            let binding = job.form.inbox_file().map(|file| file.key.as_str());
            assert_eq!(
                binding,
                (replacement == "unchanged").then_some("original"),
                "{replacement}"
            );
        }
    }

    #[test]
    fn selected_export_returns_to_imports_and_never_skips_review() {
        let mut a = crate::app::tests::quiet_app();
        a.route = crate::app::Route("/imports".into());
        a.locked = false;
        a.prefs.privacy = Privacy::HideAll;
        super::super::open_inbox_export(&mut a, json!({}), String::new());
        assert!(!a.ov.add_open);
        a.prefs.privacy = Privacy::Normal;
        super::super::open_inbox_export(&mut a, json!({}), String::new());
        assert!(st(&a).preview_pending && st(&a).job.is_none());
        let id = request_id(&a);
        result(&mut a, &id, json!([account()]));
        assert!(review(&a).is_some() && st(&a).job.is_none());
        close(&mut a);
        assert_eq!(a.route.path(), "/imports");
        assert!(st(&a).form.wallet_material.text.is_empty());
    }
    #[test]
    fn close_edits_mask_and_book_changes_retire_public_authority() {
        let mut a = start();
        file(&mut a, Some(Path::new("/synthetic")));
        let id = request_id(&a);
        close(&mut a);
        open(&mut a, Some("descriptor"));
        result(&mut a, &id, json!([account()]));
        assert!(review(&a).is_none());
        file(&mut a, Some(Path::new("/synthetic")));
        let id = request_id(&a);
        result(&mut a, &id, json!([account(), account()]));
        assert!(review(&a).is_none());
        let epoch = st(&a).preview_gen;
        choose(&mut a, 1, epoch);
        assert!(review(&a).is_some());
        a.prefs.privacy = Privacy::HideAll;
        submit::submit(&mut a);
        assert!(st(&a).job.is_none() && review(&a).is_none());
        a.prefs.privacy = Privacy::Normal;
        a.book_generation += 1;
        assert!(review(&a).is_none());
        setup_back(&mut a);
        choose(&mut a, 0, epoch);
        assert!(review(&a).is_none());
    }
}
