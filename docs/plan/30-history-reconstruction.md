# 30. Reconstruct missing history

**Proposed plan F.** Start with a local candidate search for one missing
P2P purchase. The reconstruction owner owns candidate generation and the
review handoff. A owns intake, C exact prices, D hypothesis grouping and
E private claims. Keep manual investigation available without any model.

## Current boundary

The [read-only P2P comparison](../reference/bank-statements.md#compare-a-missing-p2p-trade)
implements the initial F0–F2 investigation. It includes manual entry,
transient CLI and desktop row selection, existing bank lines, local premium previews
and conservative exclusions across rails. When the payment is unavailable,
an approximate date and direction can locate candidate movements. A cached
quote supplies an advisory market value. A separate review now records
minimal selected facts, supports one approval for up to 250 eligible payments
and provides annual premium coverage. Estimates can be withdrawn and have
no accounting effect. **Transactions → Matches** now places these alongside
exchange trades and linked transfers. The [economic comparison](../reference/daemon.md#transfer-pairs-and-exchange-economics)
connects existing events across wallets and rails using exact same-wallet
movements within 24 hours per hop. It also shows isolated splits and merges,
stops at competing matches and compares known end amounts on linear paths.
For unlinked Bitcoin movements the [missing-wallet search](../reference/local-chain-analysis.md#missing-wallets-in-matches)
can also trace one to three exact spends between known endpoints across
longer periods. These paths remain advisory. Broader intermediary discovery,
shared allocations and unresolved intermediary review remain open for F3–F4.

[Bank statement matching](../reference/bank-statements.md#matching-and-review)
already supports a unique outgoing payment and an existing inbound BTC buy
with a known matching fiat value. A user who lost the trade export may have
only a bank debit and an unexplained receipt. **Match payment** handles that
case. Preserve the existing exact matcher, rejected pairs and evidence-only
semantics. Reuse [custody components](../reference/custody-components.md)
and [resolution](../reference/custody-resolution.md) for missing wallets,
shared transactions and reviewed allocations.

## Work packages

1. **F0 — Candidate search.** Given a selected outgoing payment and a bounded
   time range, list compatible unexplained receipts by rail, amount, dates,
   fee information and available local price. Mirror the direction for sales.
   Separate booking date from settlement time. Show counterexamples, missing
   prices and competing candidates. Flag existing allocations, likely own
   transfers, linked round trips, rejected links and shared payouts. Never
   silently reuse a payment. Start with one-to-one candidates. Leave split
   and merged cases for explicit allocation.
2. **F1 — Minimal intake.** Support manual fiat payments and reviewed row
   selection from supported statements. The current attachment flow retains
   the whole statement [outside SQLCipher](../reference/privacy-and-security.md#bank-statements).
   Explain that before saving. For the new minimal route persist only
   chosen normalized facts and scoped source references. Exclude the file,
   unrelated lines, account identifiers, balances and free-form banking text.
   Test retention in backups, undo and AI views. A routes the file here.
3. **F2 — Confirm economic facts.** Preview the payment, actual acquired
   quantity, fees, dates, currency and exceptions. For EUR 1,000 and 0.020
   BTC without separate fees, show EUR 50,000/BTC. Against EUR 47,000/BTC
   the premium rounds to 6.38%. Label benchmark source, time and quality.
   A missing benchmark leaves the premium unknown. Show premiums by platform
   and year only for comparable trades with explicit fee treatment and coverage.
   The owner confirms the economic event through the normal book workflow.
   Link evidence separately and offer a distinct E claim. A bank match alone
   supplies no basis, identity verification or ownership.
4. **F3 — Missing wallets.** Begin with known outbound and inbound rows
   connected through a locally observed intermediary. Compare alternative
   explanations including a merchant, exchange or joint spend. Show the
   actual path, gaps and reasons to stop. Offer dismiss, inspect, review a
   historical custody bridge or later reconcile with a recovered wallet.
   A name never activates a bridge. Deeper searches require the existing
   explicit [acquisition flow](../reference/local-chain-analysis.md#expanding-local-observations).
5. **F4 — Multiple rails.** Reuse the [Bisq escrow ledger](../exchanges/bisq.md)
   to separate a returned deposit from a purchase. Test mediated exceptions,
   Lightning, Liquid, exchanges and opaque round trips. Keep unknown values
   and dates unresolved. Apply existing payment-hash and allocation checks.
   Review the economic nature of each conversion separately. No assumed
   tax exemption, basis carry or privacy reset.

## Verification and delivery

D may rank candidates and group questions using minimized references. Provide
the same reasons and exclusions through CLI, daemon and desktop. Include a
plausible decoy, a tenfold typo, a second equal debit and a hidden Liquid
amount. On correction, rollback, undo, re-import and reopen, revalidate all
evidence-dependent proposals and decisions against current input. Surface
stale support and use existing review barriers where an economic fact depended
on it. An independent owner-entered fact must survive removal of an unrelated
attachment. Follow [plan 25 checks](25-smart-import.md#delivery-checks-for-all-eight-plans).
