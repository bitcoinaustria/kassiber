use super::*;
#[test]
fn versioned_observations_do_not_revalidate_after_reverting_a_policy() {
    let dir = file::temp_dir("local-version");
    let account = "1".repeat(64);
    let policy = "2".repeat(64);
    let other = "3".repeat(64);
    let k = "4".repeat(64);
    let mut s = State {
        fixture: Some(dir.clone()),
        ..State::default()
    };
    s.load(&account, &policy);
    let mut snapshot = WalletPolicySnapshot {
        account_id: account.clone(),
        policy_id: policy.clone(),
        network: "signet".into(),
        script_type: "wpkh".into(),
        required: 1,
        key_ids: vec![k.clone()],
    };
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    s.change(|l| {
        l.push(
            Check::Signer {
                key: k.clone(),
                usb: true,
            },
            1,
        )
    })
    .unwrap();
    let event = s.log.as_ref().unwrap().events[0].clone();
    assert!(s.current(&event, &snapshot));
    snapshot.key_ids.clear();
    assert!(!s.current(&event, &snapshot));
    snapshot.key_ids.push(k.clone());
    s.load(&account, &other);
    assert_eq!(s.log.as_ref().unwrap().version, 2);
    snapshot.policy_id.clone_from(&other);
    assert!(!s.current(&event, &snapshot));
    s.change(|l| {
        l.push(
            Check::Address {
                branch: 1,
                index: 10,
                device: true,
            },
            2,
        )
    })
    .unwrap();
    s.load(&account, &policy);
    assert_eq!(s.log.as_ref().unwrap().version, 3);
    snapshot.policy_id = policy.clone();
    assert!(!s.current(&event, &snapshot));
    s.change(|l| l.push(Check::Signer { key: k, usb: false }, 3))
        .unwrap();
    let log = s.log.as_ref().unwrap();
    assert_eq!(log.version, 3);
    assert_eq!(log.events.len(), 5);
    assert_eq!(log.events[1].check, Check::Changed { previous: policy });
    assert!(s.current(&log.events[4], &snapshot));
    assert!(!s.current(&event, &snapshot));
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn exports_are_opt_in_metadata_is_local_and_clear_requires_confirmation() {
    let mut a = crate::app::tests::quiet_app();
    a.route = crate::app::Route("/connections/w".into());
    a.wallets.detail.wallet = "w".into();
    a.wallets.detail.generation = a.book_generation;
    a.locked = false;
    a.prefs.privacy = crate::app::Privacy::Normal;
    signers::scene_manage(&mut a, false);
    let dir = fixture(&mut a);
    let path = dir.join("c".repeat(64));
    export(&mut a, Format::Bsms, Channel::File);
    assert!(!path.exists());
    let meta = Metadata {
        device: 2,
        role: 1,
        label: 3,
    };
    let before = a.sent.len();
    assert!(save_metadata(&mut a, "aa0000bb", meta));
    assert_eq!(metadata(&a, "aa0000bb"), Some(meta));
    assert_eq!(a.sent.len(), before);
    a.wallets
        .detail
        .local
        .change(|log| log.exports = true)
        .unwrap();
    export(&mut a, Format::Bsms, Channel::File);
    export(&mut a, Format::Core, Channel::ClipboardRequested);
    a.locked = true;
    export(&mut a, Format::Diy, Channel::Qr);
    a.locked = false;
    let stored = Log::read(&path, &"c".repeat(64)).unwrap().unwrap();
    assert_eq!(stored.events.len(), 2);
    assert_eq!(
        stored.events[0].check,
        Check::Export {
            format: Format::Bsms,
            channel: Channel::File
        }
    );
    let raw = std::fs::read_to_string(&path).unwrap();
    for field in [
        "path",
        "file_name",
        "descriptor",
        "aa0000bb",
        "Finance",
        "address",
        "signature",
        "xpub",
    ] {
        assert!(!raw.contains(field));
    }
    clear(&mut a);
    assert!(path.exists());
    clear(&mut a);
    assert!(!path.exists());
    export(&mut a, Format::Core, Channel::Qr);
    assert!(!path.exists());
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn invalid_or_concurrently_modified_history_is_never_overwritten() {
    let dir = file::temp_dir("local-conflict");
    let account = "5".repeat(64);
    let p = dir.join(&account);
    let mut state = State {
        fixture: Some(dir.clone()),
        ..State::default()
    };
    state.load(&account, &"6".repeat(64));
    let other = Log::new(&account, &"7".repeat(64));
    file::write(&p, &serde_json::to_value(&other).unwrap()).unwrap();
    assert!(state.change(|l| l.exports = true).is_err());
    assert_eq!(Log::read(&p, &account), Ok(Some(other)));
    std::fs::write(&p, "broken").unwrap();
    state.load(&account, &"6".repeat(64));
    assert!(state.change(|l| l.exports = true).is_err());
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "broken");
    std::fs::remove_dir_all(dir).unwrap();
}
