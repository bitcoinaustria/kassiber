use super::{
    tests::{mined, server},
    *,
};
use bitcoin::{
    absolute,
    bip32::{ChildNumber, DerivationPath, Xpriv, Xpub},
    secp256k1::Secp256k1,
    transaction, Amount, CompressedPublicKey, NetworkKind, OutPoint, ScriptBuf, TxIn, TxOut,
};
use kassiber_store::rusqlite::params;
use std::cell::RefCell;

/// A single-key wallet whose private key the test has, as a device would.
struct Device(Xpriv);

impl Device {
    fn new(seed: u8) -> Self {
        let master = Xpriv::new_master(NetworkKind::Test, &[seed; 32]).unwrap();
        let path: DerivationPath = "m/84'/1'/0'".parse().unwrap();
        Self(master.derive_priv(&Secp256k1::new(), &path).unwrap())
    }

    fn descriptor(&self, branch: u32) -> String {
        let key = Xpub::from_priv(&Secp256k1::new(), &self.0);
        format!("wpkh([aabbccdd/84'/1'/0']{key}/{branch}/*)")
    }

    fn at(&self, branch: u32, index: u32) -> Xpriv {
        let steps = [branch, index].map(|i| ChildNumber::from_normal_idx(i).unwrap());
        self.0.derive_priv(&Secp256k1::new(), &steps).unwrap()
    }

    fn script(&self, branch: u32, index: u32) -> ScriptBuf {
        let key = Xpub::from_priv(&Secp256k1::new(), &self.at(branch, index));
        ScriptBuf::new_p2wpkh(&CompressedPublicKey(key.public_key).wpubkey_hash())
    }
}

fn pay(from: &[&Transaction], to: &[(u64, ScriptBuf)]) -> Transaction {
    Transaction {
        version: transaction::Version::TWO,
        lock_time: absolute::LockTime::ZERO,
        input: from
            .iter()
            .map(|tx| TxIn {
                previous_output: OutPoint::new(tx.compute_txid(), 0),
                ..Default::default()
            })
            .collect(),
        output: to
            .iter()
            .map(|(sats, script_pubkey)| TxOut {
                value: Amount::from_sat(*sats),
                script_pubkey: script_pubkey.clone(),
            })
            .collect(),
    }
}

/// A book of `country` with the wallets of `devices`, named w0, w1 and so on.
fn book(country: &str, devices: &[&Device]) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    let schema: Value =
        serde_json::from_str(include_str!("../../../store/fixtures/creation.json")).unwrap();
    for sql in schema["statements"].as_array().unwrap() {
        conn.execute_batch(sql.as_str().unwrap()).unwrap();
    }
    conn.execute_batch(
        "INSERT INTO workspaces(id,label,created_at) VALUES('ws','Workspace','2026');
         INSERT INTO profiles(id,workspace_id,label,created_at) VALUES('p','ws','Book','2026');
         INSERT INTO accounts(id,workspace_id,profile_id,code,label,account_type,created_at)
         VALUES('a','ws','p','treasury','Treasury','asset','2026');
         INSERT INTO book_network_bindings(profile_id,environment_id,environment,domains_json,
                                           acknowledgements_json,inventory_digest,created_at)
         VALUES('p','network','signet','{}','{}','test','2026')",
    )
    .unwrap();
    conn.execute("UPDATE profiles SET tax_country=?1", params![country])
        .unwrap();
    for (n, device) in devices.iter().enumerate() {
        let config = json!({"descriptor": device.descriptor(0),
            "change_descriptor": device.descriptor(1), "network": "signet", "chain": "bitcoin"});
        conn.execute(
            "INSERT INTO wallets VALUES(?1,'ws','p','a',?2,'descriptor',?3,'2026')",
            params![format!("w{n}"), format!("Wallet {n}"), config.to_string()],
        )
        .unwrap();
    }
    conn
}

/// 1 January 2021, the first block of the made-up history.
const FIRST: u32 = 1_609_459_200;
/// Two coins from others, the second into another wallet, joined and
/// deposited years later.
struct Story {
    devices: [Device; 2],
    txs: Vec<Transaction>,
}

impl Story {
    fn new() -> Self {
        let devices = [Device::new(1), Device::new(2)];
        let first = pay(&[&mined(1)], &[(70, devices[0].script(0, 3))]);
        let second = pay(&[&mined(2)], &[(30, devices[1].script(0, 0))]);
        let joined = pay(&[&first, &second], &[(95, devices[0].script(1, 7))]);
        let deposit = pay(&[&joined], &[(90, ScriptBuf::from_bytes(vec![0x51]))]);
        Self {
            devices,
            txs: vec![first, second, joined, deposit],
        }
    }

    fn book(&self, country: &str) -> Connection {
        book(country, &[&self.devices[0], &self.devices[1]])
    }

    fn plan(&self) -> Plan {
        let mut plan = super::tests::planned(&self.txs.iter().collect::<Vec<_>>(), &[]);
        for tx in &self.txs {
            let entry = plan.known.get_mut(&tx.compute_txid()).unwrap();
            entry.raw = Some(tx.clone());
        }
        for tx in &self.txs[..2] {
            let entry = plan.known.get_mut(&tx.compute_txid()).unwrap();
            (entry.paid, entry.payer) = (false, None);
        }
        plan
    }
}

#[test]
fn matches_cover_both_origins_and_change_without_implying_control() {
    let story = Story::new();
    let conn = story.book("at");
    let plan = story.plan();
    let review = history(&conn, "p", &plan).unwrap().unwrap();
    assert_eq!(review.history.policies.len(), 2);
    assert_eq!(review.history.scripts.len(), 3);
    assert!(!review.stated && !review.unknown);
    let alone = book("at", &[&story.devices[0]]);
    assert!(history(&alone, "p", &plan).unwrap().unwrap().unknown);
    let mut incomplete = plan.clone();
    incomplete.known.remove(&story.txs[1].compute_txid());
    assert!(history(&conn, "p", &incomplete).unwrap().unwrap().unknown);
    let mut incoming = plan;
    incoming.known.get_mut(&incoming.deposit).unwrap().paid = false;
    assert!(history(&conn, "p", &incoming).unwrap().is_none());
}

#[test]
fn wallet_history_matches_legacy_retired_and_multisig_descriptors() {
    let mut devices = [1, 2, 3, 4, 5, 6, 7, 8].map(Device::new);
    // The old wallet gave the master fingerprint without an account path.
    devices[0] = Device(Xpriv::new_master(NetworkKind::Test, &[1; 32]).unwrap());
    let conn = book("ch", &[&devices[0], &devices[1], &devices[2], &devices[5]]);
    let descriptor = |n: usize, branch: u32| {
        let account = |i: usize| Xpub::from_priv(&Secp256k1::new(), &devices[i].0);
        match n {
            0 => format!(
                "pkh([{}]{}/{branch}/*)",
                account(0).fingerprint(),
                account(0)
            ),
            1 => devices[1].descriptor(branch),
            2 => format!(
                "sh(wsh(sortedmulti(2,{}/{branch}/*,{}/{branch}/*,{}/{branch}/*)))",
                account(2),
                account(3),
                account(4)
            ),
            _ => format!(
                "wsh(sortedmulti(2,{}/{branch}/*,{}/{branch}/*,{}/{branch}/*))",
                account(5),
                account(6),
                account(7)
            ),
        }
    };
    for n in 0..4 {
        let config = json!({"descriptor":descriptor(n,0), "change_descriptor":descriptor(n,1),
            "chain":"bitcoin","network":"signet","deprecated":n==1 || n==2});
        conn.execute(
            "UPDATE wallets SET config_json=?1 WHERE id=?2",
            params![config.to_string(), format!("w{n}")],
        )
        .unwrap();
    }
    let script = |n: usize| {
        descriptor(n, 0)
            .parse::<miniscript::Descriptor<miniscript::DescriptorPublicKey>>()
            .unwrap()
            .derived_descriptor(&Secp256k1::verification_only(), 4)
            .unwrap()
            .script_pubkey()
    };
    let first = pay(&[&mined(1)], &[(100, script(0))]);
    let old = pay(&[&first], &[(98, script(1))]);
    let vault = pay(&[&old], &[(97, script(2))]);
    let last = pay(&[&vault], &[(96, script(3))]);
    let deposit = pay(&[&last], &[(93, ScriptBuf::from_bytes(vec![81]))]);
    let txs = [first, old, vault, last, deposit];
    let mut plan = super::tests::planned(&txs.iter().collect::<Vec<_>>(), &[]);
    for (n, tx) in txs.iter().enumerate() {
        let entry = plan.known.get_mut(&tx.compute_txid()).unwrap();
        entry.raw = Some(tx.clone());
        entry.paid = n != 0;
    }
    let review = history(&conn, "p", &plan).unwrap().unwrap();
    assert_eq!(review.history.policies.len(), 4);
    for policy in &review.history.policies[2..] {
        assert_eq!((policy.required, policy.keys.len()), (2, 3));
    }
    assert!(!review.unknown && !review.stated);
    let check = |review: &HistoryReview| {
        let (ask, _) = server(&txs, true, FIRST);
        let ask = RefCell::new(Some(ask));
        let evidence = collect(plan.clone(), Some(review), &|_| {
            Ok(ask.borrow_mut().take().unwrap())
        })
        .unwrap()
        .wallet_evidence
        .unwrap();
        assert!(evidence.derived_only && !evidence.signed && !evidence.endpoints_signed);
        assert!(!evidence.partial_multisig);
        evidence.unmatched
    };
    assert!(!check(&review));
    conn.execute("DELETE FROM wallets WHERE id='w2'", [])
        .unwrap();
    let less = history(&conn, "p", &plan).unwrap().unwrap();
    assert!(less.unknown && check(&less));
}
