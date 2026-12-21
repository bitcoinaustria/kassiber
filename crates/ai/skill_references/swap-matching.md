# Swap matching

When the user holds Bitcoin across Lightning, Liquid (LBTC), and on-chain
BTC wallets and moves funds between them, Kassiber treats those moves as
**swaps** — not as taxable disposals. The matcher pairs the two legs so
the carrying-value math applies and the user sees only the actual fee as
the real outflow.

## When to reach for it

- The user says "this Phoenix LN send and this Liquid receive are the same
  swap" or anything similar (peg, submarine swap, Boltz, Aqua, federation).
- The user has many LBTC↔BTC or LN↔Liquid pairs and wants to batch.
- A "swap" tag or note appears on transactions but the report still shows
  them as separate taxable disposals.
- Reports surface "Neu gain" / "Income receipt" on legs that the user
  insists were one swap.

## Fast paths

| User asks for... | First command |
|---|---|
| Compare execution prices, market prices and fees | `kassiber --machine transfers list --economics --limit 25` |
| Find swap candidates | `kassiber --machine transfers suggest` |
| Preview exact auto-pairs without writing | `kassiber --machine transfers bulk-pair --confidence exact --dry-run` |
| Auto-pair all exact, non-conflicted matches | `kassiber --machine transfers bulk-pair --confidence exact` |
| Pair two specific legs manually | `kassiber --machine transfers pair --tx-out <id> --tx-in <id> --kind submarine-swap --policy carrying-value` |
| Record a direct swap payout to an external recipient | `kassiber --machine transfers payouts create --tx-out <id> --payout-asset BTC --payout-amount <btc> --payout-fiat-value <fiat> --policy carrying-value` |
| Soft-delete a pair (audit row stays) | `kassiber --machine transfers unpair --pair-id <id>` |
| Dismiss a false-positive candidate for 90 days | `kassiber --machine transfers dismiss --tx-out <id> --tx-in <id> --reason "not a swap"` |
| See which pairs are dismissed and until when | `kassiber --machine transfers dismissals list [--include-expired]` |
| Undo a dismissal | `kassiber --machine transfers dismissals delete --id <dismissal-id>` (or `--tx-out <id> --tx-in <id>`) |
| Total swap fees by year | `kassiber --machine reports tax-summary` — read the rows with `row_type=swap_fees_year` / `swap_fees_total` |

After every `transfers pair`, `transfers payouts create/delete`,
`transfers bulk-pair`, `transfers unpair`, `transfers dismiss` or
`transfers dismissals delete`, re-run `kassiber --machine journals process` before trusting any report.

## Confidence ladder

`transfers suggest` emits `exact` and `strong` confidence bands; they
have different review requirements.

- **`exact`** — a deterministic whole-row link, safe to bulk-pair only when
  non-conflicted. Examples are: a native-adapter or witness-proven payment hash
  with unique 1:1 cardinality, the same Bitcoin network domain, and compatible
  whole-row amounts; an HTLC refund with
  one witness-proven canonical funding outpoint and amount coverage; provider
  evidence with a unique 1:1 key, canonical route txids, and
  explicit integer-msat principal amounts covering both complete rows, with no
  contradictory provider/id/flow/status/route aliases; or an
  ownership-graph proof whose canonical transaction scope and amounts cover the
  rows exactly.
- **`strong`** — useful but incomplete review evidence: route-only provider
  metadata, legacy/batched script hashes, amount-compatible ownership receipts,
  or different-wallet time + amount matches within the default 24h / fee band.
  Always inspect these manually; they are excluded from default exact bulk-pair.

`conflicts > 0` means two or more candidates share a leg. Each
candidate carries `conflict_set_id` plus `conflict_size` — the
cluster's cardinality stamped at match time over the FULL candidate
set. Bulk-pair, rule auto-apply, and the review surfaces all gate on
`conflict_size > 1`, so a cluster split across filters (for example the
swap vs transfer tabs, or an `asset_pair` filter that hides one
sibling) still blocks every member from bulk actions. Resolving a
conflict is manual: pair the correct candidate from the row (pairing
consumes its legs, so the losing siblings disappear on the next
suggest) or dismiss the wrong ones.

Zero or few candidates does not mean nothing is left to pair. `suggest` (and
`review_context`) return profile-wide `exclusions` counted before filters:
`excluded_by_active_pair` (legs already in a reviewed pair, see
`transfers list`), `excluded_by_dismissal` (dismissed pairs, see
`transfers dismissals list`; a dismissal suppresses that exact pair only and
`transfers dismissals delete` undoes it), and `excluded_already_journaled` (legs the journal books as
deterministic self-transfers, see `journals transfers list`).

Leg references take the full transaction id. A raw txid resolves only when
one row carries it; CoinJoins and batched deposits share a txid across rows,
and the error `ambiguous_reference` lists every candidate. Use the intended
row's full id, or qualify the txid as `<txid>:<wallet id or label>`,
`<txid>:in|out`, or `<txid>:<wallet>:<in|out>`. Prefixes never resolve.

## What the matcher does NOT do

- It never hardcodes Liquid federation addresses. Peg detection is
  purely heuristic (asset + direction + amount + time window) plus the
  exact-hash path for submarine swaps.
- It does not surface deterministic same-asset self-transfers in the review
  queue. One canonical `(chain, network, txid, consensus asset identity)` scope with exact owned
  principal/fee evidence belongs to the journal self-transfer path instead.
  Arbitrary provider/import `external_id` values are never physical identity.
  Run `kassiber --machine journals transfers list` after processing to
  audit those moves.
- It never authors a reviewed pair without explicit user opt-in (CLI flag,
  consented daemon action, or rule the user created). Journal processing also
  interprets complete, solo native HTLC claim/refund evidence directly, without
  creating authored pairs. That path requires current chain-observer authority
  or source-qualified node evidence on both endpoints and respects occupied
  anchors and active dismissals after checking the full evidence population.
- It never silently overrides pair-policy validation. Bitcoin ownership and
  matching are country-neutral; only after a link is proven does the profile's
  tax policy decide whether an unlike-asset conversion can carry value.

## Failed swaps and refunds

A swap that fails (the Lightning payment can't be made, the invoice
expires) is swept back on-chain through the HTLC's CLTV timeout branch.
It shows up as two transactions with **different** txids: an outbound
**lockup** to the swap HTLC, and a later inbound **refund** that returns
the asset minus on-chain fees. Economically nothing was disposed of —
the only cost is the miner fees. Left unpaired, the lockup books as a
phantom SELL and the refund as a phantom BUY.

Two pieces handle this:

- **Pairing is allowed, even same-wallet.** The refund normally returns
  to the funding wallet, so same-wallet same-asset pairs are accepted.
  Pair the send and refund with `--kind swap-refund --policy carrying-value`
  (any same-asset profile — this is a self-transfer, not a cross-asset
  swap, so it does not need an Austrian profile). The round trip books as
  a transfer that realizes only the fee delta; no disposal.

  ```
  kassiber transfers pair --tx-out <lockup-id> --tx-in <refund-id> \
    --kind swap-refund --policy carrying-value
  ```

- **Automatic detection from chain data.** When BTC/Liquid descriptor
  sync (Esplora / Electrum / Bitcoin Core RPC) sees an inbound transaction spending a
  Boltz v1 HTLC via the refund (timeout) branch, it records the funding
  txid it spent on `transactions.swap_refund_funding_txid`. The matcher
  pairs that refund to the outbound leg in that canonical funding route and
  surfaces it as an **exact** `swap-refund` candidate only when one refund input
  witness proves the funding outpoint and whole-row amount coverage is unique
  (method `htlc_refund`) — same-wallet
  and outside the time window included. Txid-only legacy evidence stays strong.
  Filter to just these with `transfers suggest --method htlc_refund`.

  Complete native exact refunds are also interpreted automatically by journal
  processing when quantities conserve and fee timing is representable. A
  positive principal shortfall across dates retains the targeted
  `native_transition_fee_timing_unresolved` hold. Manual pairing or a price
  override does not supply the missing in-transit custody and fee timeline.
  Imported or incomplete evidence remains available for explicit
  `transfers bulk-pair`, a rule, or a user-reviewed component.

Coverage limits: the link needs on-chain witness data, so it covers
chain-synced Boltz v1 P2WSH HTLC refunds. CSV/exchange imports and Boltz
v2 Taproot cooperative refunds carry no usable witness proof. The matcher can
recover older native refund links from preserved witnesses; otherwise a new
wallet sync may provide missing evidence. Bitcoin Core replays wallet history
once when its graph-normalization version changes. Rows still lacking native
proof fall back to suggestions or manual `swap-refund` review.

## Direct swap payouts

Use `transfers payouts create` when there is no owned inbound leg because
the swap provider paid a recipient or exchange directly. This records the
reviewed source outbound, target asset amount, external payout id,
counterparty, fiat payout value, policy, and swap-fee delta without
creating a fake recipient wallet. `--payout-occurred-at` takes only an
RFC3339 time such as `2025-09-01T12:00:30Z` and is stored in UTC; without
it the payout books at the outbound's time.

The direct payout review model is not Austrian-only: when
`payout_fiat_value` is present, it becomes the reviewed proceeds for the
taxable reviewed source allocation only. A partial payout never prices the
unreviewed residual; that part needs its own admissible transaction pricing. That lets privacy-preserving provider payout
flows preserve the actual sale value even when no owned inbound leg exists.

Reviewed BTC ↔ LBTC rail changes may carry value on every profile while the
Bitcoin-rail setting is enabled. Austrian policy additionally supports
reviewed carrying-value treatment for other eligible crypto conversions.
Detection and payout evidence remain country-neutral; tax treatment is applied
only after the route is proven.

## Closing multi-wallet gaps

Use `transfers components plan --action create` for 1:N, N:1, N:M,
multi-hop migrations, or missing intermediate wallets. Represent missing owned
custody with `untracked_wallet`; genuine N:M requires explicit allocations. When the owner says
a withdrawal of any asset (ETH as well as BTC) went to an own wallet
Kassiber does not track, the value stays there: source leg = the complete
debit, a `fee` leg, and a `retained` leg with `untracked_wallet`, the asset
and `notes: "reviewed_residual:retained_custody"`. That is no disposal.
The equivalent chat workflow is `ui.transfers.components.list`, followed by a
`ui.transfers.components.plan` call and a separately
consented final write carrying that preview's `expected_input_version`.
When an anchor already belongs to an active component, the plan fails with
`active_transaction_membership_conflict` and a `remediation` naming that
component: if its interpretation is wrong, plan `action: "revise"` with its
`component_id`, the corrected `spec` and `activate: true` (the same anchors are
allowed; the old revision is superseded atomically), or `action: "supersede"`
to retire it. `undo` restores a superseded revision as a draft and `activate`
activates a draft. Each is a plan followed by a consented apply.
Activate the complete component only after every imported anchor is covered and
quantity/conversion conservation passes atomically. An unknown intermediate
wallet is missing evidence, not a network reset: known main/test/regtest/signet
domains must agree across the complete route, including separately authored
components that reuse the same placeholder. Source allocations must not occur
after their sinks.

## Comparing purchases, sales and swaps

Use `ui_transfers_list` with `{"economics":true,"limit":25}`. Continue with
`offset` equal to the returned `next_offset` until null. Compare the returned
`snapshot` before combining pages or using an annual drilldown. It covers
`input_version`, `wallet_search.graph_revision`, journal publication and the
benchmark quotes used by the comparison. On mismatch, discard the page and start
again at offset zero without the annual filter. Select the group again from
the new summary. To inspect one group, pass its zero-based position in
`annual` as `annual_index` (CLI `--annual-index`). Keep that index while
paging and check that the group still matches. Read `annual` once for all
pages. Use each event's `route_index` to select a possible path from the
same response's `routes`. Follow `next` IDs for branches. Preserve
`truncated`, `open_before`, `open_after` and `route_open` when explaining
gaps. Treat the steps as leads. They can span pages and filters. Never
count them as extra trades or allocate lots from a proposed path.

A `wallet_path` event suggests a missing wallet between two local Bitcoin
movements. Read `balances_msat` in order. Each hop is an observed spend.
Mention competing explanations and incomplete coverage (`wallet_search.limited`).
Do not infer ownership, the number of wallets, fees or basis. Ask for
evidence before proposing a custody bridge.

Preserve the asset and currency of each comparison. Distinguish the
execution rate from the effective rate after fees. A positive premium
means paying more for a purchase or receiving more for a sale. For an
exchange of unlike assets, compare the market values of the two legs in
book currency. Mark estimates and leave missing prices unknown. Price
differences can include timing and spread. Never book them as fees or
use them to infer realized gains or ownership.

## Swap fees as the real outflow

Carrying-value swaps preserve principal — the only thing that leaves
the user's custody is the fee delta between the two legs. The matcher
computes that delta once at pair time and persists it on
`transaction_pairs.swap_fee_msat`; direct payout reviews persist the
same delta on `direct_swap_payouts.swap_fee_msat`. Surfacing this
number is the "what actually left your custody" framing the user
typically wants.

- `kassiber --machine transfers suggest` exposes `swap_fee_msat` and
  `swap_fee` (BTC float) on every candidate.
- `kassiber --machine transfers list` shows the persisted fee on every
  active pair.
- `kassiber --machine reports tax-summary` aggregates per-year and
  grand total into rows with `row_type=swap_fees_year` and
  `row_type=swap_fees_total`.

A negative `swap_fee_msat` is an anomaly (the inbound exceeded the
outbound). The matcher rejects those candidates in the strong heuristic
band; if you see one persisted, the pair was created manually with the
wrong legs — unpair and re-pair.

## Auto-pair rules

When the same swap shape repeats, the user can promote it to a rule:

```
kassiber transfers rules create \
  --name "Phoenix to Liquid" \
  --predicate '{"out_wallet_kind":"phoenix","in_wallet_kind":"descriptor",
                "in_asset":"LBTC","max_fee_pct":0.01,
                "min_confidence":"strong"}' \
  --kind submarine-swap \
  --policy carrying-value
```

Rules auto-apply to solo (non-conflicted) candidates that match every
non-empty predicate field. Conflict clusters are never auto-paired —
the user always disambiguates. Preview with `transfers rules apply --dry-run`,
then apply with `transfers rules apply`;
list with `transfers rules list`;
toggle with `transfers rules enable|disable --rule-id <id>`; delete
with `transfers rules delete --rule-id <id>`.

## Saved review-queue filters

`views {list,create,delete}` persists filter snapshots scoped to a
surface (the matcher uses `swap_candidates`). The UI renders these as
header chips so heavy users can switch between "Boltz pegouts" and
"Phoenix LN→Liquid awaiting review" with one click.

## Boundary with the tax engine

- Kassiber owns the country-neutral evidence graph: ownership detection,
  confidence scoring, conflict clusters, fee evidence, dismissal lifecycle,
  and rule application.
- The tax engine owns same-asset moves (booked as `transfer_out` and
  `transfer_in` legs, with a `transfer_fee` entry for a fee) and
  disposal-category bucketing. Kassiber's generic policy can carry reviewed
  BTC ↔ LBTC Bitcoin exposure while enabled; the engine's Austrian rules
  additionally handle eligible other reviewed multi-asset carry treatment.

## HTLC payment-hash extraction

Where the matcher's exact-match path applies:

- **Phoenix CSV imports** — every Lightning row already exposes
  `payment_hash` in the source. The importer promotes it to
  `transactions.payment_hash` so the matcher can use it directly.
- **BTC + Liquid descriptor sync (esplora / electrum)** — the parser
  opportunistically extracts a preimage from claim-tx witnesses and
  records the resulting `payment_hash` only when the transaction has exactly
  one input and that claim names a canonical funding outpoint, with
  `payment_hash_source = "chain_script_unique_outpoint"`. Boltz v1 P2WSH
  HTLCs are covered (both submarine and reverse variants). Batched claims and
  legacy unversioned `chain_script` rows remain strong/manual evidence; they
  never become exact whole-row matches by selecting the first witness.
- **Boltz v2 Taproot cooperative spends** reveal nothing on-chain
  (key-path Schnorr signature only), so those swaps fall through to
  the heuristic match by physics, not by deferral.
- **Failed-swap refunds** take the HTLC timeout branch and reveal no
  preimage, so there is no `payment_hash`. Sync instead records the
  funding txid the refund spent on `transactions.swap_refund_funding_txid`.
  Exact promotion additionally requires one witness-proven input and full-row
  amount coverage; txid/outpoint metadata alone stays strong (see
  [Failed swaps and refunds](#failed-swaps-and-refunds)).

LND and Core Lightning already feed source-qualified payment hashes into this
boundary; future NWC or other Bitcoin-layer adapters must emit the same typed
identity, amount, conservation, and evidence-grade facts rather than adding
country-specific matching logic.
