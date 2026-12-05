//! Testnet4 is its own Bitcoin network: it normalizes to `testnet4`, derives
//! the same test-family addresses, syncs against its own genesis, and is never
//! interchangeable with `test` (testnet3).
use crate::{bdk_state, descriptors, scan};
use bitcoin::{constants::genesis_block, Network};
use serde_json::json;

const DESCRIPTOR: &str = "wpkh(tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92/0/*)";

#[test]
fn testnet4_normalizes_to_itself_and_testnet_stays_testnet3() {
    assert_eq!(
        descriptors::normalize_network("bitcoin", "testnet4")
            .ok()
            .unwrap(),
        "testnet4"
    );
    assert_eq!(
        descriptors::normalize_network("bitcoin", " TESTNET4 ")
            .ok()
            .unwrap(),
        "testnet4"
    );
    for testnet3 in ["test", "testnet"] {
        assert_eq!(
            descriptors::normalize_network("bitcoin", testnet3)
                .ok()
                .unwrap(),
            "test"
        );
    }
    // Liquid has no testnet4.
    assert!(descriptors::normalize_network("liquid", "testnet4").is_err());
    assert_eq!(bdk_state::network("testnet4").unwrap(), Network::Testnet4);
    assert_eq!(bdk_state::network("test").unwrap(), Network::Testnet);
}

#[test]
fn a_testnet4_descriptor_derives_the_test_family_addresses() {
    let plan = |network: &str| {
        descriptors::load(&json!({"descriptor": DESCRIPTOR, "network": network}))
            .ok()
            .unwrap()
            .unwrap()
    };
    let testnet4 = plan("testnet4");
    assert_eq!(testnet4.network, "testnet4");
    let addresses = |plan: &descriptors::Plan| {
        plan.derive(Some(0), 0, 3)
            .ok()
            .unwrap()
            .into_iter()
            .map(|row| row["address"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let derived = addresses(&testnet4);
    assert!(derived.iter().all(|a| a.starts_with("tb1")), "{derived:?}");
    // The prefixes are the same as testnet3's: an address alone cannot tell
    // the two networks apart.
    assert_eq!(derived, addresses(&plan("test")));
    // A mainnet key still cannot be a testnet4 wallet.
    let mainnet = "wpkh(xpub6CFtfy4QXsEUW5CtgE7mZe1Lvs15Yw7ctjdyaDRy89JdhtyM1wFf8uY2BdyJ3JmAFfrHdw77hEit1ebVXxB2dytGAvq9mmQJ2c83G1q8P7A/0/*)";
    let Err(descriptors::Error::App(refused)) =
        descriptors::load(&json!({"descriptor": mainnet, "network": "testnet4"}))
    else {
        panic!("a mainnet key on testnet4 is refused");
    };
    assert_eq!(
        refused.message,
        "Extended public key network does not match the configured Bitcoin network"
    );
}

/// Native Electrum sync compares the server's headers with the wallet's
/// genesis checkpoint: a testnet4 wallet starts at testnet4's genesis, not
/// testnet3's, so a testnet4 server can sync it and a testnet3 server cannot.
#[test]
fn a_testnet4_wallet_starts_at_the_testnet4_genesis() {
    let genesis = |network: &str| {
        let wallet = bdk_wallet::Wallet::create_single(DESCRIPTOR.to_owned())
            .network(bdk_state::network(network).unwrap())
            .create_wallet_no_persist()
            .unwrap();
        wallet.latest_checkpoint().hash()
    };
    let testnet4 = genesis("testnet4");
    assert_eq!(
        testnet4.to_string(),
        "00000000da84f2bafbbc53dee25a72ae507ff4914b867c565be350b0da8bf043"
    );
    assert_eq!(testnet4, genesis_block(Network::Testnet4).block_hash());
    assert_ne!(testnet4, genesis("test"));
}

#[test]
fn backend_and_wallet_must_name_the_same_test_network() {
    let backend =
        |network: &str| json!({"name": "electrum", "chain": "bitcoin", "network": network});
    scan::validate_backend_scope("bitcoin", "testnet4", &backend("testnet4"), &json!({})).unwrap();
    let refused = scan::validate_backend_scope("bitcoin", "testnet4", &backend("test"), &json!({}))
        .unwrap_err();
    assert_eq!(
        refused.message,
        "Backend 'electrum' is configured for test, but source refresh requires testnet4"
    );
    let refused = scan::validate_backend_scope("bitcoin", "test", &backend("testnet4"), &json!({}))
        .unwrap_err();
    assert_eq!(
        refused.message,
        "Backend 'electrum' is configured for testnet4, but source refresh requires test"
    );
    // `testnet` keeps meaning testnet3.
    assert!(
        scan::validate_backend_scope("bitcoin", "testnet4", &backend("testnet"), &json!({}))
            .is_err()
    );
}
