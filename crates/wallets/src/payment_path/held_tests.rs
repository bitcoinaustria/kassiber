use super::{
    tests::{mined, run_with, server},
    *,
};
use bitcoin::{
    absolute,
    bip32::{ChildNumber, DerivationPath, Xpriv, Xpub},
    hashes::Hash,
    secp256k1::{Message, Secp256k1},
    sign_message::{signed_msg_hash, MessageSignature},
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

    fn sign(&self, message: &str) -> String {
        let digest = Message::from_digest(signed_msg_hash(message).to_byte_array());
        let key = self.at(0, 0).private_key;
        let signature = Secp256k1::new().sign_ecdsa_recoverable(&digest, &key);
        MessageSignature::new(signature, true).to_base64()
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
const YEAR: u32 = 365 * 86_400;

/// Two coins from others, the second into another wallet, joined and
/// deposited years later.
struct Story {
    devices: [Device; 2],
    txs: Vec<Transaction>,
    times: Vec<u32>,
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
            times: vec![FIRST, FIRST + 30 * 86_400, FIRST + YEAR, FIRST + 3 * YEAR],
        }
    }

    fn book(&self, country: &str) -> Connection {
        book(country, &[&self.devices[0], &self.devices[1]])
    }

    fn plan(&self) -> Plan {
        let mut plan = super::tests::planned(&self.txs.iter().collect::<Vec<_>>(), &[]);
        for (tx, time) in self.txs.iter().zip(&self.times) {
            let entry = plan.known.get_mut(&tx.compute_txid()).unwrap();
            entry.raw = Some(tx.clone());
            entry.time = Some(*time);
        }
        for tx in &self.txs[..2] {
            let entry = plan.known.get_mut(&tx.compute_txid()).unwrap();
            (entry.paid, entry.payer) = (false, None);
        }
        plan
    }

    fn held(&self, country: &str) -> Option<Held> {
        held(&self.book(country), "p", &self.plan()).unwrap()
    }
}

#[test]
fn both_wallets_of_a_path_are_asked_to_sign_with_their_first_address() {
    let story = Story::new();
    let held = story.held("at").unwrap();
    assert_eq!(held.before, "2021-03-01");
    let names: Vec<_> = held.signers.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(names, ["Wallet 0", "Wallet 1"]);
    for (signer, device) in held.signers.iter().zip(&story.devices) {
        let address = bitcoin::Address::from_script(&device.script(0, 0), bitcoin::Network::Signet);
        assert_eq!(signer.address, address.unwrap().to_string());
        assert_eq!(signer.path.as_deref(), Some("m/84'/1'/0'/0/0"));
    }
    let deposit = story.txs[3].compute_txid().to_string();
    assert_eq!(
        held.message("2026-12-25").unwrap(),
        format!("Kassiber Proof 2026-12-25, deposit {}", &deposit[..12])
    );
}

#[test]
fn the_day_follows_the_tax_rules_of_the_book() {
    let mut story = Story::new();
    // The deposit was on 1 January 2024.
    assert_eq!(story.held("de").unwrap().before, "2023-01-01");
    assert_eq!(story.held("generic").unwrap().before, "2023-01-01");
    // Switzerland does not tax by the time held.
    assert_eq!(story.held("ch"), None);
    // One more day, and the coins are not a year old. The last coin counts.
    story.times[1] = story.times[3] - YEAR;
    assert_eq!(story.held("de"), None);
    // Austria's day passed in all time zones, with a slow block clock.
    let limit = deadline("2021-03-01").unwrap();
    story.times[1] = limit - 1;
    assert!(story.held("at").is_some());
    story.times[1] = limit;
    assert_eq!(story.held("at"), None);
}

#[test]
fn nothing_is_offered_that_would_not_hold() {
    let story = Story::new();
    let conn = story.book("at");
    let id = |n: usize| story.txs[n].compute_txid();
    let refused = |change: &dyn Fn(&mut Plan)| {
        let mut plan = story.plan();
        change(&mut plan);
        assert_eq!(held(&conn, "p", &plan).unwrap(), None);
    };
    refused(&|plan| plan.known.get_mut(&id(1)).unwrap().time = None);
    refused(&|plan| plan.known.get_mut(&id(3)).unwrap().time = None);
    refused(&|plan| plan.known.get_mut(&id(2)).unwrap().raw = None);
    // A coin of the joining payment that the book does not know.
    refused(&|plan| drop(plan.known.remove(&id(1))));
    // The holder says a step the blockchain does not show.
    refused(&|plan| {
        drop(
            plan.paired
                .insert(id(2), BTreeSet::from([Txid::all_zeros()])),
        )
    });
    // Someone else paid the deposit.
    refused(&|plan| plan.known.get_mut(&id(3)).unwrap().paid = false);
    // One of the wallets is not in the book, or cannot sign a message.
    let alone = book("at", &[&story.devices[0]]);
    assert_eq!(held(&alone, "p", &story.plan()).unwrap(), None);
    for (from, to) in [("wpkh(", "tr("), ("wpkh(", "wsh(pk(")] {
        conn.execute(
            "UPDATE wallets SET config_json=replace(config_json,?1,?2) WHERE id='w1'",
            params![from, to],
        )
        .unwrap();
        assert_eq!(held(&conn, "p", &story.plan()).unwrap(), None);
    }
}

#[test]
fn a_signature_of_every_wallet_reaches_the_evidence() {
    let story = Story::new();
    let held = story.held("at").unwrap();
    let day = "2026-12-25";
    let message = held.message(day).unwrap();
    let mut signatures: BTreeMap<String, String> = (0..2)
        .map(|n| (format!("w{n}"), story.devices[n].sign(&message)))
        .collect();
    let holding = held.signed(day, &signatures).unwrap();
    assert_eq!(holding.signed.on, day);

    // The blocks come from the server, and their times count.
    let gather = |start: u32| {
        let (ask, _) = server(&story.txs, true, start);
        let ask = RefCell::new(Some(ask));
        collect(story.plan(), Some(&holding), &|_| {
            Ok(ask.borrow_mut().take().expect("one connection"))
        })
    };
    let evidence = gather(FIRST).unwrap();
    assert_eq!((evidence.stated, evidence.open), (0, 0));
    let (plain, _) = run_with(story.plan(), &story.txs, true);
    // Two wallets with key, chain code, steps and signature, and three coins.
    let added = 1 + 2 * (64 + 32 + 8 + 64) + 3 * 9;
    assert_eq!(evidence.private.len(), plain.unwrap().private.len() + added);
    let late = gather(deadline("2021-03-01").unwrap() - 1);
    assert_eq!(late.err().unwrap().code, "proof_input_refused");

    // Another day is another message. A missing one is named.
    let code = |day: &str, signatures: &BTreeMap<String, String>| {
        held.signed(day, signatures).err().unwrap().code
    };
    assert_eq!(code("2026-12-24", &signatures), "proof_signature_invalid");
    assert_eq!(code("Christmas", &signatures), "validation");
    signatures.insert("w1".into(), story.devices[0].sign(&message));
    assert_eq!(code(day, &signatures), "proof_signature_invalid");
    signatures.insert("w1".into(), "not base64".into());
    assert_eq!(code(day, &signatures), "proof_signature_invalid");
    signatures.remove("w1");
    assert_eq!(code(day, &signatures), "proof_signature_missing");
}
