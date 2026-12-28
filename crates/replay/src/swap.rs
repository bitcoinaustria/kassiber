//! Swap provider evidence a `raw_json` may carry, as the provider matcher
//! reads it (`custody/src/interpretation/matcher/providers.rs`): provider
//! names, swap flows and statuses. Each parser recognizes a known spelling
//! (as written, upper- or lower-cased) and prints that constant again;
//! anything else is pseudonymized by the caller, which keeps equal values
//! equal.

/// Provider names: the matcher folds every spelling containing `boltz` or
/// `bullbitcoin` (or exactly `bull`) to one provider.
const PROVIDERS: &[&str] = &[
    "boltz",
    "Boltz",
    "boltz-exchange",
    "boltz_exchange",
    "Boltz Exchange",
    "bullbitcoin",
    "BullBitcoin",
    "bull-bitcoin",
    "bull_bitcoin",
    "Bull Bitcoin",
    "bull",
    "Bull",
    // Bull Bitcoin's wallet CSV import stamps this source; the network gate
    // reads it exactly (custody/src/gates/network.rs).
    "bullbitcoin_wallet_csv",
    // BTCPay Bark wallet sync stamps this source (custody/src/graph.rs,
    // interpretation/bark.rs).
    "btcpay_bark_wallet",
    // Wasabi history selects the offline wallet-leg checks.
    "wasabi_gethistory",
];

/// Swap flows the matcher's `kind` and `flow` read.
const FLOWS: &[&str] = &[
    "chain",
    "chain-swap",
    "chain_swap",
    "chainswap",
    "reverse",
    "reverse-swap",
    "reverse_swap",
    "reverse-submarine",
    "reverse_submarine",
    "reverse-submarine-swap",
    "reverse_submarine_swap",
    "submarine",
    "submarine-swap",
    "submarine_swap",
    "refund",
    "swap-refund",
    "swap_refund",
    "failed-swap-refund",
    "failed_swap_refund",
    "send-onchain",
    "offboard",
    "onchain-send",
    "onchain-receive",
    // Coinbase's deposit and withdrawal types, which custody reads for its
    // off-chain moves and stored-row repairs (amount_time.rs).
    "send",
    "receive",
    "exchange_deposit",
    "exchange_withdrawal",
    "pro_deposit",
    "pro_withdrawal",
    "prime_withdrawal",
];

/// Swap statuses: Boltz's event names and the generic ones providers use.
const STATUSES: &[&str] = &[
    "swap.created",
    "swap.expired",
    "swap.refunded",
    "invoice.set",
    "invoice.pending",
    "invoice.paid",
    "invoice.settled",
    "invoice.failedToPay",
    "invoice.expired",
    "transaction.mempool",
    "transaction.confirmed",
    "transaction.claim.pending",
    "transaction.claimed",
    "transaction.refunded",
    "transaction.failed",
    "transaction.lockupFailed",
    "transaction.server.mempool",
    "transaction.server.confirmed",
    "pending",
    "confirmed",
    "completed",
    "complete",
    "settled",
    "claimed",
    "refunded",
    "refund",
    "failed",
    "expired",
    "final",
    "finalized",
    "success",
    "succeeded",
];

fn known(values: &[&str], text: &str) -> Option<String> {
    values.iter().find_map(|value| {
        [
            (*value).to_owned(),
            value.to_ascii_uppercase(),
            value.to_ascii_lowercase(),
        ]
        .into_iter()
        .find(|spelling| spelling == text)
    })
}

pub fn provider(text: &str) -> Option<String> {
    known(PROVIDERS, text)
}

/// Coinbase's movement types and settled status, which custody reads
/// stripped and lowercased (amount_time.rs `coinbase_repair`, the
/// `off_chain` Coinbase arm): any spelling of them projects to the value
/// custody compares, so the bundle decides as the book did.
const COINBASE_FLOWS: &[&str] = &[
    "send",
    "receive",
    "exchange_deposit",
    "exchange_withdrawal",
    "pro_deposit",
    "pro_withdrawal",
    "prime_withdrawal",
];

fn folded(values: &[&str], text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    values
        .iter()
        .find(|value| **value == text)
        .map(|value| (*value).to_owned())
}

pub fn flow(text: &str) -> Option<String> {
    known(FLOWS, text).or_else(|| folded(COINBASE_FLOWS, text))
}

pub fn status(text: &str) -> Option<String> {
    known(STATUSES, text).or_else(|| folded(&["completed"], text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_spellings_are_printed_again_and_nothing_else_parses() {
        assert_eq!(provider("BOLTZ").as_deref(), Some("BOLTZ"));
        assert_eq!(flow("Reverse_Swap"), None);
        // Coinbase's types and settled status, as custody folds them.
        assert_eq!(flow(" Send ").as_deref(), Some("send"));
        assert_eq!(status(" Completed").as_deref(), Some("completed"));
        assert_eq!(status(" Pending"), None);
        assert_eq!(flow("reverse_swap").as_deref(), Some("reverse_swap"));
        assert_eq!(
            status("transaction.claimed").as_deref(),
            Some("transaction.claimed")
        );
        for text in ["", "boltz.private.example", "alice", "transaction.claimed "] {
            assert_eq!(provider(text), None);
            assert_eq!(flow(text), None);
            assert_eq!(status(text), None);
        }
    }
}
