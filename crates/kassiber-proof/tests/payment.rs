//! Captured Bitcoin Core regtest payment, with no wallet secrets.
#![cfg(feature = "payment-draft")]

#[path = "payment/public.rs"]
mod public;
use bitcoin::{
    consensus::{deserialize, serialize},
    hashes::Hash,
    secp256k1::{ecdsa::Signature, Message, PublicKey, Secp256k1},
    Block, CompressedPublicKey, ScriptBuf, Transaction,
};
use kassiber_proof::{
    payment::{Approval, Evidence, Window},
    program::Loaded,
};
use kassiber_verify::{
    chain::{branch, double_sha},
    proof::{hash, message_digest},
};
use public::{bytes, directory, guest, question, TIP};
use serde_json::Value;
use std::{path::PathBuf, time::Instant};

fn stripped(mut tx: Transaction) -> Vec<u8> {
    for input in &mut tx.input {
        input.witness.clear();
    }
    serialize(&tx)
}

fn with_evidence<T>(case: usize, check: impl FnOnce(Evidence<'_>) -> T) -> T {
    let f: Value = serde_json::from_str(include_str!("data/payment-regtest.json")).unwrap();
    let block: Block = deserialize(&bytes(&f["block"])).unwrap();
    let sample = &f["cases"][case];
    let position = sample["position"].as_u64().unwrap() as usize;
    let tx = &block.txdata[position];
    let ids = block
        .txdata
        .iter()
        .map(|t| t.compute_txid().to_byte_array())
        .collect();
    let (siblings, root) = branch(ids, position).unwrap();
    assert_eq!(root, block.header.merkle_root.to_byte_array());
    assert!(block.check_merkle_root());
    assert_eq!(tx.input.len(), case + 1);

    // Check the fixture with rust-bitcoin separately from the Jolt program.
    let parents: Vec<Transaction> = f["previous"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| deserialize(&bytes(p)).unwrap())
        .collect();
    let mut previous = Vec::new();
    let mut scripts = Vec::new();
    for input in &tx.input {
        let spent = input.previous_output;
        let parent = parents
            .iter()
            .find(|p| p.compute_txid() == spent.txid)
            .unwrap();
        let script = &parent.output[spent.vout as usize].script_pubkey;
        if !scripts.contains(&script) {
            scripts.push(script);
        }
        if !previous.contains(&parent) {
            previous.push(parent);
        }
    }
    let raw: Vec<_> = previous.into_iter().map(|p| stripped(p.clone())).collect();
    let previous: Vec<_> = raw.iter().map(Vec::as_slice).collect();
    let digest = Message::from_digest(message_digest(&question(case).1.message()));
    let approvals: Vec<_> = sample["signatures"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let pk = PublicKey::from_slice(&bytes(&s["public_key"])).unwrap();
            assert_eq!(
                *scripts[i],
                ScriptBuf::new_p2wpkh(&CompressedPublicKey(pk).wpubkey_hash())
            );
            let signature = bytes(&s["signature"]);
            Secp256k1::verification_only()
                .verify_ecdsa(&digest, &Signature::from_compact(&signature).unwrap(), &pk)
                .unwrap();
            Approval {
                public_key_xy: pk.serialize_uncompressed()[1..].try_into().unwrap(),
                signature_rs: signature.try_into().unwrap(),
            }
        })
        .collect();
    assert_eq!(scripts.len(), approvals.len());
    check(Evidence {
        payment: &stripped(tx.clone()),
        previous: &previous,
        approvals: &approvals,
        position: position as u32,
        siblings: &siblings,
        header: serialize(&block.header).try_into().unwrap(),
    })
}

#[test]
fn independent_bitcoin_checks() {
    for (case, (parents, keys)) in [(1, 1), (1, 2), (3, 2), (4, 4), (3, 3)]
        .into_iter()
        .enumerate()
    {
        let (_, q) = question(case);
        with_evidence(case, |e| {
            assert_eq!(e.previous.len(), parents);
            assert_eq!(e.approvals.len(), keys);
            let tx: Transaction = deserialize(e.payment).unwrap();
            let minimum = 12_000_000 + case as u64 * 30_000_000;
            assert_eq!(tx.output[0].value.to_sat(), minimum + 345_678);
            assert_eq!(q.preview()["minimum_sats"], minimum);
            assert_eq!(
                q.preview()["destination_script"],
                tx.output[0].script_pubkey.to_hex_string()
            );
            assert_eq!(
                q.preview()["claim"],
                "payment_and_fresh_signatures_for_all_input_keys"
            );
            assert!(q.message().len() < 253);
            assert_eq!(double_sha(e.payment), tx.compute_txid().to_byte_array());
        });
    }
    assert!(matches!(Loaded::new("regtest-payment", &[]), Err(e) if e == "unknown program"));
}

#[test]
#[ignore = "benchmarks repeated warm proofs and cold setup separately"]
fn benchmark() {
    benchmark_proofs(|| {});
}

// Regression guard against accidentally serializing raw evidence. This
// checks the wire format independently of the ordinary verification step.
fn assert_no_raw_evidence(answer: &[u8], request: &[u8], evidence: &Evidence<'_>) {
    let hidden = |data: &[u8]| assert!(!answer.windows(data.len()).any(|s| s == data));
    hidden(request);
    hidden(&evidence.header);
    for raw in std::iter::once(evidence.payment).chain(evidence.previous.iter().copied()) {
        hidden(raw);
        hidden(&double_sha(raw));
    }
    for approval in evidence.approvals {
        hidden(&approval.public_key_xy);
        hidden(&approval.signature_rs);
    }
}

/// The separate hardware benchmark checks which kernels actually ran
/// after each timed proof. Both runs use the same captured regtest evidence.
pub(crate) fn benchmark_proofs(mut after_proof: impl FnMut()) {
    let cold_start = Instant::now();
    let vm = guest();
    let cold_elapsed = cold_start.elapsed();
    println!("Cold Payment::new (ELF + tables + preprocessing): {cold_elapsed:?}");

    let runs: usize = std::env::var("KASSIBER_BENCH_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or(3);

    for case in 0..4 {
        let (window, q) = question(case);
        with_evidence(case, |e| {
            let mut times = Vec::with_capacity(runs);
            let mut last_answer = Vec::new();
            for run in 0..runs {
                let start = Instant::now();
                let answer = vm.prove(&window, &q, &e).unwrap();
                let elapsed = start.elapsed();
                after_proof();
                assert!(answer != last_answer, "repeated proof for case {case}");
                assert_no_raw_evidence(&answer, &q.encode(), &e);
                println!(
                    "Case {case} run {}/{runs}: prove+self-verify {:?}, {} bytes",
                    run + 1,
                    elapsed,
                    answer.len()
                );
                times.push(elapsed);
                last_answer = answer;
            }
            times.sort();
            let min = times[0];
            let median = (times[(runs - 1) / 2] + times[runs / 2]) / 2;
            let max = times[runs - 1];
            println!(
                "Case {case} summary ({runs} runs): min={min:?}, median={median:?}, max={max:?}, {} bytes",
                last_answer.len()
            );
            std::fs::write(
                directory().join(format!("payment-{case}.answer")),
                last_answer,
            )
            .unwrap();
        });
    }
}

#[test]
#[ignore = "requires the local payment ELF"]
fn prove() {
    let vm = guest();
    for case in 0..4 {
        let (window, q) = question(case);
        with_evidence(case, |e| {
            let start = Instant::now();
            let answer = vm.prove(&window, &q, &e).unwrap();
            println!(
                "Case {case} prove and check {:?}, {} bytes",
                start.elapsed(),
                answer.len()
            );
            assert_no_raw_evidence(&answer, &q.encode(), &e);
            std::fs::write(directory().join(format!("payment-{case}.answer")), answer).unwrap();
        });
    }
}

#[test]
#[ignore = "generate once with the regtest ELF and public Jolt tables"]
fn build_demo_tables() {
    let plain = PathBuf::from(std::env::var_os("JOLT_PLAIN_TABLES").expect("public Jolt tables"));
    let out = directory().join("tables");
    std::fs::create_dir(&out).unwrap();
    let vm = Loaded::payment(&std::fs::read(directory().join("payment.elf")).unwrap()).unwrap();
    kassiber_proof::schedules::generate(&out, &plain, &[vm]).unwrap();
}

#[test]
fn rejects_malformed_or_unrecognized_questions() {
    let (window, q) = question(0);
    let mut bytes_q = q.encode();
    assert_eq!(bytes_q.len(), 86);
    for n in 0..bytes_q.len() {
        assert!(window.parse(&bytes_q[..n]).is_err());
    }
    for i in [0, 4, 5, 9, 10, 41] {
        bytes_q[i] ^= 1;
        assert!(window.parse(&bytes_q).is_err());
        bytes_q[i] ^= 1;
    }
    bytes_q.push(0);
    assert!(window.parse(&bytes_q).is_err());
    assert!(window.request([0; 20], 1).is_err());
    assert!(window.request([1; 20], 0).is_err());
    assert!(window.request([1; 20], 2_100_000_000_000_001).is_err());
    let mut zero = q.encode();
    zero[70..].fill(0);
    assert!(window.parse(&zero).is_err());
    let a = window.request([1; 20], 1).unwrap();
    let b = window.request([1; 20], 1).unwrap();
    assert_ne!(a.message(), b.message());
    assert_eq!(a.message(), window.parse(&a.encode()).unwrap().message());
    let mut headers = public::headers();
    assert!(Window::new(110, hash(TIP).unwrap(), &headers).is_err());
    assert!(Window::new(111, [0; 32], &headers).is_err());
    let shifted = Window::new(127, hash(TIP).unwrap(), &headers).unwrap();
    assert!(shifted.parse(&q.encode()).is_err());
    headers[7][36] ^= 1;
    assert!(Window::new(111, hash(TIP).unwrap(), &headers).is_err());
}

#[test]
#[ignore = "runs negative cases with the local payment guest"]
fn refuses_unrelated_evidence() {
    let vm = guest();
    let (window, q) = question(1);
    let stale = with_evidence(0, |e| e.approvals[0]);
    with_evidence(1, |mut e| {
        let reject = |e: &Evidence<'_>| assert!(vm.prove(&window, &q, e).is_err());
        let mut changed = q.encode();
        changed[62..70].copy_from_slice(&42_345_679u64.to_be_bytes());
        assert!(vm
            .prove(&window, &window.parse(&changed).unwrap(), &e)
            .is_err());
        for i in [42, 85] {
            let mut other = q.encode();
            other[i] ^= 1;
            assert!(vm
                .prove(&window, &window.parse(&other).unwrap(), &e)
                .is_err());
        }

        // Two different output indices of the same parent need different keys.
        let a = e.approvals[0];
        let b = e.approvals[1];
        assert_eq!(a.public_key_xy, stale.public_key_xy);
        for approvals in [&[a][..], &[b], &[a, a], &[b, a], &[a, b, a], &[stale, b]] {
            reject(&Evidence { approvals, ..e });
        }
        let mut bad = b;
        bad.signature_rs[0] ^= 1;
        reject(&Evidence {
            approvals: &[a, bad],
            ..e
        });
        bad = b;
        bad.public_key_xy[0] ^= 1;
        reject(&Evidence {
            approvals: &[a, bad],
            ..e
        });
        let mut wrong_previous = e.previous[0].to_vec();
        wrong_previous[0] ^= 1;
        reject(&Evidence {
            previous: &[&wrong_previous],
            ..e
        });
        reject(&Evidence {
            previous: &[e.previous[0], e.previous[0]],
            ..e
        });
        let mut duplicate: Transaction = deserialize(e.payment).unwrap();
        duplicate.input[1].previous_output = duplicate.input[0].previous_output;
        reject(&Evidence {
            payment: &serialize(&duplicate),
            ..e
        });
        let mut bad_path = e.siblings.to_vec();
        bad_path[0][0] ^= 1;
        reject(&Evidence {
            siblings: &bad_path,
            ..e
        });
        reject(&Evidence { position: 0, ..e });
        reject(&Evidence {
            position: 1 << e.siblings.len(),
            ..e
        });
        e.header[0] ^= 1;
        reject(&e);
    });
    let (window, q) = question(3);
    with_evidence(3, |e| {
        let oversized = vec![0; 32 * 1024];
        let large = Evidence {
            previous: &[&oversized],
            ..e
        };
        assert!(
            matches!(vm.prove(&window, &q, &large), Err(e) if e == "invalid private payment evidence")
        );
        let reject = |e: &Evidence<'_>| assert!(vm.prove(&window, &q, e).is_err());
        reject(&Evidence {
            previous: &e.previous[..3],
            ..e
        });
        reject(&Evidence {
            approvals: &e.approvals[..3],
            ..e
        });
        let mut swapped = e.previous.to_vec();
        swapped.swap(2, 3);
        reject(&Evidence {
            previous: &swapped,
            ..e
        });
    });

    // A real five-input transaction with only three parents and three keys.
    // Counting signatures or parent records alone would incorrectly accept it.
    let (window, q) = question(4);
    with_evidence(4, |e| assert!(vm.prove(&window, &q, &e).is_err()));
}
