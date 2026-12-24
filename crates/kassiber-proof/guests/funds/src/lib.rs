//! Proves that private Bitcoin transactions lead to one public deposit.
//!
//! The transactions come oldest first. Each is an origin, where the holder
//! says the coins came in, or it follows transactions before it: by spending
//! their coins, or by a link the holder states, for a step the blockchain
//! does not show. All are in the blockchain, and every one leads on to the
//! deposit. The result counts stated links apart from proven ones.
#![cfg_attr(feature = "guest", no_std)]
extern crate alloc;

use alloc::{vec, vec::Vec};

use jolt::UntrustedAdvice;

#[path = "../../bytes.rs"]
mod bytes;
#[path = "../../chain.rs"]
mod chain;
use bytes::Bytes;
use chain::{year, Chain, Reader, Tx};

/// An input whose coins are not explained.
const OPEN: u16 = u16::MAX;

/// Block times are only roughly in order. A stated link may not go further
/// back in time than this.
const CLOCK: u32 = 2 * 60 * 60;

/// Returns the number of transactions, origins, stated links and unexplained
/// inputs, the year of the oldest block and the deposited amount.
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
) -> (u32, u32, u32, u32, u32, u64) {
    let _ = binding;
    let chain = Chain { checkpoint, target };
    let mut input = Reader(&path.0);
    let count = usize::from(input.u16());
    assert!(count > 0 && count < usize::from(OPEN));
    let mut ids: Vec<[u8; 32]> = Vec::new();
    let mut times: Vec<u32> = Vec::new();
    let mut leads_on = vec![false; count];
    let (mut origins, mut stated, mut open, mut value) = (0, 0, 0, 0);
    for index in 0..count {
        let tx = Tx::read(&mut input);
        let mut latest = 0;
        if input.u8() == 1 {
            origins += 1;
        } else {
            let mut unexplained = 0;
            for (id, _) in &tx.outpoints {
                let from = input.u16();
                if from == OPEN {
                    unexplained += 1;
                    continue;
                }
                let from = usize::from(from);
                assert!(ids[from] == *id, "the transactions are not linked");
                leads_on[from] = true;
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
            // The recipient sees the deposit in the blockchain itself.
            assert!(tx.id == deposit, "the path misses the deposit");
            value = tx.outputs[vout as usize].0;
            leads_on[index] = true;
        } else {
            let time = tx.confirm(&chain, &mut input);
            assert!(
                time.saturating_add(CLOCK) >= latest,
                "a link goes back in time"
            );
            times.push(time);
        }
        ids.push(tx.id);
    }
    assert!(input.0.is_empty());
    assert!(
        leads_on.iter().all(|on| *on),
        "a transaction leads elsewhere"
    );
    let since = times.iter().min().map_or(0, |oldest| year(*oldest));
    (count as u32, origins, stated, open, since, value)
}
