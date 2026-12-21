# Custody components

Custody components are Kassiber's durable interpretation layer for owned value
that moved through several wallets or Bitcoin rails. Imported transaction rows
remain immutable evidence anchors. A component says how value flowed between
those anchors; it never rewrites them.

Use a component when a single pair cannot describe the history:

- one transaction funded several owned destination wallets;
- several old wallets consolidated into one wallet;
- a migration crossed one or more historical wallets that are no longer
  available to import;
- on-chain, Liquid, and Lightning legs form one reviewed custody route;
- a refund or channel lifecycle returns value to the same logical wallet; or
- an N:M consolidation needs explicit source-to-destination allocation.

In the desktop, open **Matches → Transfers → Advanced tools → Components** with
developer mode enabled; the list of components comes first and **New
component** opens the guided form. The guided form supports manual bridges and swaps, typed source/sink
legs and explicit allocations. Preview the resolved server plan, then separately
confirm draft creation or activation. Changes to the form or active book require
a fresh preview. Existing unsupported component shapes remain readable but cannot
be silently converted by this editor; the CLI retains the full typed contract.

## Authoring transactions and recovery

Custody helpers never commit a caller's transaction. Their nested savepoints
start an enclosing transaction when needed, so releasing a savepoint cannot
persist only part of a review. The authoring boundary commits after the review,
activation/supersession, memberships, audit/impact records and journal invalidation
have succeeded; a failure remains rollbackable. Component and gap apply with
`commit=False` leave successful writes pending for their caller as well.

This covers pair create/revise/delete, payout create/delete and component-based
payout revision, bulk/rule pairing, component create/revise/undo/state changes,
and guided gap create/revise/reopen/residual classification/dismissal. Transfer
candidate dismissals and rule CRUD each use one SQLite write followed by an
explicit commit; they do not change authored custody or journal inputs.

Older versions could commit a custody helper before the authoring operation
finished. An error response therefore did not guarantee that the review was
unchanged. Existing books can retain such partially completed authoring; this
fix does not replay failed requests or infer the owner's intended review. Inspect
the current reviews/components, correct them through the normal review commands,
and run `kassiber journals process` for the affected book to rebuild retained
journals before using reports. In the payout-delete failure where only the final
facade invalidation fails, active-component supersession already invalidates
journals inside its savepoint: the review can be partially committed, but the
journal freshness markers are stale rather than falsely current.

## Country-neutral ownership boundary

Bitcoin evidence determines the graph. Country never does.

Address/script ownership, txids/outpoints, payment hashes, provider evidence,
amount conservation, fee evidence, conflict clustering, and component
activation are country-neutral. The matcher API does not accept a tax country.
Only after a complete candidate/component graph exists does `tax_policy.py`
recommend how an already-proven edge is booked. Austrian Alt/Neu handling is a
downstream lot-classification consumer of the same generic allocation graph; it
cannot create, reject, rank, or reshape a match.

Exact wallet-native proofs and reviewed interpretations have deliberately
different persistence rules. A normal Bitcoin transaction graph or owned
script/outpoint is recomputed from imported evidence. A Lightning hash is exact
only when canonical, node-native/source-qualified, uniquely 1:1, and
equal-principal. Channel lifecycle suppression requires an explicit local
funding contribution and exact close evidence; every force-close vin match
requires an explicit local commitment outpoint, because candidate uniqueness
does not prove which commitment output belonged to the node. Otherwise these
paths fail closed into review. Reproducible proofs are recalculated whenever
journals run; it is derived state, not a second authored ledger. Manual gap
closures and any judgment that cannot be reproduced from that evidence are
versioned custody components, stored as authored records. A future
Bitcoin layer plugs in by emitting the same country-neutral legs, conservation
units, anchors, and evidence grade; it does not add logic to a country tax
module.

## Atomic model

A component contains:

- versioned header evidence and review state;
- typed legs (`source`, `destination`, `retained`, `fee`, `external`,
  `unresolved`, or `suspense`);
- rail, chain/network, asset, exposure, conservation unit, amount, wallet,
  timestamp, and optional transaction anchor per leg; and
- explicit allocation edges for N:M flows.

Activation is all-or-nothing. Sources must equal owned destinations plus fees,
external value, retained custody, and explicit suspense, with zero unresolved
value. Quantity is
conserved per exposure/unit, so BTC, L-BTC, and Lightning BTC can retain their
rail identity while sharing Bitcoin exposure. Every carrying-value allocation
must also remain inside one physical network domain: Bitcoin/Lightning mainnet
is compatible with Liquid mainnet, testnet with Liquid testnet, and regtest
with Elements regtest; signet and testnet4 never alias another network. Known network
contradictions fail closed even when the authored legs omit network fields and
only their imported wallet anchors reveal the mismatch. Reviewed conversion
mode may cross these domains because it does not claim quantity continuity. A
component with incomplete or conflicting evidence remains
visible but cannot book. Its known transaction anchors quarantine fail-closed,
and even a header with no arrived legs blocks report readiness.

An unknown rail/network is missing evidence, not a scope reset. Known domains
propagate through allocation edges and through receive/spend legs at the same
custody wallet. A mainnet route therefore cannot emerge as regtest after an
unscoped `untracked` wallet, whether the two halves live in one component or in
separate active components. A route with only one known domain and genuinely
unknown intermediate evidence remains valid. Future Bitcoin layers participate
without country-specific code by declaring their base chain/network domain on
the same generic leg contract.

Journal processing may persist a partial diagnostic snapshot while such a
header has no live transaction anchor to quarantine, but it returns an explicit
`custody_component_blockers` entry and every CLI, daemon, and desktop report
gate rejects that snapshot. A zero-row quarantine can therefore never make an
incomplete authored interpretation look report-ready.

All leg, allocation, and valuation quantities are exact non-negative signed-64
integers. On the desktop daemon boundary, values above JavaScript's safe-integer
limit are represented as decimal strings; safe values remain JSON numbers for
backward compatibility. Preview, display, revision serialization, and daemon
input parsing keep that representation exact instead of coercing it through a
floating-point `Number`.

Manual review never waives anchor coverage. Every imported outbound and inbound
anchor must be replaced at its full economic amount; known change, a service
fee, an external co-payment, an incomplete draft gap, or an exact reviewed
residual must be represented explicitly as a retained, fee, external,
unresolved, or suspense leg. This prevents a reviewed bridge from silently
erasing the unmatched part of a raw transaction.

Authored rail identity is evidence-bound as well. When the imported transaction
or wallet identifies its Bitcoin rail, chain, or network, an anchored leg may
omit an unavailable detail but may not contradict it. A BTC regtest transaction,
for example, cannot be relabeled as Liquid mainnet merely by editing a component.

For an outbound anchor whose backend stores the miner fee separately, the
source leg is the complete debit (`transaction amount + transaction fee`). The
fee leg allocates part of that source; it is not added a second time for anchor
coverage. For fee-inclusive imports, the source equals the stored net debit.
Older pair components that counted an observed fee as reviewed principal while
omitting it from the complete source debit require a new reviewed revision.
They remain authored-active but ineffective with
`legacy_pair_fee_allocation_review_required`; an audited one-shot compatibility
step marks affected journals stale without changing those immutable facts.
`transfers list` and quarantine review name that code and the affected pair.
After reviewing the complete debit and residual, use
`transfers update --pair-id <pair-id> --note "Reviewed complete debit and residual"`
to author a corrected revision, or unpair and pair the reviewed legs again.
Simple pairs also offer `repair_legacy_pair` through the explicit
[review plan/apply workflow](custody-resolution.md); no repair happens on open
or journal rebuild.
Pair authoring uses that same debit when allocating a reviewed residual: a
1,000 msat principal, separate 10 msat fee, and 998 msat receipt produce a
1,010 msat source, 998 msat destination, 2 msat suspense, and 10 msat fee.
For a reviewed swap refund, the remaining principal shortfall can instead be
an additional reviewed fee, and so can any same-asset pair's shortfall the
owner attests as network fees (see
[a channel close to your own wallet](#a-channel-close-to-your-own-wallet)). The Bisq import allocates the miner fees Bisq states for a
native deposit debit (recorded as one amount with no fee) the same way, with
authored source `import`. It consumes principal separately from the observed
miner fee; both fee allocations must retain their distinct meanings.

Anchored legs always inherit the imported transaction's canonical occurrence
time; an authored override is rejected. Transaction-less legs require a valid
RFC3339 timestamp. The original anchor id is retained even if a backend later
retracts the live transaction row, so deletion invalidates the component rather
than silently turning an anchored leg into a manual one. Excluding an imported
anchor likewise invalidates every active component that depends on it; even when
all of a component's anchors are excluded and no quarantine row can be written,
the component remains a hard report-readiness blocker.

Multiple chronological hops may live in one component. Connected N:M edges at
one stage are allocated together; later stages remain ordered so an
intermediate wallet receives its lots before it spends them. If any projected
member fails, the complete component is withheld. When a component both credits
and spends an intermediate wallet/exposure, cumulative outgoing value may never
run ahead of the component's earlier credits; unrelated pre-existing lots cannot
make a reversed migration route pass validation.
Every explicit or inferred allocation also requires its source occurrence time
to be no later than its sink. Anchored legs use the imported canonical times for
this check, so a later outbound row can never carry basis backward into an
earlier inbound row. Reusing one `untracked` wallet across separately authored
active components applies the same cumulative chronology across those pieces.

## Reviewed residual suspense

`unresolved` and `suspense` are intentionally different. An `unresolved` leg
means the component is still incomplete; any positive unresolved quantity keeps
the revision as a draft. A `suspense` leg records an exact residual quantity
after the user has reviewed the retained part of a missing-history bridge. It
allows the reviewed principal to become effective without pretending the
residual was a miner fee, external payment, loss, or owned destination.

Suspense is valid only when all of these conditions hold:

- the component is a `manual_bridge` with `evidence_grade: "reviewed"`;
- conservation mode is `quantity`;
- every suspense quantity has an explicit source-to-suspense allocation;
- its source is an observed outbound transaction;
- source and suspense amounts, asset, exposure, conservation unit, and Bitcoin
  network domain match exactly;
- the suspense leg has no wallet or transaction anchor; and
- its `occurred_at` is the exact source-debit time.

Known transaction fees remain separate fee allocations. For example, a 10 BTC
principal outflow with a 0.0001 BTC miner fee, 9.9 BTC reviewed return, and
0.1 BTC unexplained residual conserves as:

```text
10.0001 BTC source debit
  = 9.9 BTC reviewed destination
  + 0.1 BTC custody suspense
  + 0.0001 BTC network fee
```

The custody-quantity projection decreases the source wallet by the complete
observed debit and reports the residual as suspense. The tax projection emits
only finalized component edges; suspense never becomes a tax-engine sale,
purchase, fee, or fallback external row. Report readiness separately discloses affected
unresolved quantity. Reclassifying the residual or attaching recovered evidence
requires a new immutable component revision.

## A channel close to your own wallet

A Lightning wallet's export often states a channel close as one outbound row
with no txid and no fee, and the sweep arrives days later in an owned
on-chain wallet, short by the close and sweep fees. Pairing the two rows
leaves that shortfall as reviewed suspense (above), which holds the move.
When the owner knows the difference was fees, they attest it:

```bash
kassiber transfers pair --tx-out <close-row> --tx-in <sweep-receipt> \
  --policy carrying-value --residual network_fee --note "Channel close and sweep fees"
# or, for a pair already held with reviewed_residual_suspense:
kassiber transfers update --pair-id <pair-id> --residual network_fee \
  --note "Channel close and sweep fees"
```

The pair's term records the shortfall as `swap_fee_msat` with
`swap_fee_kind` `owner_attested_network_fee`, and its component books it as
a `fee` leg with notes `reviewed_residual:network_fee`: the source's own
asset, rail and network, allocated from the source debit beside any observed
fee. For a close row of 63,967 sat with no fee and a sweep of 63,608 sat:

```text
63,967,000 msat Lightning source debit
  = 63,608,000 msat on-chain destination
  +    359,000 msat attested network fee
```

The tax projection books that fee exactly as an observed transfer fee of the
self-transfer (`transfer_fee`), and the destination carries the source's
basis. Kassiber books exactly the shortfall, never more, and refuses a pair
of two assets, a taxable pair, a swap kind (it books its own fee), a pair
that shares a leg with another pair, a pair that carries only part of its
receipt (`pair_residual_partial_receipt`), a pair with no shortfall, an
attestation without a reason, and one from an import
(`pair_residual_owner_only`). The attested pair keeps that shape: unpair it
to change it. Undo right after unpairing restores it with its residual,
bound to the same fee (`expected_network_fee_msat`; a changed shortfall is
refused with `pair_residual_changed`); Link again never carries the
attestation, so the owner attests the shortfall anew. The authored source
is the person or tool that confirmed it (`cli`, `gui`, `ai_tool` or `user`),
never an import or a migration. A review plan's `before`/`after` effects
list each attested fee under `attested_fees` (operation index, the pair's
legs or the gap, asset, `network_fee_msat`), so the consent preview shows
the exact amount; the transfer list counts it as linked, the transfer audit
(`journals transfers list`) reports a pair's attested fee in the move's fee
beside the observed one, and the desktop's linked move shows both together.

In one reviewed step, the review operation `channel_close` does both:
`out_transaction_id` (the Lightning wallet's closing row),
`in_transaction_id` (the owned on-chain receipt of the sweep), an optional
`close_fee_msat` (the fee the owner read for the close, the whole difference
between the closing debit and the receipt) and a `reason`. It pairs the rows
at carrying value, books the shortfall as above (nothing when there is
none), and refuses rows that do not fit, each with a hint:
`channel_close_direction` (not an outbound and an inbound row),
`channel_close_asset` (either row is not BTC), `channel_close_payment` (the
closing row is a settled Lightning payment: it names a payment hash or a
payment kind such as `lnd_pay`), `channel_close_rail` (the outbound is not
on a Lightning wallet, or the receipt has no affirmative evidence of an
owned on-chain receipt: a Bitcoin rail, a txid identity, no exchange or
platform wallet, and a self-custody wallet kind (`descriptor`, `xpub`,
`address`, `silent-payment`, `wasabi`, `samourai`) or the owner's own
backend's chain observation; a tax-import, migration or generic import
container never qualifies on its own),
`channel_close_chronology` (the receipt predates the close, or either row
has no date: the epoch placeholder an export without a time leaves),
`channel_close_shared_leg` (either row already belongs to another pair or
custody review) and `channel_close_conservation` (no receipt, a receipt
beyond the close's principal, or a stated close fee that is not the
difference, compared at full precision). Its pair records `pair_source`
`channel_close` and never shares a leg, so a later pair in the same batch
cannot re-slice an exact close. A closing row without payment evidence is
taken as the close on the owner's word.

The same choice is a review operation: `pair` with `residual`
`network_fee`, or `classify_pair_residual` (`pair_id`,
`expected_fingerprint`, `residual`, `reason`) for a held pair, bound to its
fingerprint like `unpair` (see [custody resolution](custody-resolution.md#resolve-with-the-cli-or-chat)).
A reviewed bridge's suspense classifies the same way through guided gap
review: `classify_residual` with classification `network_fee` turns the
suspense leg into a fee leg on the rail of the source that fed it. Either
way, the reviewed network fee covers a separate slice of the source's
principal. The bridged amount, the observed miner fee and that attested fee
together make up the complete debit. Ordinary component fee legs that already
account for an observed fee keep their existing treatment. The assistant uses
these operations under the usual plan and consent.

An attested fee is an amount the owner signs off on, so the assistant's
direct `ui.transfers.pair` or `ui.transfers.update` call with `residual`
states it: `expected_network_fee_msat`, the `attestable_network_fee_msat`
that `ui.transfers.pair_options` reads for the legs. Without it the call is
refused (`pair_residual_fee_unstated`); with it the write is refused if the
shortfall has changed since (`pair_residual_changed`). The desktop's consent
card for a pair shows the fee it read itself and approves only when the two
agree; a pair edit's card shows the stated fee among its arguments.

## Missing historical wallets

Use wallet kind `untracked` for an owned location whose transaction history is
missing. In a bulk component document, the explicit `untracked_wallet` sugar
creates or reuses that placeholder atomically:

```json
{
  "components": [
    {
      "component_type": "manual_bridge",
      "evidence_kind": "manual_migration_review",
      "evidence_grade": "reviewed",
      "legs": [
        {
          "id": "old-source",
          "role": "source",
          "transaction": "old-wallet-send-txid",
          "amount_msat": 100000000
        },
        {
          "id": "gap-receive",
          "role": "retained",
          "untracked_wallet": "Missing 2021 wallet",
          "occurred_at": "2021-06-01T00:00:00Z",
          "amount_msat": 100000000
        }
      ]
    }
  ]
}
```

A later component can use the same label as `untracked_wallet` for its source
leg and route the value into current wallets. Transaction-less owned legs must
always name a wallet and an `occurred_at` timestamp.

A transaction-less `retained` or `destination` leg is a stop on a route: the
same component must carry its value on to an observed wallet, or journals hold
the source (`custody_component_claim_compile`, "route ends without an observed
or classified sink"). When the value stays in an owned wallet Kassiber does
not track, mark the retained leg as reviewed retained custody with the note
guided gap review writes for that classification. This works for any asset,
so an exchange ETH withdrawal to the owner's own wallet (no ETH chain observer
exists) is no disposal; only its fee is spent:

```json
{
  "legs": [
    {"role": "source", "transaction": "kraken:W1", "amount_msat": 50100000000},
    {"role": "fee", "asset": "ETH", "occurred_at": "2025-03-01T10:00:00Z",
     "amount_msat": 100000000},
    {"role": "retained", "untracked_wallet": "My ETH wallet", "asset": "ETH",
     "notes": "reviewed_residual:retained_custody",
     "occurred_at": "2025-03-01T10:00:00Z", "amount_msat": 50000000000}
  ]
}
```

The source leg covers the complete debit (amount plus fee). The withdrawal
still needs a price for its fee. The assistant authors the same component
through `ui.transfers.components.plan` (or a review plan's
`custody_component`) and the usual consented apply.

## N:M allocations

For authored components, one-source fan-out and many-source consolidation are
inferred only when the flow is unambiguous; a general N:M component needs
explicit reviewed edges. Separately, a complete native chain event whose
inputs and destinations are all owned can produce automatic exact FIFO
allocations without authoring a component (see
[custody resolution](custody-resolution.md)). Authored edges use this shape:

```json
"allocations": [
  {
    "source_leg_id": "source-a",
    "sink_leg_id": "destination-c",
    "source_amount_msat": 60000,
    "sink_amount_msat": 60000
  },
  {
    "source_leg_id": "source-b",
    "sink_leg_id": "destination-c",
    "source_amount_msat": 40000,
    "sink_amount_msat": 40000
  }
]
```

The allocator is a deterministic max-flow, not a greedy edge walk, so flexible
edges can reroute around constrained destinations. Explicit fees stay attached
to their original outbound source. An unexplained residual in legacy pair rows
is deterministic but not evidentiary; use a custody component when the reviewed
per-source allocation is known.

For an automatically proven many-wallet consolidation, Bitcoin does not define
which contributing input paid which sat of the transaction fee. Kassiber's
derived journal uses a stable convention: the contributing row with the lowest
transaction id bears the single shared fee. That is the same keeper the canonical
boundary normalizer picks in `enriched_quantity_rows`, so the deriver and the
normalizer cannot disagree about which row carries the fee. This is an accounting
allocation, not a claim about Bitcoin's transaction graph. If wallet-level fee/lot
attribution is material, replace the derived interpretation with an explicit
reviewed N:M component.

Fee legs are loss sinks of their allocation source. Their asset and any named
wallet must match that source, as must their Bitcoin rail/network scope. A
destination-paid or third-asset fee must be a separate source-to-fee edge from
the wallet/asset that actually lost value. That source must also fund an owned
transfer or external disposal row: a fee-only source cannot be projected and
therefore cannot activate.

## Conversion components

Unlike-quantity conversions require explicit review, policy, and exact balanced
valuations. Kassiber currently accepts exactly one quantity source and one owned
destination (plus explicit compatible loss legs); more complex conversions
must be split into auditable components. Profile-fiat valuation units such as
`eur` and `eur-cent` are projected into journal pricing. Other units remain
conservation evidence and still pass through the normal pricing gate. A fee or
external-loss leg cannot exist only as fiat valuation with zero asset quantity:
such a revision is not activatable because the journal cannot dispose of value
without an explicit priced quantity leg. A conversion fee's sink quantity must
equal the source quantity allocated to it, and its exact valuation must be the
same proportional source value the journal will book. This prevents an authored
fee amount or valuation from activating and then being silently replaced by a
different projector interpretation.

## CLI and desktop

For a deterministic missing-wallet candidate, the guided workflow does not
require raw component JSON. The preview returns the current journal input
version; creation or dismissal must repeat that version, so changed inputs fail
closed. Dismissal records still bind to the exact candidate evidence fingerprint
so materially changed evidence reopens review:

```bash
kassiber transfers gaps list
kassiber transfers gaps review --gap-id <gap-id>
kassiber transfers gaps plan --action create --gap-id <gap-id>
kassiber transfers gaps apply --action create --gap-id <gap-id> \
  --expected-input-version <version>
kassiber transfers gaps apply --action dismiss --gap-id <gap-id> \
  --expected-input-version <version> --reason "reviewed explanation"
```

Review decisions are immutable revisions. Concurrent latest decisions remain a
visible conflict instead of silently winning, and a dismissal suppresses only
the exact candidate fingerprint reviewed. The desktop uses the same server-side
candidate lookup and exact preview/confirmation sequence. Neither surface
returns raw transaction ids, descriptors, or wallet configuration.

The desktop **Matches → Transfers → Advanced tools → Components** view previews and
activates the same contract. The daemon and compiled/browser allowlists expose only the
specific `ui.transfers.components.*` kinds.

```bash
# Preview without persisting components or placeholder wallets.
kassiber transfers components plan --action create --file migrations.json

# Activate exactly that reviewed batch atomically.
kassiber transfers components apply --action create --file migrations.json \
  --expected-input-version <input-version-from-preview>

# Save incomplete work without affecting accounting.
kassiber transfers components plan --action create --file migrations.json --draft
kassiber transfers components apply --action create --file migrations.json --draft \
  --expected-input-version <input-version-from-draft-preview>

kassiber transfers components list
kassiber transfers components show --component-id <id>
kassiber transfers components plan --action revise --component-id <id> \
  --file revision.json --activate
kassiber transfers components apply --action revise --component-id <id> \
  --file revision.json --activate --expected-input-version <version>
kassiber transfers components plan --action activate --component-id <id>
kassiber transfers components plan --action supersede --component-id <id> \
  --reason "bad evidence"
kassiber transfers components plan --action undo --component-id <id>
# Every state plan is followed by apply with its returned input version.
```

The operation flag is authoritative: embedded JSON cannot override `--draft`
or a desktop “Save as drafts” action. Desktop preview uses the same read-only
normalization and validation as apply, including anchor, scope, conflict,
placeholder-wallet, and conservation checks. It performs no writes and needs
no rollback simulation.

The in-app assistant may draft the same typed document, but model output is not
ownership evidence. It must call the plan tool first and
present the validated effects. Creating or activating the final component stays
behind the existing explicit-consent gate. A remote model may not infer a
suspense residual or activate a bridge from amount similarity alone. The
assistant's plan/apply tools take the same five actions as the CLI; a
conversion still stays a draft for human review.

When an anchor already belongs to another active component, validation reports
`active_transaction_membership_conflict` with a `remediation` naming the
conflicting component and transaction ids. The normal fix for a wrong
interpretation is `revise` of that component with `--activate` (or
`activate: true`): the new revision may keep the same anchors, and activation
supersedes the old revision atomically. `supersede` retires it without a
replacement, after which its anchors book or quarantine as raw rows again.
When several components conflict, supersede all but one and revise that one.
A revision maps the leg ids it is given onto its own; a new component stores
supplied leg and allocation ids as they are. Those ids are unique across the
book and stay with superseded revisions, so creating a replacement with the
old component's leg ids is refused as a `conflict` naming the id; give it
fresh ids or omit them.

Updates create immutable revisions. Competing active revisions (for example
from an older book) stay visible and ineffective until the user resolves them.
Same-id rewrites of economic header, leg, or allocation facts are rejected by
SQLite; correction means a new revision, while lifecycle transitions remain
legal. Every new header commits to its exact leg/allocation counts, so later
child inserts and direct child/header deletes cannot rewrite the revision; whole profile/workspace deletion can still cascade. Transaction
fingerprint deduplication retains the existing signed wire identity for rows and
references, preventing a device-local id alias from creating a false tombstone
or leaking into a component anchor. Arbitrary local evidence and leg
`location_ref` values stay behind the daemon boundary; renderer-safe edits retain
those hidden values by immutable leg id without returning them to the desktop.

## Saved and filed report impact

Every completed Kassiber accounting-report export automatically creates an
append-only `saved` marker after the artifact bytes exist. This covers the full
PDF/CSV/XLSX report, summary PDF, and Austrian E 1kv PDF/XLSX/CSV bundle.
Read-only previews, transaction-ledger exports, and valuation-as-of exit-tax
estimates do not create markers. Exit tax needs a separate replayable valuation
recipe; recording ordinary realized-journal totals against it would create false
amendment evidence. As an interim manual freshness check, exit-tax PDF/XLSX
drafts stamp the journal input version and every FMV quote's source and `asOf`.
Compare those stamps with a newly generated draft after a rebuild or rate
change; they are not a registered snapshot or automatic amendment detection.
Export is evidence that a report was saved, not that it was
legally filed, so only an explicit user action may create a `filed` marker.

The marker stores the report kind and period, an application-computed SHA-256
content hash, and application-computed bounded classification/exact-gain
summaries; it does not copy the exported document or require users to author
JSON or calculate a hash. Wallet-filtered and bounded-time reports also retain
only their internal wallet ids and exact UTC bounds so the same summary can be
replayed after a journal rebuild. The narrow compatibility CLI path for reports saved
or filed outside Kassiber remains `reports filed-snapshots {create,list}`.

A guided custody bridge preview lists every overlapping saved/filed period and
an amendment warning. Confirmation atomically seals the component, review, and
impact history. These are authored audit facts; raw report files are not
stored in them. The activation preview can state the new quantity classification exactly,
but quantity-final is not tax-final: global lot selection and gains require a
fresh journal rebuild. Until then `after_gain_summary.status` is explicitly
`pending_journal_rebuild`; it is never populated from stale journal totals.
After a successful report-ready rebuild, Kassiber appends one immutable impact
resolution with the exact current classification and gain summaries. It never
updates the activation-time impact row. The resolution records `no_change`,
`saved_report_changed`, or `review_required`; the latter is deliberately a
review instruction rather than a claim that an amendment is legally required.

Saved/filed snapshots, impacts, and their bounded resolutions are authored
records and are included in audit packages. The report
files, artifact names/paths, raw transactions, and raw custody evidence never
enter these rows. Existing databases receive the resolution table additively;
profile reset and project migration preserve the same parent-before-child
ordering.
