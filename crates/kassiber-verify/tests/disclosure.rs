#![cfg(feature = "proof")]

use kassiber_verify::{
    disclosure::Request,
    proof::{hash, hex, Proof},
};
use serde_json::Value;

fn sample() -> (Request, Value) {
    let v: Value = serde_json::from_str(include_str!("data/holdings-draft.json")).unwrap();
    let p = &v["preview"];
    let q = Request::new(
        100_000_000,
        1000,
        hash(p["block"].as_str().unwrap()).unwrap(),
        hash(p["root"].as_str().unwrap()).unwrap(),
        std::array::from_fn(|i| i as u8),
    )
    .unwrap();
    (q, v)
}

#[test]
fn public_question_matches_the_interoperability_vector() {
    let (q, v) = sample();
    let bytes = q.encode();
    assert_eq!(hex(&bytes), v["request_hex"]);
    assert_eq!(Request::parse(&bytes).unwrap(), q);
    assert_eq!(q.preview(), v["preview"]);
    assert_eq!(q.message(), v["message"]);
    assert_eq!(hex(&q.public_input()), v["public_input_hex"]);
    // Synthetic proof bytes test only the frame and the callback contract.
    let answer = q.answer(&[7, 8, 9]).unwrap();
    assert_eq!(hex(&answer), v["frame_with_invalid_proof_hex"]);
    assert!(Proof::parse(&answer).is_err());
    let refused = q.check(&answer, |input, output, proof| {
        assert_eq!(hex(input), v["public_input_hex"]);
        assert_eq!(hex(output), v["output_hex"]);
        assert_eq!(proof, &[7, 8, 9]);
        Err("refused by verifier".into())
    });
    assert_eq!(refused.unwrap_err(), "refused by verifier");
}

#[test]
fn only_one_bounded_question_is_accepted() {
    let (q, _) = sample();
    let bytes = q.encode();
    for end in 0..bytes.len() {
        assert!(Request::parse(&bytes[..end]).is_err());
    }
    assert!(Request::parse(&[bytes.as_slice(), b"extra"].concat()).is_err());
    for range in [0..5, 5..6, 6..14, 14..18, 18..50, 50..82, 82..98] {
        let mut bad = bytes.clone();
        bad[range].fill(0);
        assert!(Request::parse(&bad).is_err());
    }
    let at = |sats| Request::new(sats, 1, [1; 32], [2; 32], [3; 16]);
    assert!(at(1).is_ok());
    assert!(at(2_100_000_000_000_000).is_ok());
    assert!(at(2_100_000_000_000_001).is_err());
}

#[test]
fn wrong_question_or_bad_frame_never_reaches_the_verifier() {
    let (q, _) = sample();
    let reject = |bytes: &[u8]| {
        assert!(q
            .check(bytes, |_, _, _| panic!("unexpected verification"))
            .is_err())
    };
    let answer = q.answer(&[7, 8, 9]).unwrap();
    for end in 0..answer.len() {
        reject(&answer[..end]);
    }
    for i in 0..answer.len() - 3 {
        let mut changed = answer.clone();
        changed[i] ^= 1;
        reject(&changed);
    }
    reject(&[answer.as_slice(), &[0]].concat());
    // A matching length alone is insufficient at either boundary.
    let mut over_limit = answer[..103].to_vec();
    over_limit.extend(262_145u32.to_be_bytes());
    over_limit.resize(107 + 262_145, 0);
    reject(&over_limit);
    reject(&[&answer[..103], &[0; 4]].concat());
    assert!(q.answer(&[]).is_err());
    assert!(q.answer(&vec![1; 256 * 1024 + 1]).is_err());
}
