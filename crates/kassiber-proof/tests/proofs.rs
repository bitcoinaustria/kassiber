//! Runs and proves the two programs on made-up data. That needs a build with
//! `KASSIBER_PROOF_PROGRAMS`, as in the job that rebuilds them. Without it
//! only the stored proof is checked.

use bitcoin::{
    bip32::{ChildNumber, Xpriv, Xpub},
    secp256k1::{All, Message, Secp256k1},
    CompressedPublicKey, NetworkKind, ScriptBuf,
};
use kassiber_proof::{program::Loaded, verify::Schedules, PROGRAMS, TABLES};
use kassiber_verify::{
    chain::{branch, double_sha, funds, Block, Owners, Step, Wallet, GROUP},
    proof::{hex, message, message_digest, Chain, Proof, Signed, Statement},
};
use serde_json::Value;
use sha2::{Digest, Sha256};

type Hash = [u8; 32];

#[path = "proofs/history.rs"]
mod history;

fn filler(tag: &str, n: usize) -> Hash {
    Sha256::digest(format!("{tag}/{n}")).into()
}

fn elf(name: &str) -> &'static [u8] {
    let found = PROGRAMS.into_iter().find(|(known, _)| *known == name);
    found.unwrap().1
}

fn loaded(name: &str) -> Option<Loaded> {
    let elf = elf(name);
    (!elf.is_empty()).then(|| Loaded::new(name, elf).unwrap())
}

#[test]
fn an_exports_prepared_checker_requires_the_same_name_and_program() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    let report = elf("report");
    if report.is_empty() {
        return;
    }
    let mut changed = report.to_vec();
    changed[0] ^= 1;
    for (name, code) in [("funds", report), ("report", changed.as_slice())] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_kassiber-proof"))
            .arg("check-report")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // The helper treats EOF as cancellation. Keep the pipe until it exits.
        let mut pipe = child.stdin.take().unwrap();
        for field in [name.as_bytes(), code, &[], &[], &[]] {
            pipe.write_all(&(field.len() as u32).to_le_bytes()).unwrap();
            pipe.write_all(field).unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert_eq!(output.stderr, b"kassiber-proof: wrong proof program\n");
    }
}

fn transaction(inputs: &[(Hash, u32)], outputs: &[(u64, Vec<u8>)]) -> Vec<u8> {
    let mut tx = 2u32.to_le_bytes().to_vec();
    tx.push(inputs.len() as u8);
    for (id, vout) in inputs {
        tx.extend(id);
        tx.extend(vout.to_le_bytes());
        tx.push(0);
        tx.extend(0xffff_fffdu32.to_le_bytes());
    }
    tx.push(outputs.len() as u8);
    for (sats, script) in outputs {
        tx.extend(sats.to_le_bytes());
        tx.push(script.len() as u8);
        tx.extend(script);
    }
    tx.extend(0u32.to_le_bytes());
    tx
}

/// Puts transactions into made-up blocks of a made-up chain.
struct World {
    list: Vec<u8>,
    hashes: Vec<Hash>,
    headers: Vec<Vec<u8>>,
    places: Vec<(u32, Vec<Hash>)>,
}

impl World {
    fn new(raws: &[Vec<u8>]) -> Self {
        let mut hashes: Vec<Hash> = (0..2 * GROUP).map(|n| filler("block", n)).collect();
        let (mut headers, mut places) = (Vec::new(), Vec::new());
        for (n, raw) in raws.iter().enumerate() {
            let mut leaves: Vec<Hash> = (0..9).map(|k| filler("tx", 100 * n + k)).collect();
            leaves[n % 9] = double_sha(raw);
            let (merkle, root) = branch(leaves, n % 9).unwrap();
            let mut header = 4u32.to_le_bytes().to_vec();
            header.extend(filler("parent", n));
            header.extend(root);
            header.extend((1_560_000_000 + 9_000_000 * n as u32).to_le_bytes());
            header.extend([0; 8]);
            hashes[2000 + 7 * n] = double_sha(&header);
            headers.push(header);
            places.push(((n % 9) as u32, merkle));
        }
        let list = hashes
            .chunks(GROUP)
            .flat_map(|group| branch(group.to_vec(), 0).unwrap().1)
            .collect();
        Self {
            list,
            hashes,
            headers,
            places,
        }
    }

    fn block(&self, n: usize) -> Block {
        let height = 2000 + 7 * n;
        let mut block = Block {
            header: self.headers[n].clone(),
            position: self.places[n].0,
            merkle: self.places[n].1.clone(),
            listed: None,
        };
        let group = height / GROUP * GROUP;
        block
            .list(
                height as u32,
                self.hashes[group..group + GROUP].to_vec(),
                &self.list,
            )
            .unwrap();
        block
    }

    fn chain(&self) -> Chain {
        let nodes = kassiber_verify::chain::nodes(&self.list);
        Chain {
            network: "regtest".into(),
            blocks: (nodes.len() * GROUP) as u32,
            root: hex(&branch(nodes, 0).unwrap().1),
            target: "00".repeat(32),
        }
    }
}

/// Two origins join, one step has an unexplained second input, then the
/// deposit.
fn path() -> (Vec<Vec<u8>>, Statement, World) {
    let pay = |sats, n| {
        (
            sats,
            [vec![0x51, 32], filler("script", n).to_vec()].concat(),
        )
    };
    let first = transaction(&[(filler("coin", 0), 1)], &[pay(70_000_000, 0), pay(5, 1)]);
    let second = transaction(&[(filler("coin", 1), 0)], &[pay(30_000_000, 2)]);
    let joined = transaction(
        &[(double_sha(&first), 0), (double_sha(&second), 0)],
        &[pay(99_990_000, 3)],
    );
    let mixed = transaction(
        &[(filler("coin", 2), 7), (double_sha(&joined), 0)],
        &[pay(1_000, 4), pay(99_980_000, 5)],
    );
    let deposit = transaction(&[(double_sha(&mixed), 1)], &[pay(99_970_000, 6)]);
    let raws = vec![first, second, joined, mixed, deposit];
    let world = World::new(&raws);
    let statement = Statement::Funds {
        code: "KFILE1.example".into(),
        chain: world.chain(),
        deposit: hex(&double_sha(&raws[4])),
        vout: 0,
        signed: None,
    };
    (raws, statement, world)
}

fn steps(raws: &[Vec<u8>], world: &World) -> Vec<Step> {
    raws.iter()
        .enumerate()
        .map(|(n, raw)| Step {
            raw: raw.clone(),
            origin: n < 2,
            stated: vec![],
            block: world.block(n),
        })
        .collect()
}

/// A small ledger from the engine's own fixtures.
fn ledger(name: &str) -> kassiber_tax_core::ledger::request::LedgerRequest {
    let all: Value = serde_json::from_str(include_str!(
        "../../../tax-engine/core/tests/data/ledger_fixtures.json"
    ))
    .unwrap();
    let case = all["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == name)
        .unwrap();
    serde_json::from_value(case["request"].clone()).unwrap()
}

fn refuses(program: &Loaded, statement: &Statement, private: &[u8]) {
    let refused = program.run(&statement.input().unwrap(), private);
    assert!(refused.is_err(), "a forged input ran through");
}

#[test]
fn a_payment_path_must_be_whole() {
    let Some(program) = loaded("funds") else {
        return;
    };
    let (raws, statement, world) = path();
    let input = statement.input().unwrap();
    let good = funds(steps(&raws, &world), None).unwrap();
    let run = program.run(&input, &good).unwrap();
    // Five transactions, two origins, one open input, 2019, the amount.
    let expected = postcard::to_stdvec(&(5u32, 2u32, 0u32, 1u32, 2019u32, 99_970_000u64)).unwrap();
    assert_eq!(run.device.outputs[..expected.len()], expected);

    // Every byte of evidence counts, except the free parts of a transaction.
    let changed = |change: &dyn Fn(&mut Vec<Step>)| {
        let mut path = steps(&raws, &world);
        change(&mut path);
        path
    };
    for path in [
        changed(&|p| p[0].block.header[70] ^= 1),
        changed(&|p| p[1].block.merkle[0][3] ^= 1),
        changed(&|p| p[2].block.position ^= 1),
        changed(&|p| p[2].block.listed.as_mut().unwrap().0 += 1),
        // Without a listed block a header must show work, and this has none.
        changed(&|p| p[0].block.listed = None),
        // A step without its history, and one that leads elsewhere.
        changed(&|p| drop(p.remove(2))),
        // The deposit itself must be in a block, too.
        changed(&|p| p[4].block.listed = None),
        changed(&|p| p[4].block.header[40] ^= 1),
        // Nothing counts twice.
        changed(&|p| {
            p.insert(
                0,
                Step {
                    raw: raws[1].clone(),
                    origin: true,
                    stated: vec![],
                    block: world.block(1),
                },
            )
        }),
    ] {
        if let Ok(private) = funds(path, None) {
            refuses(&program, &statement, &private);
        }
    }
    let Statement::Funds {
        code,
        chain,
        deposit,
        ..
    } = &statement
    else {
        unreachable!()
    };
    for (code, deposit, vout) in [
        (code.clone(), hex(&double_sha(&raws[3])), 0),
        (code.clone(), deposit.clone(), 1),
    ] {
        let other = Statement::Funds {
            code,
            chain: chain.clone(),
            deposit,
            vout,
            signed: None,
        };
        refuses(&program, &other, &good);
    }
    for cut in [0, 1, good.len() / 2, good.len() - 1] {
        refuses(&program, &statement, &good[..cut]);
    }
    refuses(&program, &statement, &[&good[..], &[0]].concat());
}

/// A wallet the holder no longer has: its step is missing, and a pairing in
/// the book says what followed.
#[test]
fn a_stated_link_carries_the_path_on_and_is_counted_apart() {
    let Some(program) = loaded("funds") else {
        return;
    };
    let (raws, statement, world) = path();
    let gap = |stated: &[usize]| {
        let mut path = steps(&raws, &world);
        path.remove(2);
        path[2].stated = stated.iter().map(|n| double_sha(&raws[*n])).collect();
        path
    };
    let input = statement.input().unwrap();
    let run = program
        .run(&input, &funds(gap(&[0, 1]), None).unwrap())
        .unwrap();
    let expected = postcard::to_stdvec(&(4u32, 2u32, 2u32, 0u32, 2019u32, 99_970_000u64)).unwrap();
    assert_eq!(run.device.outputs[..expected.len()], expected);
    // One origin would lead nowhere, and without a link the path ends.
    refuses(&program, &statement, &funds(gap(&[0]), None).unwrap());
    refuses(&program, &statement, &funds(gap(&[]), None).unwrap());
    // A link cannot point to something that happened later.
    let mut back = steps(&raws, &world);
    back.swap(0, 1);
    back[0].origin = true;
    back[1].origin = false;
    back[1].stated = vec![double_sha(&raws[1])];
    refuses(&program, &statement, &funds(back, None).unwrap());
}

/// An account of a wallet, with rust-bitcoin's key derivation as reference.
struct Account(Secp256k1<All>, Xpriv);

impl Account {
    fn new(seed: u8) -> Self {
        let key = Xpriv::new_master(NetworkKind::Test, &[seed; 32]).unwrap();
        Self(Secp256k1::new(), key)
    }

    fn key(&self, (branch, index): (u32, u32)) -> Xpriv {
        let steps = [branch, index].map(|i| ChildNumber::from_normal_idx(i).unwrap());
        self.1.derive_priv(&self.0, &steps).unwrap()
    }

    /// The address at `at`: native, nested or from before SegWit.
    fn script(&self, at: (u32, u32), kind: usize) -> Vec<u8> {
        let key = CompressedPublicKey(Xpub::from_priv(&self.0, &self.key(at)).public_key);
        let native = ScriptBuf::new_p2wpkh(&key.wpubkey_hash());
        let script = match kind {
            0 => native,
            1 => ScriptBuf::new_p2sh(&native.script_hash()),
            _ => ScriptBuf::new_p2pkh(&key.pubkey_hash()),
        };
        script.into_bytes()
    }

    fn sign(&self, signer: (u32, u32), message: &str) -> Wallet {
        let account = Xpub::from_priv(&self.0, &self.1);
        let digest = Message::from_digest(message_digest(message));
        let key = self.key(signer).private_key;
        Wallet {
            point: account.public_key.serialize_uncompressed()[1..]
                .try_into()
                .unwrap(),
            code: account.chain_code.to_bytes(),
            signer,
            signature: self.0.sign_ecdsa(&digest, &key).serialize_compact(),
        }
    }
}

/// Two coins from others, joined, moved on and then deposited, each at an
/// address of one of two wallets.
fn held() -> (Vec<Step>, Statement, Owners) {
    let accounts = [Account::new(1), Account::new(2)];
    let at = [(0, 0), (0, 7), (1, 3), (1, 2_147_483_647)];
    let script = |n: usize| accounts[n % 2].script(at[n], n % 3);
    let first = transaction(&[(filler("coin", 0), 1)], &[(70, script(0)), (5, vec![81])]);
    let second = transaction(&[(filler("coin", 1), 0)], &[(30, script(1))]);
    let joined = transaction(
        &[(double_sha(&first), 0), (double_sha(&second), 0)],
        &[(1, vec![81]), (90, script(2))],
    );
    let moved = transaction(&[(double_sha(&joined), 1)], &[(80, script(3))]);
    let deposit = transaction(&[(double_sha(&moved), 0)], &[(75, vec![82])]);
    let raws = [first, second, joined, moved, deposit];
    let world = World::new(&raws);
    let statement = Statement::Funds {
        code: "KFILE1.example".into(),
        chain: world.chain(),
        deposit: hex(&double_sha(&raws[4])),
        vout: 0,
        signed: Some(Signed {
            on: "2026-12-25".into(),
            before: Some("2019-09-22".into()),
        }),
    };
    let message = message(&hex(&double_sha(&raws[4])), "2026-12-25").unwrap();
    let owners = Owners {
        wallets: vec![
            accounts[0].sign((0, 0), &message),
            accounts[1].sign((1, 5), &message),
        ],
        scripts: (0..4)
            .map(|n| (script(n), ((n % 2) as u8, at[n].0, at[n].1)))
            .collect(),
    };
    (steps(&raws, &world), statement, owners)
}

#[test]
fn a_signature_shows_whose_coins_the_path_moves() {
    let Some(program) = loaded("funds") else {
        return;
    };
    let (path, statement, owners) = held();
    let private = funds(path, Some(&owners)).unwrap();
    let run = program.run(&statement.input().unwrap(), &private).unwrap();
    let expected = |since: u32| postcard::to_stdvec(&(5u32, 2u32, 0u32, 0u32, since, 75u64));
    let shows = |outputs: &[u8], since| {
        let expected = expected(since).unwrap();
        assert_eq!(outputs[..expected.len()], expected);
    };
    // The day before which all coins came stands for the oldest one's year.
    shows(&run.device.outputs, 0);
    println!("{} steps", run.dimensions.trace_length);

    // Another message, another day, or none of it.
    let other = |on: &str, before: Option<&str>| {
        let mut other = statement.clone();
        let Statement::Funds { signed, .. } = &mut other else {
            unreachable!()
        };
        *signed = Some(Signed {
            on: on.into(),
            before: before.map(Into::into),
        });
        other
    };
    let on = "2026-12-25";
    refuses(&program, &other("2026-12-26", None), &private);
    // The later coin came on 20 September 2019, the other one in June.
    for day in ["2019-09-21", "2019-07-01"] {
        refuses(&program, &other(on, Some(day)), &private);
    }
    let dayless = other(on, None).input().unwrap();
    let run = program.run(&dayless, &private).unwrap();
    shows(&run.device.outputs, 2019);
    let mut unsigned = statement.clone();
    if let Statement::Funds { signed, .. } = &mut unsigned {
        *signed = None;
    }
    refuses(&program, &unsigned, &private);

    // Every key, signature and address counts.
    let forged = |change: &dyn Fn(&mut Owners)| {
        let (path, _, mut owners) = held();
        change(&mut owners);
        refuses(&program, &statement, &funds(path, Some(&owners)).unwrap());
    };
    forged(&|o| o.wallets[0].signature[40] ^= 1);
    forged(&|o| o.wallets[0].signer.1 += 1);
    forged(&|o| o.wallets[1].code[5] ^= 1);
    forged(&|o| o.wallets[1].point[63] ^= 1);
    forged(&|o| o.wallets[1].signer.0 = 1 << 31);
    forged(&|o| o.wallets.swap(0, 1));
    forged(&|o| o.wallets.truncate(1));
    forged(&|o| o.scripts.values_mut().for_each(|(wallet, ..)| *wallet = 0));
    // Someone else's old coin, with an own signature.
    for n in 0..4 {
        forged(&|o| {
            let place = o.scripts.values_mut().nth(n).unwrap();
            place.2 = (place.2 + 1) % (1 << 31);
        });
    }

    // A path with a gap says nothing about whose coins came through it.
    let (mut path, _, owners) = held();
    path.remove(1);
    refuses(&program, &statement, &funds(path, Some(&owners)).unwrap());
    let (mut path, _, owners) = held();
    path[3].stated = vec![double_sha(&path[0].raw)];
    refuses(&program, &statement, &funds(path, Some(&owners)).unwrap());
}

#[test]
fn a_report_gives_the_totals_of_the_whole_ledger() {
    let Some(program) = loaded("report") else {
        return;
    };
    let ledger = kassiber_tax_core::ledger::advice::encode(ledger("generic-seed-2"), None).unwrap();
    let statement = Statement::Report {
        code: "KFILE1.example".into(),
        year: None,
    };
    let input = statement.input().unwrap();
    let run = program.run(&input, &ledger).unwrap();
    let text: String = postcard::from_bytes(&run.device.outputs).unwrap();
    let totals: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(totals["policy"]["kind"], "generic");
    let years = totals["years"].as_array().unwrap();
    assert!(!years.is_empty());
    for year in years {
        assert!(year["year"].is_i64() && year["gain_loss"].is_string());
    }
    refuses(&program, &statement, &ledger[..ledger.len() - 1]);
    let mut extra = ledger;
    extra.push(0);
    refuses(&program, &statement, &extra);
}

#[test]
fn compact_ledger_keeps_the_native_result_in_the_smallest_report_trace() {
    use kassiber_tax_core::ledger::{
        advice,
        realized::{answer, realized},
    };
    let Some(program) = loaded("report") else {
        return;
    };
    // This eight-row ledger needed the next larger padded trace with JSON.
    let request = ledger("generic-holding-period-30-days-fifo");
    let native = kassiber_tax_core::ledger_typed(&request).unwrap();
    let years = realized(&request, &native).unwrap();
    let expected = serde_json::json!({
        "engine": native.engine_version,
        "policy": request.policy.country,
        "method": request.policy.method,
        "pool_scope": request.policy.pool_scope,
        "years": answer(&request, years, None).unwrap(),
    });
    let input = Statement::Report {
        code: "KFILE1.example".into(),
        year: None,
    }
    .input()
    .unwrap();
    let private = advice::encode(request, None).unwrap();
    let run = program.run(&input, &private).unwrap();
    let text: String = postcard::from_bytes(&run.device.outputs).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), expected);
    assert!(run.dimensions.trace_length <= 1 << program.program.steps.0);
}

#[test]
fn proofs_check_and_every_change_breaks_them() {
    let Some(program) = loaded("funds") else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    for (name, bytes) in TABLES {
        std::fs::write(folder.path().join(name), bytes).unwrap();
    }
    let tables = Schedules::open(folder.path()).unwrap();
    let (raws, statement, world) = path();
    let private = funds(steps(&raws, &world), None).unwrap();
    let made = program
        .prove(&tables, &statement.input().unwrap(), &private)
        .unwrap();
    let mut proof = Proof {
        statement,
        program: elf("funds").to_vec(),
        programs: kassiber_proof::describe().unwrap(),
        signature: kassiber_verify::proof::SIGNATURE.to_vec(),
        output: made.output,
        proof: made.proof,
    };
    let check = |proof: &Proof| {
        proof.verify(|name, elf, public, output, proof| {
            assert_eq!(name, "funds");
            assert_eq!(elf, self::elf("funds"));
            tables.check(&program, public, output, proof)
        })
    };
    check(&proof).unwrap();
    // Nothing of the path may appear in what is shared.
    let shared = proof.to_bytes().unwrap();
    // `KASSIBER_PROOF_SAMPLE=file` stores this proof, as for tests/data.
    if let Some(path) = std::env::var_os("KASSIBER_PROOF_SAMPLE") {
        std::fs::write(path, &shared).unwrap();
    }
    for raw in &raws[..4] {
        let id = double_sha(raw);
        assert!(!shared.windows(16).any(|part| part == &id[..16]));
    }
    proof.output[0] ^= 1;
    check(&proof).unwrap_err();
    proof.output[0] ^= 1;
    for at in (0..proof.proof.len()).step_by(proof.proof.len() / 40) {
        proof.proof[at] ^= 1;
        assert!(check(&proof).is_err(), "byte {at} does not matter");
        proof.proof[at] ^= 1;
    }
    let Statement::Funds { code, .. } = &mut proof.statement else {
        unreachable!()
    };
    code.push('x');
    check(&proof).unwrap_err();
}

/// Version 1 has a promise: a proof made once checks for good. From the first
/// release on, this one must never be replaced, only joined.
#[test]
fn a_proof_from_the_first_day_still_checks() {
    let proof = Proof::parse(include_bytes!("data/funds-2026-12-25.proof")).unwrap();
    let folder = tempfile::tempdir().unwrap();
    for (name, bytes) in TABLES {
        std::fs::write(folder.path().join(name), bytes).unwrap();
    }
    let tables = Schedules::open(folder.path()).unwrap();
    let program = Loaded::new("funds", &proof.program).unwrap();
    let check = |output: &[u8]| {
        let input = proof.input().unwrap();
        tables.check(&program, &input, output, &proof.proof)
    };
    check(&proof.output).unwrap();
    assert_eq!(proof.result().unwrap()["transactions"], 5);
    // It must not depend on the list of this very build.
    let shown = proof.verify(|_, _, _, output, _| check(output)).unwrap();
    assert_eq!(
        shown["signed_by"],
        "SHA256:UzYeHzOEIbanmYDAylIaGhI6dGFvhNOkszPXwUgzo9M"
    );
    let mut more = proof.output.clone();
    more[0] += 1;
    check(&more).unwrap_err();
}
