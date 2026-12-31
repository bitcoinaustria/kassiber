//! Proves that private Bitcoin transactions lead to one public deposit.
//!
//! The transactions come oldest first. Each is an origin, where the holder
//! says the coins came in, or it follows transactions before it: by spending
//! their coins, or by a link the holder states, for a step the blockchain
//! does not show. All are in the blockchain, the deposit too, and every one
//! leads on to the deposit. The result counts stated links apart from proven
//! ones.
//!
//! The strict signed mode requires a complete path and all signatures. The
//! separate history mode reports wallet matches and message signatures, even
//! when some keys are unavailable. It never asserts a holding period.
#![cfg_attr(feature = "guest", no_std)]
extern crate alloc;

use alloc::{vec, vec::Vec};

use jolt::UntrustedAdvice;

#[path = "../../bytes.rs"]
mod bytes;
#[path = "../../chain.rs"]
mod chain;
mod wallet;
use bytes::Bytes;
use chain::{year, Chain, Reader, Tx};

/// An input whose coins are not explained.
const OPEN: u16 = u16::MAX;

/// Block times are only roughly in order. A stated link may not go further
/// back in time than this.
const CLOCK: u32 = 2 * 60 * 60;

struct Coin<'a> {
    script: &'a [u8],
    endpoint: bool,
}

/// The public wallet fields in the order written by Statement::input_for.
/// A zero digest means no signatures. Only the strict claim uses a cutoff.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct WalletClaim {
    digest: [u8; 32],
    before: u32,
    history: bool,
}

/// Returns the number of transactions, origins, stated links and unexplained
/// inputs, the year of the oldest block, or 0 where `before` stands for all of
/// them, the deposited amount and the wallet evidence flags (history only).
#[jolt::provable(
    max_input_size = 4096,
    max_output_size = 4096,
    max_untrusted_advice_size = 262144,
    heap_size = 1048576,
    stack_size = 65536,
    max_trace_length = 67108864
)]
fn funds(
    path: UntrustedAdvice<Bytes>,
    binding: [u8; 32],
    checkpoint: [u8; 32],
    target: [u8; 32],
    deposit: [u8; 32],
    vout: u32,
    wallets: WalletClaim,
) -> (u32, u32, u32, u32, u32, u64, u8) {
    let _ = binding;
    let WalletClaim {
        digest,
        before,
        history,
    } = wallets;
    let chain = Chain { checkpoint, target };
    let mut input = Reader(&path.0);
    let count = usize::from(input.u16());
    assert!(count > 0 && count < usize::from(OPEN));
    let mut ids: Vec<[u8; 32]> = Vec::new();
    let mut times: Vec<u32> = Vec::new();
    let mut outputs: Vec<Vec<(u64, &[u8])>> = Vec::new();
    let mut coins = Vec::new();
    let mut starts = Vec::new();
    let mut held = 0;
    let mut leads_on = vec![false; count];
    let (mut origins, mut stated, mut open, mut value) = (0, 0, 0, 0);
    for index in 0..count {
        let tx = Tx::read(&mut input);
        let mut latest = 0;
        let origin = input.u8() == 1;
        if origin {
            origins += 1;
        } else {
            let mut unexplained = 0;
            for (id, output) in &tx.outpoints {
                let from = input.u16();
                if from == OPEN {
                    unexplained += 1;
                    continue;
                }
                let from = usize::from(from);
                assert!(ids[from] == *id, "the transactions are not linked");
                leads_on[from] = true;
                coins.push(Coin {
                    script: outputs[from][*output as usize].1,
                    endpoint: index + 1 == count || starts[from],
                });
            }
            let links = u32::from(input.u8());
            for _ in 0..links {
                let from = usize::from(input.u16());
                latest = latest.max(times[from]);
                leads_on[from] = true;
            }
            // A stated link explains the inputs nothing else does.
            if links > 0 {
                stated += links;
            } else {
                assert!(
                    unexplained < tx.outpoints.len() as u32,
                    "the transactions are not linked"
                );
                open += unexplained;
            }
        }
        if index + 1 == count {
            assert!(tx.id == deposit, "the path misses the deposit");
            value = tx.outputs[vout as usize].0;
            leads_on[index] = true;
        }
        let time = tx.confirm(&chain, &mut input);
        assert!(
            time.saturating_add(CLOCK) >= latest,
            "a link goes back in time"
        );
        assert!(!ids.contains(&tx.id), "a transaction is listed twice");
        if origin {
            held = held.max(time);
        }
        times.push(time);
        starts.push(origin);
        ids.push(tx.id);
        outputs.push(tx.outputs);
    }
    let mut evidence = 0;
    if history {
        assert_eq!(before, 0);
        evidence = wallet::history(&coins, &digest, &mut input, stated == 0 && open == 0);
    } else if digest != [0; 32] {
        assert!(stated == 0 && open == 0, "the path has gaps");
        wallet::check(&coins, &digest, &mut input);
        assert!(before == 0 || held < before, "a coin came later");
    } else {
        assert!(before == 0, "nobody signed");
    }
    assert!(input.0.is_empty());
    assert!(
        leads_on.iter().all(|on| *on),
        "a transaction leads elsewhere"
    );
    // With a day for all coins the document does not name the oldest one's year.
    let oldest = times.iter().min().filter(|_| before == 0);
    let since = oldest.map_or(0, |oldest| year(*oldest));
    (count as u32, origins, stated, open, since, value, evidence)
}
