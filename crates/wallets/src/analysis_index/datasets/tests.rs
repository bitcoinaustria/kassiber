use super::*;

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
