//! Draft conformance tests. All keys and coins are public test fixtures.
//! See docs/reference/kassiber-proof-disclosure.md for the two opt-in tests.
#![cfg(feature = "holdings-draft")]

use bitcoin::{
    secp256k1::{Message, PublicKey, Secp256k1, SecretKey},
    CompressedPublicKey, ScriptBuf,
};
use kassiber_proof::{program::Loaded, schedules, verify::Schedules};
use kassiber_verify::{
    disclosure::Request,
    proof::{hex, message_digest},
};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

fn directory() -> PathBuf {
    std::env::var_os("KASSIBER_HOLDINGS_DEMO")
        .expect("demo directory")
        .into()
}

fn guest() -> Loaded {
    let elf = std::fs::read(directory().join("holdings.elf")).unwrap();
    Loaded::synthetic_holdings(&elf).unwrap()
}

#[test]
#[ignore = "generate once in a new scratch directory with the synthetic ELF"]
fn build_demo_tables() {
    let plain = PathBuf::from(std::env::var_os("JOLT_PLAIN_TABLES").expect("Jolt public tables"));
    let tables = directory().join("tables");
    std::fs::create_dir(&tables).unwrap();
    schedules::generate(&tables, &plain, &[guest()]).unwrap();
}

type Hash = [u8; 32];
const DEPTH: usize = 28;
const N: usize = 32;

fn hash(d: &[u8]) -> Hash {
    Sha256::digest(d).into()
}
fn parent(a: Hash, b: Hash) -> Hash {
    Sha256::new()
        .chain_update([1])
        .chain_update(a)
        .chain_update(b)
        .finalize()
        .into()
}
fn key(i: usize) -> SecretKey {
    SecretKey::from_slice(&[i as u8 + 1; 32]).unwrap()
}
fn public(i: usize) -> PublicKey {
    PublicKey::from_secret_key(&Secp256k1::new(), &key(i))
}
fn leaf(i: usize) -> Vec<u8> {
    let mut l = vec![0];
    l.extend(hash(format!("fixture output {i}").as_bytes()));
    l.extend(0u32.to_le_bytes());
    let amount = if i == 0 { 60_000_000u64 } else { 50_000_000u64 };
    l.extend(amount.to_le_bytes());
    l.extend(ScriptBuf::new_p2wpkh(&CompressedPublicKey(public(i)).wpubkey_hash()).into_bytes());
    l
}
fn snapshot(spent: Option<usize>) -> (Hash, Vec<Vec<Hash>>) {
    let mut level = (0..N).map(|i| hash(&leaf(i))).collect::<Vec<_>>();
    let mut paths = vec![vec![]; N];
    let mut empty = hash(&[2]);
    if let Some(i) = spent {
        level[i] = empty;
    }
    for d in 0..DEPTH {
        if level.len() == 1 {
            level.push(empty)
        }
        for (i, path) in paths.iter_mut().enumerate() {
            path.push(level[(i >> d) ^ 1]);
        }
        let (pairs, rest) = level.as_chunks::<2>();
        assert!(rest.is_empty());
        level = pairs
            .iter()
            .map(|&[left, right]| parent(left, right))
            .collect();
        empty = parent(empty, empty);
    }
    (level[0], paths)
}
fn witness(indices: &[usize], paths: &[Vec<Hash>], digest: Hash) -> Vec<u8> {
    let mut sorted = indices.to_vec();
    sorted.sort_by_key(|i| leaf(*i));
    let mut buf = vec![indices.len() as u8];
    let secp = Secp256k1::new();
    for i in sorted {
        buf.extend(leaf(i));
        buf.extend((i as u32).to_le_bytes());
        buf.extend(paths[i].iter().flatten().copied());
        buf.extend(&public(i).serialize_uncompressed()[1..]);
        buf.extend(
            secp.sign_ecdsa(&Message::from_digest(digest), &key(i))
                .serialize_compact(),
        );
    }
    buf
}

fn question(root: Hash, minimum: u64) -> Request {
    Request::new(
        minimum,
        1000,
        hash(b"Kassiber synthetic block 1000"),
        root,
        std::array::from_fn(|i| i as u8),
    )
    .unwrap()
}

fn select(q: &Request, items: &[usize], paths: &[Vec<Hash>]) -> Vec<u8> {
    witness(items, paths, message_digest(&q.message()))
}

#[test]
fn public_snapshot_matches_the_reference_and_release_dispatch_is_closed() {
    let v: serde_json::Value = serde_json::from_str(include_str!(
        "../../kassiber-verify/tests/data/holdings-draft.json"
    ))
    .unwrap();
    let q = question(snapshot(None).0, 100_000_000);
    assert_eq!(hex(&q.encode()), v["request_hex"]);
    assert!(matches!(
        Loaded::new("synthetic-holdings", &[]),
        Err(reason) if reason == "unknown program"
    ));
}

#[test]
#[ignore = "requires the experimental ELF and public tables"]
fn prove_minimum() {
    let vm = guest();
    let (root, paths) = snapshot(None);
    let expected = question(root, 100_000_000);
    let request = Request::parse(&expected.encode()).unwrap();
    let input = request.public_input();
    let private = select(&request, &[0, 1], &paths);
    let tables = Schedules::open(&directory().join("tables")).unwrap();
    let made = vm.prove(&tables, &input, &private).unwrap();
    assert_eq!(made.output, 1u64.to_le_bytes());
    assert_eq!(made.steps.1, 1 << 21);
    let answer = request.answer(&made.proof).unwrap();
    let checker = guest();
    let check =
        |q: &Request, bytes: &[u8]| q.check(bytes, |i, o, p| tables.check(&checker, i, o, p));
    check(&expected, &answer).unwrap();
    assert!(check(&expected, &expected.answer(&[7, 8, 9]).unwrap()).is_err());
    // Keep the question constant while varying the private selection.
    let small = question(root, 50_000_000);
    for count in 1..=4 {
        let coins = select(&small, &[0, 1, 2, 3][..count], &paths);
        let run = vm.prove(&tables, &small.public_input(), &coins).unwrap();
        assert_eq!(run.steps.1, 1 << 21);
        check(&small, &small.answer(&run.proof).unwrap()).unwrap();
    }
    // Even putting the proof in a fresh matching envelope cannot change the
    // request it answers. Include a lower minimum that these coins also meet.
    for offset in [13, 17, 18, 50, 82] {
        let mut bytes = expected.encode();
        bytes[offset] ^= 2;
        let other = Request::parse(&bytes).unwrap();
        assert!(check(&other, &other.answer(&made.proof).unwrap()).is_err());
    }
    let lower = question(root, 1);
    assert!(check(&lower, &lower.answer(&made.proof).unwrap()).is_err());
    let mut damaged = answer;
    *damaged.last_mut().unwrap() ^= 1;
    assert!(check(&expected, &damaged).is_err());

    let refuse = |q: &Request, w: &[u8]| assert!(vm.run(&q.public_input(), w).is_err());
    let exact = question(root, 110_000_000);
    vm.run(&exact.public_input(), &select(&exact, &[0, 1], &paths))
        .unwrap();
    let above = question(root, 110_000_001);
    refuse(&above, &select(&above, &[0, 1], &paths));
    refuse(&expected, &[0]);
    refuse(&expected, &select(&expected, &[0, 0], &paths));
    let mut reversed = private.clone();
    reversed[1..].rotate_left((private.len() - 1) / 2);
    refuse(&expected, &reversed);
    refuse(&expected, &select(&expected, &[0, 1, 2, 3, 4], &paths));
    refuse(&expected, &select(&lower, &[0, 1], &paths));
    // Amount, position above the tree, Merkle path, public key and signature.
    for offset in [38, 71, 72, 72 + 32 * DEPTH, private.len() - 1] {
        let mut bad = private.clone();
        bad[offset] ^= 0x80;
        refuse(&expected, &bad);
    }
    refuse(&expected, &[private.as_slice(), &[0]].concat());
    let (after, remaining) = snapshot(Some(0));
    let revised = question(after, 100_000_000);
    refuse(&revised, &select(&revised, &[0, 1], &remaining));
    vm.run(
        &revised.public_input(),
        &select(&revised, &[1, 2], &remaining),
    )
    .unwrap();
}
