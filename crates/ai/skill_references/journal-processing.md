# Journal Processing

Use this reference when the user wants tax calculations, journal entries, quarantine review, or transfer pairing.

For an overview of historical activity, call `ui.transactions.list` with
`timeline: {"scale":"year"}`. Follow `nextCursor` while `hasMore` is true.
Keep the same filters and scale. Copy the reply's `snapshot` into
`timeline.snapshot` and supply up to 20 keys in `timeline.slots`
to inspect a window. Request one slot and its exact `timeline.wallet`
lane to inspect events. A gap counts a documented missing-history reason.
An idle period or a zero gap count cannot establish coverage or tax readiness.
Paired movements count once across lanes. Use the bucket totals.

For questions about observed transactions, use `ui.transactions.list`
with `view=count` for the whole filtered count or `view=summary` for
exact principal, fees and wallet delta by asset and direction. Add
`group_by=wallet`, `year` or `month` only if needed. These include excluded
rows and both legs of internal movements. They do not establish balances,
ownership or tax treatment. A page or chart can omit rows.

For a named wallet's deposits or withdrawals, use `ui.transactions.list`
with `wallet` set to the label. For an edit, verify the wallet and dates
with `view=observations`. Ask if more than one target fits.

For a word in a specific field use `ui.transactions.search` with `query`
and `query_field=description`, `note` or `counterparty`. Without it, a tag,
wallet or other field can also match. Keep the same filters for
`view=observations` (dates) and `view=summary` (whole totals).

For a largest or smallest withdrawal, filter `ui.transactions.extremes`
by asset and `direction=outbound`, set `which` and check the matching tie
flag. Order is by principal before fees. Use `principal` in asset units.
Treat `timeUnknown` as undated. Ask the user to choose if tied. Use the
same scope and transaction ID for an edit. A `verified_fields` receipt
confirms those fields were checked after saving.

Wasabi history with matching watch keys and a current coin list can explain
an own-wallet remix offline. Ask the owner about residuals or receipts.
Never infer payments or other participants from the round.

For **Journals → Price check**, call `ui.journals.events.list` with
`{"price_check":{"offset":0,"flagged":false},"limit":10}`. Increase the offset
by the page size while `hasMore` is true. Set `flagged` for manual or approximate
prices only. This compares each stored unit rate to a different local source
when available. A transaction with only a fiat total has no rate to check.
A positive total can determine the booked value even when it differs from
quantity times the stored rate. A difference alone does not justify a correction.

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

Start with `ui.report.blockers` for readiness. Report current reason
counts only when the journal snapshot is current. Equal counts of
unpriced and quarantined transactions alone cannot establish a cause.
If the book changed since processing, label stored counts as historical.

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
  `policy`, `out_amount_msat` (cross-asset only), and a reason.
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
  `classify_residual` with `classification`), `gap_id`, and a reason.
  A created bridge can disappear from discovery. Check the first page of
  `ui_review_cases` for `resolved_gaps`, or look up a held case's `gap_ids`
  with `ui_custody_gaps_review_context`. A positive historical `residual_msat`
  still needs a decision if `residual_classification` is absent or its
  `classification` is `suspense_continuation`. Ask the owner what happened
  to the balance before proposing an answer.
- `shared_residual_classification` takes `txids` from the selected cases'
  `shared_transaction.txid`, `classification` and a reason. Ask what the
  difference covered, even when the network fee is suggested. For
  `external_payment` and `service_fee` give the exact positive amount paid
  to others in each transaction as a decimal integer string in `amount_msat`.
  The rest is the mining fee. For `network_fee` or `external_loss` omit the
  amount. Explain before applying `external_loss` that it resolves custody
  but leaves a `non_sale_disposal_kind` tax hold. The owner must review
  the tax treatment outside Kassiber.
  Group at most 100 explicitly confirmed transactions with the same
  `group_key` and answer. Leave unknown amounts open.
- `undo_shared_residual` takes `txids` and a reason. The first page of
  `ui_review_cases` lists up to 100 recent active `shared_answers`. Undo
  appends a revision and reopens the question when the loss still exists.
- `kind_override` sets an inbound kind (or null) outside an active custody
  review. For a held shared receipt offering this operation, ask about the
  net `receipt_msat` only. Never assume a maker fee is income without asking.
- `accept_coarse_prices`: a reason and optional `transaction_ids`. It accepts
  the daily or coarser price of `pricing_review_required` cases as it stands,
  bound to that exact price; a changed price is held again. Without ids the
  plan names every such case; a chat plan holds about 1000, so name batches
  of ids in a larger book. Propose it only after the user said the
  approximate prices are acceptable, and offer `price_override` for any price
  they want corrected instead.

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
`ui.transfers.review_context`, then `ui.review.plan`. Use the returned
`apply_with` unchanged for `ui.review.apply` in chat. Kassiber handles
approval. Auto can apply prices and transaction kinds directly. Ask for
missing facts when the evidence leaves a choice. Pairs, dismissals,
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
kassiber --machine journals quarantine groups --counts-only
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
`pair_txids_differ` or `pair_receipt_before_spend` is a hint to show the user,
not proof the pair is wrong: a hop through a wallet the book does not track
also has two txids, and unpairing it books a disposal plus a new acquisition.
Propose unpairing a pair only after the user explicitly confirms that pair is
not one movement. Name the wallet or evidence the user has to
provide from `evidence`, and do not present an assumption as proven. In chat,
submit supported fixes together in one `ui.review.plan` (up to 50 operations)
and use its `apply_with` once. Existing market quotes can be replaced even
when there are no quarantine cases. Use the actual amount paid when supplied. For a combined receipt use `fiat_value` equal
to the sum of only the payments it settles. Check that the component amounts
match the deposit. Never price an unrelated withdrawal from a receipt on the
same day without evidence. Leave unsupported rows open and state what is missing.

For counts, read `ui.journals.quarantine.groups` rather than summing pages: it
returns whole-book counts and per-asset msat totals by reason and by root
group, and pages one group's members with a cursor (`quarantine_cursor_stale`
means the quarantine changed; read again). Each payload's `definitions` says
what its counters count. Outside chat, `ui.journals.quarantine.resolve` with a `root:`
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
```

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
