//! The recipient executable contains no payment transaction or wallet fixture.
#![cfg(feature = "payment-draft")]
#[path = "payment/public.rs"]
mod public;
use kassiber_proof::payment::Window;
use kassiber_verify::proof::hash;
use public::{directory, guest, headers, question, TIP};
use std::time::Instant;

#[test]
#[ignore = "requires a previously generated payment answer and the local ELF"]
fn recipient() {
    let vm = guest();
    for case in 0..4 {
        let (window, q) = question(case);
        let mut answer = std::fs::read(directory().join(format!("payment-{case}.answer"))).unwrap();
        let start = Instant::now();
        vm.verify(&q, &answer).unwrap();
        println!("Case {case} offline verification {:?}", start.elapsed());
        assert!(vm.verify(&question((case + 1) % 4).1, &answer).is_err());
        let mut legacy = answer.clone();
        legacy[4] = b'0';
        assert!(vm.verify(&q, &legacy).is_err());
        for i in [42, 69, 85] {
            let mut changed = q.encode();
            changed[i] ^= 1;
            assert!(vm
                .verify(&window.parse(&changed).unwrap(), &answer)
                .is_err());
        }
        // Even reusing all the same header hashes at a different claimed height
        // changes the signed question.
        let shifted = Window::new(127, hash(TIP).unwrap(), &headers()).unwrap();
        let mut changed = q.encode();
        changed[6..10].copy_from_slice(&112u32.to_be_bytes());
        assert!(vm
            .verify(&shifted.parse(&changed).unwrap(), &answer)
            .is_err());
        let mut oversized = answer.clone();
        oversized.resize(256 * 1024 + 7, 0);
        for bad in [&[][..], b"KPAZ1\x01", &oversized] {
            assert!(vm.verify(&q, bad).is_err());
        }
        assert!(vm.verify(&q, &answer[..answer.len() - 1]).is_err());
        answer.push(0);
        assert!(vm.verify(&q, &answer).is_err());
        answer.pop();
        *answer.last_mut().unwrap() ^= 1;
        assert!(vm.verify(&q, &answer).is_err());
    }
}
