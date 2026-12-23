use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
#[cfg(feature = "kz174")]
use kassiber_verify::verify;
use kassiber_verify::{export::ExportCheck, VERIFY_LINK};

fn add(check: &mut ExportCheck, path: &str, data: &[u8]) {
    check.update(data);
    check.end_file(path).unwrap();
}

#[cfg(feature = "kz174")]
#[test]
fn transport_is_exact_and_preserves_raw_proofs() {
    let key = base64::engine::general_purpose::STANDARD
        .decode(include_str!("data/test-key.txt").trim())
        .unwrap();
    let bare = include_str!("data/example.txt").trim();
    let link = format!("{VERIFY_LINK}{bare}");
    assert_eq!(
        verify(&key, bare).unwrap().claim(),
        verify(&key, &link).unwrap().claim()
    );
    for wrong in [
        "https://example.com/verify/#",
        "https://kassiber.app/verify/?code=",
        "http://kassiber.app/verify/#",
        "https://kassiber.app/verify/#https://kassiber.app/verify/#",
    ] {
        assert!(verify(&key, &format!("{wrong}{bare}")).is_err());
    }
}

#[test]
fn arbitrary_formats_countries_and_byte_changes() {
    for country in [
        "generic", "none", "at", "de", "ch", "us", "gb", "es", "ie", "jp", "au", "nz", "in", "za",
        "fr",
    ] {
        for kind in ["pdf", "csv", "xlsx", "zip", "json", "unrecognized-format"] {
            let labels = format!("{country}|{kind}|1.0.0-alpha.6|2c9dafe");
            let mut issuer = ExportCheck::create(false, &[4; 16], &labels).unwrap();
            issuer.update(&[0, 255]);
            add(&mut issuer, "", b"data");
            let code = issuer.finish().unwrap();
            let url = format!("{VERIFY_LINK}{code}");
            let mut compare = ExportCheck::parse(&url).unwrap();
            assert_eq!(compare.labels(), labels);
            assert!(!compare.folder());
            add(&mut compare, "", b"\x00\xffdata");
            assert_eq!(compare.finish().unwrap(), code);
            let mut wrong = ExportCheck::parse(&code).unwrap();
            add(&mut wrong, "", b"\x00\xffData");
            assert!(wrong.finish().is_err());
        }
    }
}

#[test]
fn folder_binds_paths_and_all_files_but_not_order() {
    let mut issuer = ExportCheck::create(true, &[8; 16], "|||").unwrap();
    add(&mut issuer, "nested/Ä.csv", b"1,2");
    add(&mut issuer, "a", b"");
    let code = issuer.finish().unwrap();
    let mut checked = ExportCheck::parse(&code).unwrap();
    add(&mut checked, "a", b"");
    add(&mut checked, "nested/Ä.csv", b"1,2");
    assert_eq!(checked.finish().unwrap(), code);
    for path in [None, Some("other/Ä.csv")] {
        let mut changed = ExportCheck::parse(&code).unwrap();
        add(&mut changed, "a", b"");
        if let Some(name) = path {
            add(&mut changed, name, b"1,2");
        }
        assert!(changed.finish().is_err());
    }
    let mut check = ExportCheck::parse(&code).unwrap();
    for path in ["", "/tmp/file", "../file", "a//b", "a/./b", "a\\b"] {
        assert!(check.end_file(path).is_err());
    }
    add(&mut check, "a", b"");
    assert!(check.end_file("a").is_err());
}

#[test]
fn labels_and_nonce_bound_to_file_and_no_silent_downgrade() {
    let issue = |salt: u8| {
        let mut check = ExportCheck::create(false, &[salt; 16], "de|income||").unwrap();
        add(&mut check, "", b"document");
        check.finish().unwrap()
    };
    let code = issue(8);
    assert_ne!(code, issue(7));
    let mut data = B64.decode(code.strip_prefix("KFILE1.").unwrap()).unwrap();
    data[17] = b'b';
    let mut changed = ExportCheck::parse(&format!("KFILE1.{}", B64.encode(data))).unwrap();
    add(&mut changed, "", b"document");
    assert!(changed.finish().is_err());
    #[cfg(feature = "kz174")]
    assert!(verify(&[], &code).is_err());
    assert!(ExportCheck::parse(include_str!("data/example.txt").trim()).is_err());
    for invalid in [
        "||",
        "||1.2|junk",
        "abc|x||",
        "at|x|1.0.0|1234567|",
        "|<script>||",
    ] {
        assert!(ExportCheck::create(false, &[0; 16], invalid).is_err());
    }
    assert!(ExportCheck::parse(&code).unwrap().finish().is_err());
}
