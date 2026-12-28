# 12 — Bitcoin-backed loans (shipped: per-transaction loan marks)

Status: **shipped, minimal.** This supersedes an earlier facility-centric design
(provider presets, a custody/rehypothecation matrix, import on-ramps, liquidation
modelling, a Steuerberater export, a `/loans` screen). That design was explored,
built, and then **deliberately collapsed** to the one tax fact that actually
matters. The full facility sketch lives in git history if it is ever needed again.

## What ships

Kassiber supports two distinct Bitcoin loan shapes as per-transaction *marks*,
not a facility:

- A fiat loan with BTC posted as collateral. The collateral lock is **a non-event
  for tax**: the borrower still owns the coins, just encumbered. The fiat
  principal itself is outside Kassiber.
- A BTC-denominated loan. Borrowed BTC principal is also a non-event for tax:
  receiving principal is not income/acquisition of owned coins, and repaying
  principal is not a disposal of owned coins.

- **Mark an outbound `collateral_lock`** → BTC collateral posted for a fiat loan;
  the disposal is suppressed (the coins stay in the owned global pool).
- **Mark the returning inbound `collateral_release`** → BTC collateral returned;
  the acquisition is suppressed (the coins re-enter the pool they never really left).
- **Mark an inbound `loan_principal_received`** → borrowed BTC principal received;
  the acquisition/income event is suppressed.
- **Mark an outbound `loan_principal_repaid`** → borrowed BTC principal repaid;
  the principal is excluded from disposals. Enter any interest included in the payment.
- **Mark an outbound `loan_interest_paid`** → the payment consists entirely of
  interest. It uses the same valuation and country rules as a BTC spend.

## Payments with interest

Use the lender's breakdown for each payment. For a payment of 100,000 sats
including 2,000 sats of interest, with a separate 150 sat miner fee, record
`kassiber loans mark --txid <id> --as principal-repaid --interest-msat 2000000`.
Kassiber excludes the 98,000 sats of principal from disposals, books a 2,000 sat
spend, and handles the miner fee once. The result is the same when the wallet
reports the 150 sat fee inside its 100,150 sat debit. Use `--as interest-paid`
for a standalone interest payment. Omit the interest option for principal only.
Changing a mark replaces its breakdown. Check it with `loans list` and rebuild
journals before reporting. No schedule, deduction or price is inferred.

A lock/release round-trip therefore nets to zero and preserves the original basis
**and acquisition date** (Alt/Neu by date, not a hold period — covered by the
Altvermögen round-trip test).

## Why a mark, not a facility

The chain carries no loan semantics for any provider, and custody type /
rehypothecation / interest schedule / liquidation mechanics do not change the
default booking (a lock is not a disposal regardless). All of that was advisory
scaffolding around a single per-transaction classification — so it was removed.
Keeping it would have been a large, provider-coupled surface that rots when a
provider flips custody, for no change to the numbers.

## Liquidation (no modelling)

If collateral is seized and never returns, a real disposal happened — but watching
for it is the loan platform's job, not Kassiber's. The user **removes the mark**
and the outbound reverts to the normal disposal it always was (booked at that
transaction's date/value; override the tx pricing for a precise seizure-date FMV).
`loans list` shows outstanding marks in `open_locks`. A difference alone cannot
establish a fee, sale or liquidation. Monitor the loan on its platform.

## Booking a security deposit and its return

Open the outgoing BTC transaction in **Transactions → Classify**. Post
collateral for a new loan or choose an existing pledge to top up. A name is
optional and never selects a group. An active BTC movement qualifies
regardless of displayed type unless it is linked as a transfer or swap,
failed or opens a channel. A borrowed BTC mark can be changed to collateral
in the same review. Open the receipt to confirm its source.

**Classify** shows the chronological history and balance. Changing a
payment's assignment previews the effect on each affected group.
The desktop can correct a pledge, its top-ups and its returns together.
All affected returns must be funded in the resulting history before the
group of changes can be confirmed. Individual removal still supports
repairing excessive returns one at a time. The CLI can link
unassigned marks with `loans link`. Review partial returns in
any order. Each return must fit the balance at its timestamp and leave every
later balance nonnegative. A top-up must precede the return it covers.

The review can show a destination, a possible escrow address and a return.
It checks the exact spent output directly or through one cached intermediate
transaction, including a prefund with a separate fee-bump output. The path
does not identify the provider or prove ownership. The receipt can span
multiple outputs credited to the same wallet. A unique equal balance can be
a weaker hint when input data is missing. Conflicting or multiple inputs leave
the choice to the user without a suggestion. The user always confirms.
No platform credentials, imports, dedicated wallets or monitoring are involved.

## Architecture note (the one that mattered)

Encumbrance is **not** a synthetic RP2 exchange/account. RP2's availability gate is
per-`(exchange, holder)`; routing locked collateral through a separate
balance-bearing account re-introduces the "balance went negative" abort. Instead a
mark only *suppresses* the lock/release events — the lot never leaves the global
per-asset pool, so no per-account balance can go negative.

## Surface

- Storage: one row per mark in `loan_legs` (`transaction_id`, `role`, optional
  `loan_id`). A mark with interest also owns a `loan_repayments` row recording
  the payment net of network fees and its interest in msat.
  Optional names use local settings keyed by the book and stable loan ID.
  Reconciliation uses `loan_id` and asset to check [report readiness](../reference/tax.md#loan-collateral).
- Custody leaves collateral and principal out of the finalized tax projection.
  An eligible repayment with interest contributes just its interest slice at
  the payment's unit price, plus its network fee. Existing valuation and
  quantity barriers still apply.
- CLI: `kassiber loans mark|link|unmark|list`.
- Daemon: `ui.loans.{list,link,mark,unmark,review,apply}`.
- GUI: direction-specific actions in Classify, a book-wide BTC collateral
  overview and a period-sensitive open collateral filter in Transactions.
  Selecting a pledge opens its history in the transaction detail sheet.

## Resilience precursor (also shipped)

Independent of loans: a carrying-value swap whose leg was blocked in phase 1
(e.g. `insufficient_lots` on a self-custody round-trip mis-paired as a BTC↔L-BTC
swap) is quarantined as a *pair* by the engine's Austrian swap-link selection
(`tax-engine/core/src/ledger/swaplinks.rs`, a port of the frozen oracle's
`_select_at_cross_asset_swap_links`) rather than promoted to an `at_swap_link`
that would bypass the quantity gate and abort the whole multi-asset report. Regression:
`CarryPairPhaseOneBlockJournalTest.test_oversold_at_swap_leg_quarantines_pair_instead_of_aborting`
in `tests/test_austrian_classification.py`; contract in
[docs/austrian-handoff.md](../austrian-handoff.md).
