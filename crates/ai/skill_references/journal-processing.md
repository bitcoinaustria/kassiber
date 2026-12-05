# Journal Processing

Use this reference when the user wants tax calculations, journal entries, quarantine review, or transfer pairing.

## Processing order

Standard sequence:

```bash
kassiber wallets sync --wallet <wallet>
kassiber rates sync
kassiber journals process
```

Journal processing recognizes complete native HTLC claims/refunds automatically
when both endpoints are authoritative, quantities conserve, fee timing is
representable and the full evidence graph has no conflict. A positive principal
shortfall across dates remains `native_transition_fee_timing_unresolved`:
neither manual pairing nor a price override supplies the missing in-transit
custody and fee timeline. The book's policy is applied after matching. For
remaining BTC ↔ LBTC peg-ins / peg-outs, provider-only evidence or incomplete submarine routes,
inspect the candidates and review their meaning before relying on reports.

Re-run `kassiber journals process` after:

- imports
- wallet sync
- transfer pairing or unpairing
- exclusion changes
- note or tag changes that affect review flow
- rate overrides
- an upgrade that reports "journal calculation semantics changed": for example
  same-time lots now follow block height and file row order instead of row ids,
  so the rebuild may change gains where several lots share one timestamp

## Process journals

```bash
kassiber journals process
kassiber journals list
```

Use explicit scope flags if needed:

```bash
kassiber journals process --workspace project-satoshi --profile main
```

## Journal events

Inspect entries:

```bash
kassiber journals events list --limit 50
kassiber journals events list --wallet satoshi-liquid --asset BTC --entry-type disposal
kassiber journals events get --event-id <event-id>
```

`journals events list` supports:

- `--wallet`
- `--account`
- `--asset`
- `--entry-type`
- `--start`
- `--end`
- `--cursor`
- `--limit`

When scripting, use `--machine` and follow `next_cursor`.

Entry ids remain stable across rebuilds. A row's creation time records its last
write; unchanged rows retain it. A no-op rebuild still updates the processed
marker and expires explanation references, but does not by itself count as an
entry change in `ui.audit.changes_since_last_answer`.

## Quarantine

Prefer the portable review workflow for an investigation spanning several cases:

```bash
kassiber --machine review cases --limit 20
kassiber --machine review cases --limit 20 --cursor <next_cursor>
kassiber --machine --output review-plan.json review plan --operations-file operations.json --expected-input-version <input_version>
kassiber --machine review apply --artifact-file review-plan.json --idempotency-key <unique-review-key>
kassiber --machine review receipt --idempotency-key <unique-review-key>
```

Use `input_version` from cases, follow `next_cursor` until null, and inspect
transaction/evidence context before writing `operations.json`. Cases are the
rows to repair; a row that only waits on another case is not listed, because it
clears with that case. `waiting_count` counts those rows per case and in total. The file is an
array of typed operations, for example after verifying the stated invoice:

```json
[{"type":"price_override","transaction_id":"<transaction-id>","fiat_rate":"20000","reason":"Reviewed invoice evidence <evidence-id>"}]
```

A price operation requires exactly one of `fiat_rate` or `fiat_value`, as an exact
decimal string in the book's fiat currency (the cases' `fiat_currency`), plus an
audit reason. Convert a receipt in another currency first and say so in the reason.
A `price_currency_mismatch` case is a row priced in another currency than the
book's (its detail names both); only a price override in the book's currency
releases it, and Kassiber never converts the stored price. `exclude` requires `transaction_id` and a
reason establishing why the row belongs outside accounting. Never use exclusion
to hide missing evidence, a custody gap, or a transfer. `unpair` takes the
case's `pair.pair_id`, its `pair.pair_fingerprint` as `expected_fingerprint`,
and a reason that records the user's choice. Show
`pair_txids_differ` as a hint only: a hop through a wallet the book does not
track also has two txids. Propose an unpair only for a pair the user
explicitly confirmed is not one movement; pairs confirmed that way may share
one plan. Kassiber refuses an unpair (`review_case_changed`) whose pair was
revised (allocations included) or replaced since that reading, or no longer
holds its suspense case after the plan's other operations before it; read
the case again and ask the user again. `custody_component` wraps
an existing typed component planner request under `request` (`create`,
`revise`, `undo`, `activate`, `supersede`). When an interpretation was wrong,
supersede it and create the corrected one on the same anchors in the same plan,
or revise it. AI never activates a conversion component or attests its review:
those stay drafts for the owner. Unsupported repairs remain unresolved.

The same batch carries the other journal-meaning writes, so one approval
covers everything the user agreed to:

- `pair`: `out_transaction_id`, `in_transaction_id`, optional `pair_kind`,
  `policy`, `out_amount_msat` (cross-asset only), `residual` (see below),
  and a reason.
- `channel_close`: the Lightning wallet's closing row as
  `out_transaction_id`, the owned on-chain receipt of the sweep as
  `in_transaction_id`, optional `close_fee_msat` and a reason. It pairs them
  at carrying value and books the shortfall as attested network fees in one
  operation.
- `classify_pair_residual`: a held pair's `pair.pair_id`, its
  `pair.pair_fingerprint` as `expected_fingerprint`, `residual:
  "network_fee"` and a reason. It books the shortfall the pair left in
  suspense as network fees the user attests.
- `undismiss_pair`: the two legs and a reason; removes that dismissal.
- `dismiss_pair`: the two legs, a reason, `expires_in_days` 1 to 3650
  (default 90). Permanent dismissals stay on `transfers dismiss`. It also
  undoes an automatic exchange withdrawal transfer, which the lineage tool
  shows with the evidence reason `exchange_txid_exact` (an exchange row named
  the receipt's txid and exact amount; it is not a user review), or
  `exchange_recorded_counterpart` (an exchange row linked to a record of the
  user's, not to a wallet observation: an own wallet's file-imported row
  naming the same txid or the only exact amount-and-time match, or another
  exchange account's row; it proves only that the coins reached a wallet
  the user added). Propose it only when the user says the two rows are not
  one movement.
- `custody_gap`: `action` (`create`, `dismiss`, `revise`, `reopen`,
  `classify_residual` with `classification`, `network_fee` included),
  `gap_id`, and a reason.
- `kind_override`: an inbound kind (or null) for a non-quarantined inbound
  transaction outside an active custody review.
- `accept_coarse_prices`: a reason and optional `transaction_ids`. It accepts
  the daily or coarser price of `pricing_review_required` cases as it stands,
  bound to that exact price; a changed price is held again. Without ids the
  plan names every such case; a chat plan holds about 1000, so name batches
  of ids in a larger book. Propose it only after the user said the
  approximate prices are acceptable, and offer `price_override` for any price
  they want corrected instead.

A shortfall the user says was fees is booked with `channel_close` when a
Lightning channel was closed to their own on-chain wallet (its CSV row
states no fee), with `residual: "network_fee"` on `pair` for another
same-asset move, or with `classify_pair_residual` on a pair already held
with `reviewed_residual_suspense`. Prefer these to a hand-authored
`manual_bridge` component. Kassiber books exactly the shortfall (the debit
beyond the receipt and its observed fee) as a fee of the source's own asset
and rail, the same as an observed transfer fee; it refuses a pair of two
assets, a taxable or swap pair, a pair sharing a leg with another pair, a
pair with no shortfall, and one without a reason; `channel_close` also
refuses rows that do not fit (`channel_close_direction`, `_asset`, `_rail`,
`_chronology`, `_conservation`; read the hint and ask the user rather than
picking other rows). Never propose it without
the user saying the difference was fees; a missing wallet or an external
payment is not a fee. Cases do not list it among `supported_operations`.

Each operation runs against the book as the previous ones left it. Plan is the
what-if path: `before`/`after` carry per-year `tax` figures (realized gain/loss,
income, and for Austrian EUR books the Kennzahlen and indicative tax, withheld
while any report blocker remains) and `delta` lists the years that change.
Answer "what does this do to my taxes?" from a plan, never by estimating.

`legacy_pair_fee_allocation_review_required` names a historical pair whose fee
allocation needs review. Show the case's exact `repair.command` to the user:
`transfers update --pair-id <pair-id> --note "Reviewed complete debit and residual"`,
or unpair and pair the reviewed legs again. A simple pair can preview/apply
`repair_legacy_pair` through the local CLI review workflow. AI cannot author
that revision; never replace it with exclusion or automatic unpairing.

`bisq_trade_review_required` holds the transactions a held Bisq trade's exports
name; the case's `bisq_trade` gives the trade id, status and `hold_reason`.
Ask the user what the trade actually moved (a mediated or arbitrated payout
differs from the contract) before proposing a `custody_component`; offer
`exclude` only for a row that is not theirs. Never treat the deposit as a sale.

`synthetic_import_duplicate_review_required` identifies held ID-less CSV rows.
Every active member is held; Kassiber selects no survivor. The case's
`import_duplicate.hold_reasons` say why: `cross_import_excess` (rows across
imports exceed any single export's count), `refilled_excluded_copy` (a newer
import's row took the place of a copy the user excluded, listed in
`refilled_excluded_transaction_ids`), or `pre_batch_excess` (every row predates
import batches, and rows stored in different seconds count as separate imports;
one import that crossed a second boundary is a known false hold).
Compare the source exports with the user before using `metadata exclude` for
the copies they identify. Genuine identical repeats in one export are retained.
If the user confirms every held row is a separate trade, the case offers
`confirm_distinct_import_rows` with its `group_fingerprint`; that confirmation is
local CLI only and AI cannot author it. For a refill, tell the user first that
confirming distinct trades counts the transaction they excluded again through
the new row. Never exclude a row the user has not identified as a copy.

In chat use `ui.review.cases`, inspect `ui.transactions.review_context` and
`ui.transfers.review_context`, then `ui.review.plan`. Explain the returned
before/after effects and tax delta and obtain per-call consent for
`ui.review.apply`, passing the artifact unchanged. Pairs, dismissals,
component revisions, custody-gap actions and kind overrides need full agent
access. The default CLI `core` profile and built-in chat both
advertise this bounded review pack for quarantine questions. Planning is read
only; applying atomically rechecks scope/version/effects, writes, rebuilds, and
stores a durable receipt. Read `ui.review.receipt` after an uncertain response
before retrying with the same idempotency key. A `verified` receipt means the
planned effects were reproduced; inspect `verification.report_ready` and remaining
quarantine before claiming resolution. A stale artifact needs a new plan.

No new background agent or automatic continuation is implied: at a tool/token
budget limit or cancellation, report what was inspected, `next_cursor`, unresolved
evidence, and any receipt/idempotency key needed for the next turn. Re-read cases
if its cursor expires. Do not increase the budget instead of checking an uncertain
write. Selected redacted local facts can reach the configured provider; native
custody-gap/lineage tools are unavailable when agent access is restricted. Portable AI plans reject
path/URL/secret-bearing free text rather than changing a digest-bound artifact;
refer to local evidence IDs. Explicit CLI files retain their exact content.

The older single-row commands remain available:

```bash
kassiber journals quarantined
kassiber journals quarantine show --transaction <transaction-id>
kassiber journals quarantine resolve price-override --transaction <transaction-id> --fiat-rate <rate>
kassiber journals quarantine resolve exclude --transaction <transaction-id>
kassiber journals quarantine groups [--group-id root:<transaction-id>] [--cursor <cursor>]
kassiber journals quarantine resolve exclude --group-id root:<transaction-id> --reprocess
kassiber transactions verify --transaction <transaction-id-or-txid>
```

`journals quarantined` has no pagination or `--limit`; `ui.journals.quarantine`
pages with `limit`/`offset` within the chosen `scope`: `"attention"` lists the
root causes plus any downstream row whose root cannot be named, `"waiting"`
the rows that follow a named root, and `"all"` (the default) both. Every row carries `category`,
`blocks_reports`, `is_downstream`, `root`, `group_key`, `evidence` and ordered
`actions`, and the summary groups rows by root cause, counts
`attention_count`/`waiting_count`, reports `freshness` and lists
`assumptions` (presumed disposals and kind-less receipts booked as purchases).
Explain the root cause first and count causes, not rows: a `downstream` row
clears when its `root` is resolved, and excluding it never fixes anything. A
`review_pair` action means a pair left part of its amount in suspense.
When the user says the difference was close or sweep fees, offer
`classify_pair_residual` (above) instead.
`pair_txids_differ` or `pair_receipt_before_spend` is a hint to show the user,
not proof the pair is wrong: a hop through a wallet the book does not track
also has two txids, and unpairing it books a disposal plus a new acquisition.
Propose unpairing a pair only after the user explicitly confirms that pair is
not one movement. Name the wallet or evidence the user has to
provide from `evidence`, and do not present an assumption as proven. The
individual AI tool `ui.journals.quarantine.resolve` repairs reviewed prices or
explicit exclusions.

For counts, read `ui.journals.quarantine.groups` rather than summing pages: it
returns whole-book counts and per-asset msat totals by reason and by root
group, and pages one group's members with a cursor (`quarantine_cursor_stale`
means the quarantine changed; read again). Each payload's `definitions` says
what its counters count. `ui.journals.quarantine.resolve` with a `root:`
`group_id` acts on that root; report its `dependents_cleared` and
`quarantine_delta` (including `newly_quarantined`) rather than assuming the
whole group cleared. A result with `status: "unavailable"` and null figures
means journals must be processed first, not that nothing is booked.

`ui.transactions.verify` compares a transaction with its stored chain graph:
conservation (inputs minus outputs against the recorded fee) and each owning
wallet's imported leg. `mismatch` with `missing_imported_leg` or
`amount_differs` points at an import that dropped or misbooked a leg;
`unverifiable` means no raw graph is stored, not that the row is correct. Its
per-output `keychain` (`receive`/`change`/`unknown`) separates a receipt from
change only when the owning wallet's branch is known.
After custody mutations outside `ui.review.apply`, run `ui.journals.process`
and reread quarantine/report blockers; an applied component alone does not
mean the book is resolved.

Clear quarantine state only when the workflow truly calls for it:

```bash
kassiber journals quarantine clear --transaction <transaction-id>
```

## Transfers

Manual transfer pairing is available when auto-detection misses a self-transfer:

```bash
kassiber journals transfers list
kassiber transfers list
kassiber transfers pair --tx-out <txid-or-external-id> --tx-in <txid-or-external-id> --kind manual --policy carrying-value
kassiber transfers unpair --pair-id <pair-id>
kassiber transfers pair --tx-out <id> --tx-in <id> --residual network_fee --note "Channel close and sweep fees"
kassiber transfers update --pair-id <pair-id> --residual network_fee --note "Channel close and sweep fees"
```

`--residual network_fee` books a same-asset pair's shortfall (the debit
beyond the receipt and its observed fee) as network fees the user attests,
for example a Lightning channel close swept to an own wallet whose row
states no fee. It needs `--note` and refuses when there is no shortfall.

Use `journals transfers list` to inspect the current computed transfer audit directly. It surfaces same-asset transfer matches with exact sent / received / fee amounts, plus any stored cross-asset pair links, so you do not need to infer pairing from `journals process` counts or from journal rows.

Same-asset carrying-value pairs are supported. Reviewed BTC ↔ LBTC rail changes may carry value on every profile while `bitcoin_rail_carrying_value` is enabled. Austrian policy additionally supports reviewed carrying-value treatment for other eligible crypto conversions. Cross-asset `--policy taxable` pairs stay on the normal SELL + BUY path.

Auto-detection is intentionally conservative: Kassiber only auto-pairs
rows with canonical scoped transaction identity, owned script/outpoint evidence,
or source-qualified Lightning evidence. Arbitrary provider/import ids never
establish ownership. For BTC ↔ LBTC swaps, review the surfaced pair or create
an explicit custody component when the route is incomplete.

Use `transfers components plan --action create` for 1:N, N:1, N:M,
multi-hop migrations, or missing intermediate wallets. Represent missing owned
custody with `untracked_wallet`; genuine N:M requires explicit allocations. When the owner says
a withdrawal of any asset (ETH as well as BTC) went to an own wallet
Kassiber does not track, the value stays there: source leg = the complete
debit, a `fee` leg, and a `retained` leg with `untracked_wallet`, the asset
and `notes: "reviewed_residual:retained_custody"`. That is no disposal.
Activate only after exact anchor coverage and conservation pass atomically.
In chat, use `ui.transfers.components.list` to avoid duplicating reviewed state,
then `ui.transfers.components.plan` before asking
for consent to write the final component set with the returned
`expected_input_version`. To replace a wrong active interpretation, plan
`action: "revise"` (same anchors allowed, `activate: true`) or
`action: "supersede"` on the component an error's `remediation` names.

A failed tool result carries `reason` (the error code), `message`, and, where
Kassiber knows it, `remediation`: `action`, `target` (full ids), `tool` (the
function that takes the step, or null), `arguments_hint`, and `desktop_only`
(only the user can take it in the desktop). Follow it instead of guessing the
target; an `arguments_hint` still needs the usual plan and consent.

If `kassiber --machine journals transfers list` reports
`summary.cross_asset_pairs: 0`, no cross-asset swap pair is active yet.
Do not describe Austrian carry-value as already paired, already reflected in
holdings, or already visible in reports until a pair exists and journals are
reprocessed.

Timing and amount similarity can help identify candidate peg-ins / peg-outs,
but those heuristics are only for review. They do not create a pair on their
own.

## Missing user input

When local evidence is insufficient, call `ui.review.request_input` using current
`ui.review.cases` case IDs and `input_version`. Choose `connect_wallet`,
`import_history`, or `attach_evidence` and explain the specific missing facts
in one or two short sentences: what is missing and why it matters. Use wallet
names and meaningful dates or amounts; omit internal IDs, schema fields and
diagnostic codes. The card supplies the action. End with a brief explanation
instead of repeating a menu of setup instructions or the full investigation.
For `attach_evidence`, select exactly one case. The user-selected file becomes a
durable attachment on that transaction; local analysis uses the same managed
copy. Saving the attachment does not approve its contents or alter accounting.
This read-only tool returns a scoped handoff to an existing local input dialog;
it neither imports data nor approves an accounting interpretation. The
explanation is advisory text, not evidence. Do not include private paths,
descriptors, credentials, or custody graphs. Missing-wallet gap investigation
continues to require a local provider; the generic handoff cannot reveal it.

After issuing the handoff, explain why the requested input is needed and wait.
Do not offer unrelated repair menus or substitute an exclusion. A user may
cancel or supply only part of the history. When the user step completes, read
fresh cases and recorded evidence in the same book, discard stale cursors and
plans, and verify whether the missing facts now exist before proposing changes.
Creating a connection, attaching a document, or completing an import does not by
itself establish basis, custody continuity, or report readiness. A handoff ID is
only a correlation identifier; it is not an application receipt or permission to
write. Standard CLI imports followed by `review cases` use the same accounting
recheck; no background agent runs while the chat is waiting.
