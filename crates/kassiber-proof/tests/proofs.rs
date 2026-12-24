//! Runs and proves the three programs on made-up data. That needs a build
//! with `KASSIBER_PROOF_PROGRAMS`. Without it only the stored proof is checked.

use k256::ecdsa::{signature::hazmat::PrehashSigner, Signature, SigningKey};
use kassiber_proof::{program::Loaded, verify::Schedules, PROGRAMS, TABLES};
use kassiber_verify::{
    chain::{branch, double_sha, funds, owned, Block, Coin, Step, GROUP},
    proof::{hex, message_digest, Chain, Proof, Statement},
};
use ripemd::{Digest, Ripemd160};
use serde_json::{json, Value};
use sha2::Sha256;

type Hash = [u8; 32];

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
            block: (n + 1 < raws.len()).then(|| world.block(n)),
        })
        .collect()
}

fn coins(message: &str) -> (Vec<Coin>, Statement) {
    let keys: Vec<_> = (0..3)
        .map(|n| SigningKey::from_slice(&filler("key", n)).unwrap())
        .collect();
    let hash160 = |bytes: &[u8]| Ripemd160::digest(Sha256::digest(bytes)).to_vec();
    let raws: Vec<_> = keys
        .iter()
        .enumerate()
        .map(|(n, key)| {
            let key = hash160(key.verifying_key().to_encoded_point(true).as_bytes());
            let witness = [vec![0, 20], key.clone()].concat();
            // One coin of each address type.
            let script = match n {
                0 => witness,
                1 => [vec![0xa9, 20], hash160(&witness), vec![0x87]].concat(),
                _ => [vec![0x76, 0xa9, 20], key, vec![0x88, 0xac]].concat(),
            };
            transaction(
                &[(filler("coin", n), 0)],
                &[(9, vec![0x51]), (1_000 + n as u64, script)],
            )
        })
        .collect();
    let world = World::new(&raws);
    let digest = message_digest(message).unwrap();
    let coins = keys
        .iter()
        .enumerate()
        .map(|(n, key)| {
            let signature: Signature = key.sign_prehash(&digest).unwrap();
            Coin {
                raw: raws[n].clone(),
                vout: 1,
                block: world.block(n),
                key: key.verifying_key().to_encoded_point(false).as_bytes()[1..]
                    .try_into()
                    .unwrap(),
                signature: signature.to_bytes().into(),
            }
        })
        .collect();
    let statement = Statement::Owned {
        message: message.into(),
        chain: world.chain(),
    };
    (coins, statement)
}

/// A small ledger from the engine's own fixtures.
fn ledger(name: &str) -> Vec<u8> {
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
    case["request"].to_string().into_bytes()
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
    let good = funds(steps(&raws, &world)).unwrap();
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
        changed(&|p| p[0].block.as_mut().unwrap().header[70] ^= 1),
        changed(&|p| p[1].block.as_mut().unwrap().merkle[0][3] ^= 1),
        changed(&|p| p[2].block.as_mut().unwrap().position ^= 1),
        changed(&|p| p[2].block.as_mut().unwrap().listed.as_mut().unwrap().0 += 1),
        // Without a listed block a header must show work, and this has none.
        changed(&|p| p[0].block.as_mut().unwrap().listed = None),
        // A step without its history, and one that leads elsewhere.
        changed(&|p| drop(p.remove(2))),
        changed(&|p| {
            p.insert(
                0,
                Step {
                    raw: raws[1].clone(),
                    origin: true,
                    stated: vec![],
                    block: None,
                },
            )
        }),
    ] {
        if let Ok(private) = funds(path) {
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
    let run = program.run(&input, &funds(gap(&[0, 1])).unwrap()).unwrap();
    let expected = postcard::to_stdvec(&(4u32, 2u32, 2u32, 0u32, 2019u32, 99_970_000u64)).unwrap();
    assert_eq!(run.device.outputs[..expected.len()], expected);
    // One origin would lead nowhere, and without a link the path ends.
    refuses(&program, &statement, &funds(gap(&[0])).unwrap());
    refuses(&program, &statement, &funds(gap(&[])).unwrap());
    // A link cannot point to something that happened later.
    let mut back = steps(&raws, &world);
    back.swap(0, 1);
    back[0].origin = true;
    back[1].origin = false;
    back[1].stated = vec![double_sha(&raws[1])];
    refuses(&program, &statement, &funds(back).unwrap());
}

#[test]
fn only_the_holder_of_the_keys_can_show_coins() {
    let Some(program) = loaded("owned") else {
        return;
    };
    let (good, statement) = coins("For Example Bank, 2026-12-24");
    let private = owned(good).unwrap();
    let run = program.run(&statement.input().unwrap(), &private).unwrap();
    let expected = postcard::to_stdvec(&3_003u64).unwrap();
    assert_eq!(run.device.outputs[..expected.len()], expected);

    let forged = |change: &dyn Fn(&mut Vec<Coin>)| {
        let (mut coins, _) = coins("For Example Bank, 2026-12-24");
        change(&mut coins);
        owned(coins).unwrap()
    };
    refuses(&program, &statement, &forged(&|c| c[0].key = c[1].key));
    refuses(&program, &statement, &forged(&|c| c[0].vout = 0));
    refuses(
        &program,
        &statement,
        &forged(&|c| c[2].block.header[4] ^= 1),
    );
    refuses(
        &program,
        &statement,
        &forged(&|c| {
            let (again, _) = coins("For Example Bank, 2026-12-24");
            c.extend(again.into_iter().take(1));
        }),
    );
}

#[test]
fn a_report_shows_its_year_and_no_other() {
    let Some(program) = loaded("report") else {
        return;
    };
    let ledger = ledger("generic-seed-2");
    let totals = |year| {
        let statement = Statement::Report {
            code: "KFILE1.example".into(),
            year,
        };
        let run = program.run(&statement.input().unwrap(), &ledger).unwrap();
        let text: String = postcard::from_bytes(&run.device.outputs).unwrap();
        serde_json::from_str::<Value>(&text).unwrap()
    };
    let all = totals(None);
    let rows = all["summary"].as_array().unwrap();
    let year = rows[0]["year"].as_i64().unwrap() as i32;
    let some: Vec<_> = rows
        .iter()
        .filter(|row| row["year"] == json!(year))
        .collect();
    assert_eq!(json!(some), totals(Some(year))["summary"]);
    assert_eq!(json!([]), totals(Some(1999))["summary"]);
    let statement = Statement::Report {
        code: "KFILE1.example".into(),
        year: None,
    };
    refuses(&program, &statement, &ledger[..ledger.len() - 1]);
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
    let private = funds(steps(&raws, &world)).unwrap();
    let made = program
        .prove(&tables, &statement.input().unwrap(), &private)
        .unwrap();
    let mut proof = Proof {
        statement,
        program: elf("funds").to_vec(),
        programs: kassiber_proof::describe().unwrap(),
        manifest: vec![],
        signature: vec![],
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

/// Version 1 has a promise: a proof made once checks for good. This one was
/// made on 24 December 2026. It must never be replaced, only joined.
#[test]
fn a_proof_from_the_first_day_still_checks() {
    let proof = Proof::parse(include_bytes!("data/funds-2026-12-24.proof")).unwrap();
    let folder = tempfile::tempdir().unwrap();
    for (name, bytes) in TABLES {
        std::fs::write(folder.path().join(name), bytes).unwrap();
    }
    let tables = Schedules::open(folder.path()).unwrap();
    let program = Loaded::new("funds", &proof.program).unwrap();
    let check = |output: &[u8]| {
        let input = proof.statement.input().unwrap();
        tables.check(&program, &input, output, &proof.proof)
    };
    check(&proof.output).unwrap();
    assert_eq!(proof.result().unwrap()["transactions"], 5);
    let mut more = proof.output.clone();
    more[0] += 1;
    check(&more).unwrap_err();
}
