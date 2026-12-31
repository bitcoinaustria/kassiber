//! The VM must derive the scripts and check every signature for itself.
//! Fixtures use rust-bitcoin, independently of the guest's script builder.
use super::*;
use kassiber_verify::{
    chain::{continuity, History, HistoryKey, Policy},
    proof::{history_message, WalletEvidence},
};

fn multisig(accounts: &[Account], kind: usize) -> Vec<u8> {
    let mut keys: Vec<_> = accounts
        .iter()
        .map(|account| {
            let public = Xpub::from_priv(&account.0, &account.key((1, 7))).public_key;
            bitcoin::PublicKey::new(public)
        })
        .collect();
    keys.sort_by_key(|key| key.to_bytes());
    let mut builder = ScriptBuf::builder().push_int(2);
    for key in &keys {
        builder = builder.push_key(key);
    }
    let script = builder
        .push_int(3)
        .push_opcode(bitcoin::opcodes::all::OP_CHECKMULTISIG)
        .into_script();
    match kind {
        0 => script.to_p2sh(),
        1 => script.to_p2wsh().to_p2sh(),
        _ => script.to_p2wsh(),
    }
    .into_bytes()
}

/// A P2PKH receipt, an unsigned retired wallet, then a 2-of-3 wallet.
fn route(kind: usize, signed: usize) -> (Vec<Step>, Statement, History) {
    build_route(kind, signed, None)
}

fn build_route(
    kind: usize,
    signed: usize,
    retired_signers: Option<usize>,
) -> (Vec<Step>, Statement, History) {
    let accounts = [5, 6, 9, 7, 8, 10, 11, 12].map(Account::new);
    let mut scripts = vec![
        accounts[0].script((0, 3), 2),
        accounts[1].script((1, 1), kind % 2),
        multisig(&accounts[2..5], kind),
    ];
    if retired_signers.is_some() {
        scripts.insert(2, multisig(&accounts[5..], 1));
    }
    let mut prev = filler("outside", 9);
    let mut raws = Vec::new();
    for (n, script) in scripts.iter().chain([&vec![81]]).enumerate() {
        let tx = transaction(&[(prev, 0)], &[(1000 - n as u64, script.clone())]);
        prev = double_sha(&tx);
        raws.push(tx);
    }
    let world = World::new(&raws);
    let mut path = steps(&raws, &world);
    path[1].origin = false;
    let deposit = hex(&prev);
    let day = "2026-12-29";
    let message = history_message("regtest", &deposit, 0, day).unwrap();
    let key = |n: usize, include: bool| {
        let key = accounts[n].sign((0, 0), &message);
        HistoryKey {
            point: key.point,
            code: key.code,
            signature: include.then_some(key.signature),
        }
    };
    let mut history = History {
        policies: vec![
            Policy {
                required: 1,
                keys: vec![key(0, signed > 0)],
            },
            Policy {
                required: 1,
                keys: vec![key(1, false)],
            },
            Policy {
                required: 2,
                keys: (0..3).map(|i| key(2 + i, i < signed)).collect(),
            },
        ],
        scripts: scripts
            .into_iter()
            .zip([(0, 0, 3), (1, 1, 1), (2, 1, 7), (3, 1, 7)])
            .collect(),
    };
    if let Some(count) = retired_signers {
        history.policies.insert(
            2,
            Policy {
                required: 2,
                keys: (0..3).map(|i| key(5 + i, i < count)).collect(),
            },
        );
    }
    let statement = Statement::Continuity {
        code: "KFILE1.example".into(),
        chain: world.chain(),
        deposit,
        vout: 0,
        on: (signed > 0 || retired_signers.unwrap_or_default() > 0).then(|| day.into()),
    };
    (path, statement, history)
}

fn run(vm: &Loaded, path: Vec<Step>, statement: &Statement, history: &History) -> WalletEvidence {
    let (private, expected) = continuity(path, history).unwrap();
    let run = vm.run(&statement.input().unwrap(), &private).unwrap();
    let proof = Proof {
        statement: statement.clone(),
        program: vec![],
        programs: kassiber_verify::proof::PROGRAMS.into(),
        signature: vec![],
        output: run.device.outputs,
        proof: vec![],
    };
    let result = proof.result().unwrap();
    assert_eq!(result["wallet_evidence"], serde_json::json!(expected));
    expected
}

#[test]
fn the_signature_finding_covers_every_deposit_input() {
    let Some(vm) = loaded("funds") else { return };
    let accounts = [Account::new(1), Account::new(2)];
    let scripts = [accounts[0].script((0, 3), 2), accounts[1].script((1, 4), 0)];
    let first = transaction(&[(filler("outside", 0), 0)], &[(100, scripts[0].clone())]);
    let second = transaction(&[(filler("outside", 1), 0)], &[(200, scripts[1].clone())]);
    let inputs = [(double_sha(&first), 0), (double_sha(&second), 0)];
    for open in [false, true] {
        let mut spent = inputs.to_vec();
        if open {
            spent.push((filler("unknown", 2), 1));
        }
        let deposit = transaction(&spent, &[(295, vec![81])]);
        let id = hex(&double_sha(&deposit));
        let raw = [first.clone(), second.clone(), deposit];
        let world = World::new(&raw);
        let day = "2026-12-29";
        let message = history_message("regtest", &id, 0, day).unwrap();
        let statement = Statement::Continuity {
            code: "KFILE1.example".into(),
            chain: world.chain(),
            deposit: id,
            vout: 0,
            on: Some(day.into()),
        };
        for missing in [Some(0), Some(1), None] {
            let history = History {
                policies: accounts
                    .iter()
                    .enumerate()
                    .map(|(n, account)| {
                        let key = account.sign((0, 0), &message);
                        Policy {
                            required: 1,
                            keys: vec![HistoryKey {
                                point: key.point,
                                code: key.code,
                                signature: (missing != Some(n)).then_some(key.signature),
                            }],
                        }
                    })
                    .collect(),
                scripts: scripts
                    .clone()
                    .into_iter()
                    .zip([(0, 0, 3), (1, 1, 4)])
                    .collect(),
            };
            let mut path = steps(&raw, &world);
            // The order of origins cannot influence which signatures count.
            path.swap(0, 1);
            let evidence = run(&vm, path, &statement, &history);
            assert!(evidence.signed && !evidence.unmatched);
            assert_eq!(evidence.derived_only, missing.is_some());
            assert_eq!(evidence.endpoints_signed, missing.is_none() && !open);
        }
    }
}

#[test]
fn a_retired_multisig_is_never_an_extra_endpoint() {
    let Some(vm) = loaded("funds") else { return };
    for retired in 0..=2 {
        let (path, statement, history) = build_route(2, 2, Some(retired));
        let result = run(&vm, path, &statement, &history);
        assert!(result.endpoints_signed && result.signed && result.derived_only);
        assert_eq!(result.partial_multisig, retired == 1);
        assert!(!result.unmatched);
    }
    // Completing that older quorum cannot replace the current one.
    let (path, statement, history) = build_route(2, 1, Some(2));
    let result = run(&vm, path, &statement, &history);
    assert!(result.partial_multisig && result.signed && !result.endpoints_signed);
}

#[test]
fn a_retired_key_and_a_partial_quorum_keep_distinct_evidence() {
    let Some(vm) = loaded("funds") else { return };
    for kind in 0..3 {
        for signed in 0..=2 {
            let (path, statement, history) = route(kind, signed);
            let result = run(&vm, path, &statement, &history);
            assert!(result.derived_only && !result.unmatched);
            assert_eq!(result.signed, signed > 0);
            assert_eq!(result.partial_multisig, signed == 1);
            assert_eq!(result.endpoints_signed, signed == 2);
        }
    }

    let (mut path, statement, history) = route(2, 2);
    let first = double_sha(&path[0].raw);
    path[2].stated.push(first);
    let stated = run(&vm, path, &statement, &history);
    assert!(stated.signed && !stated.endpoints_signed);
    let (path, statement, mut history) = route(2, 2);
    history.policies.remove(1);
    history.scripts.retain(|_, (n, ..)| *n != 1);
    history
        .scripts
        .values_mut()
        .for_each(|(n, ..)| *n = (*n).min(1));
    let missing = run(&vm, path, &statement, &history);
    assert!(missing.signed && missing.unmatched && !missing.endpoints_signed);
}

#[test]
fn the_wallet_history_guest_checks_the_exact_script_keys_and_message() {
    let Some(vm) = loaded("funds") else { return };
    let reject = |change: fn(&mut History)| {
        let (path, statement, mut history) = route(2, 2);
        change(&mut history);
        refuses(&vm, &statement, &continuity(path, &history).unwrap().0);
    };
    reject(|h| h.policies[2].required = 1);
    reject(|h| h.policies[2].keys[1] = h.policies[2].keys[0].clone());
    reject(|h| h.policies[2].keys[2].code[1] ^= 1);
    reject(|h| h.policies[2].keys[0].signature.as_mut().unwrap()[0] ^= 1);
    reject(|h| h.policies[1].keys[0].code[0] ^= 1);
    reject(|h| h.scripts.values_mut().for_each(|(_, _, i)| *i += 1));
    let (path, mut statement, history) = route(2, 2);
    let private = continuity(path, &history).unwrap().0;
    if let Statement::Continuity { on, .. } = &mut statement {
        *on = Some("2026-12-28".into());
    }
    refuses(&vm, &statement, &private);
    let Statement::Continuity {
        code,
        chain,
        deposit,
        vout,
        ..
    } = statement
    else {
        unreachable!()
    };
    let strict = Statement::Funds {
        code,
        chain,
        deposit,
        vout,
        signed: Some(Signed {
            on: "2026-12-29".into(),
            before: Some("2021-03-01".into()),
        }),
    };
    refuses(&vm, &strict, &private);
}

#[test]
fn masked_wallet_history_verifies_without_the_retired_key() {
    let Some(vm) = loaded("funds") else { return };
    let folder = tempfile::tempdir().unwrap();
    for (name, bytes) in TABLES {
        std::fs::write(folder.path().join(name), bytes).unwrap();
    }
    let tables = Schedules::open(folder.path()).unwrap();
    // Both endpoints can meet their policies even with one unsigned
    // account and only one of the retired vault's two required signatures.
    let (path, statement, history) = build_route(2, 2, Some(1));
    let previous: Vec<_> = path
        .iter()
        .take(path.len() - 1)
        .map(|step| double_sha(&step.raw))
        .collect();
    let (private, expected) = continuity(path, &history).unwrap();
    let made = vm
        .prove(&tables, &statement.input().unwrap(), &private)
        .unwrap();
    let proof = Proof {
        statement,
        program: elf("funds").to_vec(),
        programs: kassiber_proof::describe().unwrap(),
        signature: kassiber_verify::proof::SIGNATURE.to_vec(),
        output: made.output,
        proof: made.proof,
    };
    let bytes = proof.to_bytes().unwrap();
    println!(
        "Wallet history: {:?} steps, {} bytes",
        made.steps,
        bytes.len()
    );
    for secret in previous.iter().chain(
        history
            .policies
            .iter()
            .flat_map(|p| p.keys.iter().map(|k| &k.code)),
    ) {
        assert!(!bytes.windows(32).any(|part| part == secret));
    }
    let mut received = Proof::parse(&bytes).unwrap();
    let check = |proof: &Proof| {
        proof.verify(|_, _, input, output, proof| tables.check(&vm, input, output, proof))
    };
    let claims = check(&received).unwrap();
    assert_eq!(
        claims["result"]["wallet_evidence"],
        serde_json::json!(expected)
    );
    assert!(claims["claim"].get("signed").is_none());
    assert!(expected.endpoints_signed && expected.derived_only && expected.partial_multisig);
    assert_eq!(
        claims["result"]["assessment"][1]["facts"],
        serde_json::json!(["unsigned_match", "partial_multisig"])
    );
    let last = received.output.iter_mut().rfind(|b| **b != 0).unwrap();
    *last ^= 2;
    assert!(check(&received).is_err());
}
