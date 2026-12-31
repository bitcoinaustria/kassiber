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
fn signatures_for_unrelated_wallets_do_not_pass_unnoticed() {
    let story = Story::new();
    let held = story.held("at").unwrap();
    let day = "2026-12-25";
    let message = held.message(day).unwrap();
    let signatures = BTreeMap::from([
        ("w0".into(), story.devices[0].sign(&message)),
        ("w1".into(), story.devices[1].sign(&message)),
        ("retired".into(), "unrelated".into()),
    ]);
    assert_eq!(
        held.signed(day, &signatures).err().unwrap().code,
        "proof_signature_invalid"
    );
}

#[test]
fn both_origins_of_a_join_must_be_signed_even_when_the_deposit_wallet_signed() {
    let story = Story::new();
    let conn = story.book("at");
    let plan = story.plan();
    let review = history(&conn, "p", &plan).unwrap().unwrap();
    assert_eq!(review.wallets.len(), 2);
    assert!(review.wallets[0].first && review.wallets[0].last);
    assert!(review.wallets[1].first && !review.wallets[1].last);
    let day = "2026-12-29";
    let message = review.message(day).unwrap();
    let mut signatures = BTreeMap::new();
    for (n, device) in story.devices.iter().enumerate() {
        signatures.insert(format!("w{n}"), device.sign(&message));
        let proof = review.check(Some(day), &signatures).unwrap();
        let (ask, _) = server(&story.txs, true, FIRST);
        let ask = RefCell::new(Some(ask));
        let evidence = collect(plan.clone(), Some(&proof), &|_| {
            Ok(ask.borrow_mut().take().unwrap())
        })
        .unwrap()
        .wallet_evidence
        .unwrap();
        assert!(evidence.signed && !evidence.unmatched);
        assert_eq!(evidence.derived_only, n == 0);
        assert_eq!(evidence.endpoints_signed, n == 1);
    }
}

/// Legacy receipt, retired device, retired nested multisig, current 2-of-3
/// vault. Test devices sign outside the watch-only book.
#[test]
fn wallet_history_keeps_the_endpoints_and_requires_a_real_quorum() {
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
        entry.time = Some(FIRST + n as u32);
    }
    assert!(held(&conn, "p", &plan).unwrap().is_none());
    let review = history(&conn, "p", &plan).unwrap().unwrap();
    assert_eq!(review.wallets.len(), 4);
    assert!(review.wallets[0].first && !review.wallets[0].last);
    assert_eq!(review.wallets[0].keys[0].path.as_deref(), Some("m/0/0"));
    assert!(!review.wallets[1].first && !review.wallets[1].last);
    let retired = &review.wallets[2];
    assert!(!retired.first && !retired.last);
    assert_eq!((retired.required, retired.keys.len()), (2, 3));
    let multi = &review.wallets[3];
    assert!(multi.last && !multi.first);
    assert_eq!((multi.required, multi.keys.len()), (2, 3));
    assert!(!review.unknown && !review.stated);
    let day = "2026-12-29";
    let message = review.message(day).unwrap();
    let signer_id = |wallet: &SigningGroup, device: &Device| {
        let target =
            bitcoin::Address::from_script(&device.script(0, 0), bitcoin::Network::Signet).unwrap();
        let n = wallet
            .keys
            .iter()
            .position(|key| key.address == target.to_string())
            .unwrap();
        wallet.id(n)
    };
    let key_id = |device: &Device| signer_id(multi, device);
    let collect_for = |signatures: &BTreeMap<String, String>| {
        let on = (!signatures.is_empty()).then_some(day);
        let proof = review.check(on, signatures)?;
        let (ask, _) = server(&txs, true, FIRST);
        let ask = RefCell::new(Some(ask));
        collect(plan.clone(), Some(&proof), &|_| {
            Ok(ask.borrow_mut().take().unwrap())
        })
        .map(|e| e.wallet_evidence.unwrap())
    };
    let mut signatures = BTreeMap::new();
    let unsigned = collect_for(&signatures).unwrap();
    assert!(unsigned.derived_only && !unsigned.signed && !unsigned.endpoints_signed);
    signatures.insert(key_id(&devices[5]), devices[5].sign(&message));
    let partial = collect_for(&signatures).unwrap();
    assert!(partial.partial_multisig && !partial.signed && !partial.endpoints_signed);
    signatures.insert("w0".into(), devices[0].sign(&message));
    assert!(!collect_for(&signatures).unwrap().endpoints_signed);
    signatures.insert(key_id(&devices[6]), devices[5].sign(&message));
    assert_eq!(
        collect_for(&signatures).unwrap_err().code,
        "proof_signature_invalid"
    );
    signatures.insert(key_id(&devices[6]), devices[6].sign(&message));
    let both = collect_for(&signatures).unwrap();
    assert!(both.endpoints_signed && both.signed && both.derived_only && !both.partial_multisig);
    assert!(!both.unmatched);
    assert_eq!(
        review
            .check(Some("2026-12-28"), &signatures)
            .err()
            .unwrap()
            .code,
        "proof_signature_invalid"
    );
    signatures.insert("extra".into(), devices[7].sign(&message));
    assert_eq!(
        collect_for(&signatures).unwrap_err().code,
        "proof_signature_invalid"
    );
    signatures.remove("extra");
    signatures.insert(key_id(&devices[7]), "broken".into());
    assert_eq!(
        collect_for(&signatures).unwrap_err().code,
        "proof_signature_invalid"
    );
    signatures.remove(&key_id(&devices[7]));

    // One retired cosigner can add evidence without becoming a quorum.
    let old_key = signer_id(retired, &devices[2]);
    signatures.insert(old_key.clone(), devices[2].sign(&message));
    let more = collect_for(&signatures).unwrap();
    assert!(more.endpoints_signed && more.partial_multisig && more.derived_only);
    signatures.remove(&old_key);

    // Missing the retired vault descriptor leaves an explicit gap. The
    // other retired device still matches, and the signatures still verify.
    conn.execute("DELETE FROM wallets WHERE id='w2'", [])
        .unwrap();
    let less = history(&conn, "p", &plan).unwrap().unwrap();
    assert!(less.unknown);
    let proof = less.check(Some(day), &signatures).unwrap();
    let (ask, _) = server(&txs, true, FIRST);
    let ask = RefCell::new(Some(ask));
    let evidence = collect(plan, Some(&proof), &|_| {
        Ok(ask.borrow_mut().take().unwrap())
    })
    .unwrap();
    let less = evidence.wallet_evidence.unwrap();
    assert!(less.signed && less.unmatched && !less.endpoints_signed && less.derived_only);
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
    let holding = WalletProof::Held(holding);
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
