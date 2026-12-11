use super::*;

#[test]
fn datasets_match_python_captured_rows_byte_exact() {
    let vectors =
        kassiber_pytext::loads(include_str!("../../../tests/data/analysis_datasets.json")).unwrap();
    let cases = list(field(&vectors, "cases"));
    assert!(cases.len() > 100);
    let snapshots = field(&vectors, "snapshots");
    let before = snapshots.clone();
    for case in cases {
        let actual = evaluate_fixture(case, snapshots);
        let canonical = |v: &Value| dumps(v, &Options::new().sort_keys(true).compact()).unwrap();
        assert_eq!(
            canonical(&actual),
            canonical(field(case, "expected")),
            "{}",
            text(case, "name")
        );
    }
    assert_eq!(*snapshots, before);
}

/// Chain analysis does not take testnet4 yet: an attribution manifest or
/// subject on testnet4 is refused at intake, never read as testnet3.
#[test]
fn datasets_refuse_testnet4_attributions() {
    let txid = s("ab".repeat(32));
    let refused = canonical_subject(&s("bitcoin"), &s("testnet4"), &txid).unwrap_err();
    assert_eq!(refused.code, "validation");
    assert_eq!(refused.message, "Unsupported attribution network");
    assert!(canonical_subject(&s("bitcoin"), &s("test"), &txid).is_ok());
    assert!(canonical_subject(&s("liquid"), &s("testnet4"), &txid).is_err());
}
