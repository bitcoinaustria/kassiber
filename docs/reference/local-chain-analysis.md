# Local chain analysis

The shared query path maintains a rebuildable local graph projection in the
book's SQLite/SQLCipher database. Transactional source triggers cover imports,
sync, inventory, reference replacement/retraction and authored interpretation
changes. Only affected graph contributions are normalized again. Warm queries
read indexed nodes and adjacency with observer visibility applied before
traversal; opening a public query does not copy the entire owner graph.

`chain_analysis.projection.index_revision` exposes the committed local revision,
snapshot identifier and next attribution-validity transition for local watches.
No source refresh or network access occurs. Initial reads and changed sources
may write derived index tables, never authored observations or accounting state.
Projection publication participates in the caller's transaction and rolls back
with it. `rebuild_index` atomically recovers derived state; `build_index` remains
the independent full-build correctness oracle. Frozen saved cases remain valid.

A read view lives inside one write-free savepoint, so it remembers each node,
edge, fact and adjacency row it has parsed and answers repeated lookups from
memory for the rest of that read. Nothing outlives the read: the next query
starts from the committed index again, and a changed source is seen through the
normal synchronization above. The selected analysis index is assembled in one
pass over the bounded node and edge sets (it used to copy each map per insert,
which made a 2,000-node overview quadratic).

The synthetic, local-only Python benchmark `scripts/benchmark-chain-index.py`
measured cold projection, warm bounded public queries and one-transaction
updates against the full rebuild, on unencrypted in-memory fixtures, not as a
full-chain capacity or production throughput estimate. It drove the Python
implementation and went with Python
([plan 22](../plan/22-python-removal.md)); no Rust benchmark replaces it yet.

Open **Extras → Chain Analysis** (`/chain-analysis`). The investigation workspace
is available without developer mode. It reads the active book and its local
reference observations. Opening the graph runs one bounded local overview; a
transaction or Privacy Mirror investigation link runs its selected local query.
Editing controls requires **Run**. PSBT and dataset links do not run a graph
query. None of these entry actions contacts an explorer, syncs a wallet,
acquires evidence or starts an entropy job.

The query bar holds the starting point and **Run**. Perspective, direction,
query type, path target, chain/network filters, budgets and optional layers sit
under **Advanced**. Invalid hidden fields reopen the disclosure before browser
validation focuses them. The executed-context strip shows effective visibility,
domain and coverage, independently of edited controls. One result selector opens
findings, paths, patterns, clusters, attribution, coverage or advanced tools;
canonical deep links retain their exact subview. The inspector appears only
for a selection. The **Tools** menu (•••) opens PSBT inspection, attribution
datasets, saved investigations, explicit evidence acquisition and exports.
For a completed query it also offers **Watch** and, when enabled, the assistant.

A PSBT inspection runs on the book's network. A bound book decides it; an
unbound book uses the one environment its connections already show, and
mainnet when they show none or disagree. There is no separate device-wide
default. An explicit handoff network takes precedence on an unbound book, and
each inspection pins its network at mount, so later changes never relabel
existing results. The graph's chain/network
filters remain query scope, not permission to access any backend.

Transaction details keep their Mempool-style input/output diagram. They also
reuse compatible transaction references already stored in the same profile,
including Chain Analysis acquisitions, without a network request. References
must agree on chain, network, transaction identity and known physical facts;
conflicting or over-limit sources leave the original graph unchanged. Reusing
these references never grants wallet ownership or journal custody authority.

Explicit Bitcoin Core detail lookups share a ten-second acquisition budget
across the transaction, missing parents and backend fallback. Connection-slot
waits and retry backoff respect that deadline, and each RPC socket timeout is
capped at five seconds or the remaining budget. This prevents repeated requests
from extending the wait; it cannot forcibly interrupt DNS or an active response
that keeps delivering bytes. A backend failure stops parent acquisition;
an unavailable individual transaction may be skipped. Already fetched parents
remain usable and incomplete coverage stays visible. Coinbase origins survive
the normalized cache; older entries that lost their input identity require an
explicit lookup to recover it. In-memory ownership bundles are scoped to the
open database connection, including when copied books share profile IDs.

Electrum detail lookups verify each raw transaction's computed txid before
using or caching it, including Bitcoin parents and Liquid transactions. A
mismatched response is refused as `invalid_observation`. Older graph-cache
entries require an explicit lookup to regain this validation.

Ownership in transaction diagrams requires locally matched scripts or exact
outpoints within the same chain and network. An unmatched leg stays unknown;
an amount match is only a possible receipt. A return to an input-owning wallet
is distinct from change, which also requires explicit change-branch evidence
and an ordinary spend without a known collaborative boundary. These annotations
do not change accounting.

An exact transaction-row detail shows that wallet leg's principal and fee.
The table and chart keep their net transfer projection; they are not substituted
for the source record when following a row link.

Known same-asset transfers between an exchange account and an on-chain wallet
show an exchange withdrawal/deposit summary with named custody endpoints.
The default diagram follows the on-chain wallet leg. A distinct exchange reference
appears inline; duplicate blockchain references and booking timestamps are omitted.
Exchange-reported fees stay separate from miner fees. Ambiguous importer kinds retain the generic
transfer view, and swaps keep their route selector.

An exchange trade without blockchain input/output data remains an accounting
record without a physical flow diagram. Unlinked purchases and sales show a
compact trade receipt; fiat trade values require exact exchange-execution
provenance and never substitute a market valuation. Missing counts stay unknown, imported
fees do not become miner fees, and the detail view omits empty technical fields.
The investigation link follows the displayed transaction and requires a scoped
blockchain identity.

[Privacy Mirror](privacy-mirror.md) is the concise public-observer summary of
this same engine. `analyze_snapshot` composes an immutable canonical index after
observer projection; Mirror adds personal relevance, executed-check coverage and
bounded solver summaries. It has no separate graph, detector or grade. Deep
links preserve the physical subject and observer/domain; PSBT and dataset tools
stay in this workbench.

Graph interaction lives in `crates/kassiber-desktop/src/provenance/chain/graph.rs`;
Source Funds draws its report graph the same way (`provenance/sof/graph.rs`). Route adapters provide labels, visual edge styles and exact
local identities; the renderer does not fetch data or interpret ownership,
heuristics or provenance. Chain Analysis keeps its existing observation adapter;
Source Funds supplies reviewed report edges independently.

## Investigating a movement

Start with an overview or enter a transaction ID, outpoint, address, wallet ID
(`wallet:<id>`), local transaction record or canonical graph node ID. Choose
Bitcoin or Liquid and the network when an identifier is ambiguous. Trace forward
to destinations, backward to sources, or find paths between two subjects. Select
a node to highlight its direct connections. Follow a connection in the
inspector to move within the current result. Choose **Run** to start a new
query, or **Sources** or **Destinations** in the inspector to trace from the
selected node.

**Path** opens from a Privacy Mirror example when the book, public query,
snapshot and observed spend links still match. Select a step to inspect its
output or the final transaction. Each row beneath the diagram names the
two transactions linked by an arrow and identifies the spent output. Select
a row to inspect that output. Choose **Select range** and pick two steps
in the diagram to highlight the intervening spends or their meeting point.
The arrows retain the spend direction even if you reverse the selection.
Only the selected connections remain in the list. **Full path** or selecting
a step outside the range clears it. **More connections** shows up to six
other inputs at each intermediate step and at the endpoint, and up to three
other outputs per preceding step. The list identifies omissions when data
or display limits prevent showing every connection.
Switch to Flow or Graph to follow the selected item within the same result.
Flow uses that item as its new starting point. With privacy enabled, the
inspector, path rows, Flow, Graph and Table use the same local node numbers.
These numbers only apply to the current result. The inspector hides amounts,
addresses and identifiers and removes the copy action.
Expand **Results** for the full query or select the coverage status to open
its details. **Tools → Edit query** reveals the search bar and filters.

**Flow** opens on an exact starting point or a linked finding. A large
unfiltered overview starts with a labelled example. The middle card opens
details. Select a neighbouring card to follow it or its icon to inspect the
edge. Each side shows up to three links at a time. Back restores both pages and
Start returns to the original node. These actions only use the current result.
An empty side can reflect a query limit. On narrow screens the three columns
stack. Findings and patterns each show eight results per page.

For a `script:` trace the local result includes `script_match_ids`. These are
exact output matches within the returned observer view. Missing, stale and
conflicting observations are excluded. The number of matches can differ from
an earlier bounded report.
Assistant handoffs and restricted providers omit this navigation field.
Full-access Chain Analysis queries retain the unprojected result under
the existing [agent access settings](ai.md#agent-access).

**Table** lists all nodes in the current result. It opens at the node you
were inspecting in Path, Flow or Graph. The desktop builds rows near the
visible area as you scroll. Long identifiers shorten in the middle to
keep the output index visible. Hover over a shortened identifier or select
it to read the full reference. In a narrow panel the node type and network
sit below the identifier. With privacy enabled, the table uses local numbers
and hides the amount column.

**Graph** shows the full map. For large results the map focuses on the selected
node or unique starting point and includes its direct neighbors when they fit
at a readable scale. In a focused close-up, the map hides unrelated lines whose
endpoints are both off screen. Zoom out to see the surrounding connections.
Drag or scroll with two fingers to pan. Pinch or use
the mouse wheel to zoom around the pointer. The minimap moves the viewport at
the current zoom. With the graph focused, press **0** to fit everything or
**F** to center the selection or starting point at a readable scale. Details
move below the graph in narrow windows.

The engine distinguishes:

| Connection | What it establishes |
| --- | --- |
| Creates / spends | A physical output or an input referencing an exact outpoint in one chain/network |
| Custody | A current native or reviewed economic relation from the canonical journal, including cross-rail movements |
| Hypothesis | Reversible common-input, reuse, change or explicit cluster-defining label inference with stated premises |

A physical path establishes transaction connectivity. It does not identify which
input paid a particular output, establish a common owner, or trace uniquely
identified satoshis. Hypothesis edges overlay the selected graph; enabling them
does not turn them into physical path evidence. Stale journal relations remain
inspectable but cannot be traversed. Draft components and missing intermediate
connections never become authoritative edges.

Owner, public and disclosed observer views separate the user's private knowledge
from the public transaction graph. Selecting a view is an analytical assumption,
not permission to export it. Unknown confidential amounts stay unknown; they do
not become zero or prevent exploration of otherwise visible topology. Amounts
are exact decimal msat strings. Asset and network domains remain distinct.

## Analytical panels

- **Findings and clusters:** address/script reuse, common-input and change
  hypotheses with collaborative-transaction exclusions and reversible premises.
- **Patterns:** fan-in, fan-out, reconvergence, postmix reconvergence and
  amount-backed peel-chain candidates over multiple transactions.
- **Exposure:** direct and bounded indirect paths to locally sourced labels,
  with the claim, revision and connection types. A mixer label describes a
  source's attribution; it is not a verdict about the user or their funds.
- **Entropy:** actual bounded enumeration of compatible paired input/output
  partitions, including explicit participant-fee scenarios. Results include
  exact counts, conditional link counts and computation limits. Incomplete
  enumeration publishes only a lower bound and withholds normalized linkage.
  Payjoin/joint payments use the proposal comparison described below; they do
  not fit the independent-flow partition model. Missing/confidential amounts
  remain unavailable. This is model uncertainty, not a calibrated privacy score.
- **Transaction features:** one versioned pipeline for stored observations,
  acquired transactions and PSBTs. It extracts version, sequence/RBF/relative
  lock constraints, effective absolute locktime, script mixes, witness shapes,
  observed signature encodings, repeated amounts and output ordering. Every
  feature carries availability and evidence. Rules suppress missing or
  contradictory prerequisites; low-R or ordering observations do not identify
  a wallet vendor. Legacy privacy hygiene/linkage reuse this pipeline.
- **Coverage and frontier:** missing observations, unavailable successor
  coverage, conflicting/retracted observations, stale custody evidence, filters
  and exhausted budgets. A branch stopping does not prove an origin or an
  unspent output. Retracted spenders remain historical evidence but do not
  compete with a live replacement. Unresolved current competitors block value
  inference, including exact conditional entropy counts.

Known collaborative metadata and the CoinJoin shapes below constrain
heuristics. A shape detector cannot prove that every CoinJoin or Payjoin was
recognized. Having intermediate wallets improves private ownership and custody
evidence; it does not reveal other participants' private allocation. Cooperative
Taproot swaps and private Lightning routing still need the corresponding local
or reviewed economic evidence.

## CoinJoin shape rules

Without a reviewed or imported marker, a transaction gets a heuristic
`coinjoin` boundary from its public shape alone. The boundary suppresses
common-input, change and peel hypotheses, the round-fee tell and legacy hygiene's
ownership findings for that transaction. It never creates ownership, custody,
an entity label or a cluster, and a reviewed or imported marker always wins.
A missed CoinJoin lets those hypotheses join unrelated participants; a false
positive only withholds guesses, so the thresholds lean towards marking.

Counts use the transaction's legs: every input, and every output except
OP_RETURN outputs. One rule applies, in this order:

| Source | Shape |
| --- | --- |
| `large_equal_output_coinjoin` | at least 20 inputs and 20 outputs, and at least 5 outputs of one positive value |
| `equal_output_coinjoin` | at least 5 inputs and 5 outputs, fewer than 5 times as many outputs as inputs, and at least 5 outputs of one positive value |
| `distinct_value_coinjoin` | at least 5 inputs and 5 outputs, fewer than 5 times as many legs on either side as on the other, some output value occurring at least twice, every input and output value and script available, no script used twice, and twice the number of distinct input values plus distinct output values at most the number of legs |

- **Five equal outputs** is the smallest round of the common coordinators
  (Whirlpool 5x5) and the usual detection threshold for JoinMarket, whose takers
  and makers each receive one equal output plus change ([Möser and Böhme,
  "Anonymous Alone?", 2017](https://doi.org/10.1109/EuroSPW.2017.48)).
  Smaller joins are a known miss.
- **Balance.** Five or more times as many outputs as inputs is a batch payout
  shape, five or more times as many inputs as outputs a consolidation. The
  same 1:5 limits separate those flags from CoinJoin in mempool.space. Below
  25 outputs a five-input transaction is always balanced, so the limit only
  matters for larger, input-poor batches such as an exchange paying many
  equal withdrawals.
- **Distinct values** follow the CoinJoin flag of the mempool.space backend
  (`getTransactionFlags` in `backend/src/api/common.ts`, described there as a
  fast but imperfect heuristic): few distinct amounts across many legs. It
  catches WabiSabi (Wasabi 2.x) rounds whose standard denominations, such as
  powers of two and three and 1-2-5 values ([Ficsór et al., "WabiSabi",
  2021](https://eprint.iacr.org/2021/206)), repeat fewer than five times each.
  Kassiber reimplements the idea and departs from it on purpose: an
  unavailable value or script makes the rule unavailable instead of counting
  as a distinct amount; repetition only on the input side does not count,
  because equal inputs paying distinct outputs hide no payment; scripts are
  compared exactly rather than as addresses; legacy hygiene uses only the
  values the transaction carries, never wallet inventory amounts, so its
  finding and the suppression agree.
- **Large rounds** (Wasabi 1.x around a 0.1 BTC denomination; [ZeroLink,
  2017](https://github.com/nopara73/ZeroLink)) keep no balance limit, so no
  transaction the earlier rules recognized loses its boundary.

Until projection version 4 the equal-output rule stopped at 12 outputs and the
large rule started at 20 inputs and 20 outputs, so a transaction with at least
5 inputs and 13 to 19 outputs, or 5 to 19 inputs and 20 or more outputs, was
never marked. JoinMarket rounds with 7 to 9 makers fall exactly there.
Opening a book rebuilds its stored graph once with these rules (`VERSION` in
`core/chain_analysis/projection_store.py`). Users see new `collaborative_boundary`
findings, also in Privacy Mirror, and fewer common-input clusters
and change or peel hypotheses, on transactions that were previously unmarked;
legacy hygiene scores of those transactions rise accordingly, and the
transaction graph shows their owned outputs as owned returns rather than change. Saved
investigations keep their stored results, watches compare the new findings
against their last observation, and reviewed decisions, labels and custody are
unchanged.

The shapes do not recognize WabiSabi rounds with many distinct values,
JoinMarket rounds with fewer than five participants, Payjoin or other joint
payments without metadata. Ordinary batches that pay one amount five or more
times from at least a fifth as many inputs are marked; that only withholds
ownership guesses. `tests/coinjoin_shape_vectors.py` lists the reviewed shapes
and look-alikes.

## Conditional CoinJoin computation

The `independent` scenario requires each flow group to fund its outputs plus a
nonnegative mining fee. `coinjoin_intrafees` additionally permits explicitly
bounded net fees received/paid by each group. The solver verifies that at least
one globally conserved mining-fee allocation exists and counts each compatible
partition once. Fee-only participants and complete protocol-specific maker/
taker roles are not modeled. `generic`, `whirlpool`, `joinmarket` and `wabisabi`
are descriptive scenario labels; selecting one never supplies presumed fees
or proves that the transaction followed that protocol.

Amounts and counts use integer arithmetic and decimal strings. A value-class
dynamic program shares computation among equal-valued inputs/outputs while
preserving every labeled linkage count. It makes no independent-denomination
or greedy change-ownership approximation. The workspace compares scenario
results using exact fractions; differences remain conditional on the model.

Default budgets are 200,000 work units and one second. Explicit maxima are
2,000,000 units, 30 seconds, 128 inputs/outputs, 65,536 subset patterns per side
and 1,000,000 memo cells. Preparation is included in these bounds. Large unequal
populations may exhaust them. Repeated-value tests include exact 128×128 results
with 335-digit counts and a multi-denomination 11×11 adversarial case; this is
not a guarantee that every transaction of those dimensions is tractable.

## PSBT preflight and Payjoin proposals

The PSBT workspace accepts a native-selected binary/Base64/hex PSBT v0 or v2
with an explicit Bitcoin network. Investigation links preserve that network;
either file selection can be cleared to start over or inspect only the original.
Scripts alone cannot
verify a network. The shared parser validates map framing, v0/v2 constraints,
v2 locktime resolution and zero sequences, non-witness UTXO transaction hashes,
outpoint indices and witness/non-witness amount/script consistency. Supplied
UTXOs are evidence about the proposal; chain membership and unspentness still
require node observations. Missing amounts, final sizes and fees stay unknown.

Original/proposal comparison reports changed inputs, outputs, fees, features
and findings. Explicit BIP78 parameters enable Payjoin checks, including
preserved original inputs, output substitution/fee-contribution constraints,
receiver contribution and supported receiver signature commitments. P2WPKH and
P2SH-P2WPKH receiver commitment checks use embit; unsupported script verification
remains unavailable. Exact additional-input size caps require final stacks.
Negotiation, ownership and full consensus script execution are not asserted,
and the tool never returns signing authorization or broadcasts anything.

PSBTs use the same conditional entropy engine. Their decoded byte commitment
binds even changes in private maps or same-template output scripts. Raw PSBTs,
derivations, xpubs, keys and witness stacks never enter analysis results or the
database. Only safe categorical features survive acquisition's discard boundary.

The separate reduced `reports psbt-privacy` CLI read (direct text or a literal
UTF-8 `--psbt-file`) and `ui.reports.psbt_privacy` now run natively in Rust.
They compare the proposal with the shared local historical index and reviewed
anchor exposure, return only reduced findings, and preserve every book table.
This report registration does not port the workspace's separate comparison,
Payjoin or conditional-entropy transports. See the
[native checkpoint](rust-shell.md#registered-psbt-privacy-reads-r5-privacy-psbt).

## Missing wallets in Matches

[Matches](daemon.md#transfer-pairs-and-exchange-economics) checks open
one-to-one custody gaps for Bitcoin. The ordinary candidate search keeps
up to 250 candidates and requires at least 80% of the principal to return.
The receipt must be later and cannot exceed the amount sent. The source
must have exactly one output of that amount. Each of up to three subsequent
transactions must have a single input and output and preserve or decrease
the amount. The read walks backwards by transaction hash and output number.
It checks known previous amounts and scripts, spending conflicts, network
and book binding, observed wallet outputs, prior dismissals and privacy
boundaries. It stops at another imported transaction.

The read uses a temporary index over local wallet transactions and outputs,
acquired observations, active reference assertions and version 2 graph cache
entries. It performs no acquisition or persistent index rebuild. Its budgets
are 12,000 transactions, 12,000 wallet outputs, 12,000 references and 32 MiB
of payloads and associated evidence. Exceeding a budget withholds paths
because a missing record could conceal a competing spend. A truncated
candidate search can still return paths from the candidates it examined.
Both situations set `wallet_search.limited`. Even a complete local search
cannot establish ownership or rule out a missing wallet.

## Expanding local observations

The acquisition panel first computes a plan using an explicitly selected
configured backend. The plan binds the book snapshot, query, routing identity
and bounded effects. Applying it is a separate action. A changed plan or book
requires a fresh preview. There is no implicit public-backend fallback.
Dispatch uses the exact backend and seed-transaction snapshot used to validate
the plan, so a later configuration or wallet change cannot redirect the
approved request. HTTP uses only the explicitly configured proxy, ignoring
system/environment proxy discovery and bypass rules, and refuses redirects.
`KASSIBER_NO_EGRESS=1` blocks acquisition before any request or initial Electrum
handshake, including loopback, and is rechecked between requests.

| Backend | Acquisition coverage |
| --- | --- |
| Bitcoin Core | Raw transactions with available prevout values/scripts from verbosity 2; historical forward spends require a synchronized Core 31 `txospenderindex`. Arbitrary historical transaction reads may need `txindex`; unavailable undo/pruned/missing history remains visible. |
| Esplora / Liquid Esplora | Transaction graphs and per-output spend history supplied by that selected indexer |
| Electrum | Raw ancestor transactions; this query has no universal historical spender index or independent confirmation proof |

Acquisition checks the network genesis before fetching the subjects. Bitcoin's
standard networks and Liquid mainnet have built-in consensus pins. Custom Liquid
networks require `genesis_hash` through the CLI/API. Default limits are three
transaction hops and 50 transactions; hard maxima are ten hops and 200
transactions. Requests and response size are bounded. A 45-second scheduling
deadline stops new requests and response chunks; pending reads have an inactivity
timeout of at most eight seconds. Partial results state why each branch stopped.

Fetched bytes are sanitized and saved atomically as profile-scoped reference
observations, separate from wallet sync, accounting rows and custody decisions.
Witness stacks, preimages, private wallet material and backend credentials do
not enter the graph. Confirmation/spend status records what the backend observed
at acquisition time; refresh is explicit. Reacquiring observations can change a
saved-case comparison without rewriting the original case.

## Saved investigations and labels

Save records an immutable query result after the server recomputes and checks
its snapshot fingerprint. The fingerprint includes observation, ownership,
custody and active-label inputs; the stored result also has a content-integrity
digest. Load a historical case or compare it against another case/current local
data. Comparisons return added, removed and changed nodes, edges, findings,
exposure, clusters, patterns and feature snapshots, plus coverage changes. Case deletion
does not delete the underlying observations.

Labels are local attribution claims with an explicit source, category,
confidence and revision. Edits/deletions check the current revision and append
history. `cluster_defining` defaults to false. A structured import accepts up to
5,000 labels atomically; it does not silently rewrite existing claims. No entity
dataset is downloaded or assumed to be authoritative.

## Local attribution datasets

Dataset packs are separate from authored book labels. Import local CSV/JSONL
through the generic, am-i-exposed (`address,entity,source`) or Maru92 column
adapter. Supply a manifest containing `dataset_key`, `name`, `version`, `chain`,
`network`, `source`, `license`, `attribution_method` and `visibility` (`public`
or `private`). Optional source/observation/validity metadata retain provenance;
they are the importer's declarations, not a verification of the source's claim.
In particular, historical common-input clustering is a heuristic methodology.
Dataset licenses are independent of adapter code licenses; no external data is
bundled or automatically downloaded.

In the desktop, choose a local file to show the manifest. Check the chain,
network, visibility and file format. **More options** contains the adapter
and replacement ID. Starting a replacement opens these fields automatically.

Preview streams and validates the entire source and returns its SHA-256,
counts and bounded sample. Import requires that hash. Records stage invisibly
in batches of 2,000; only the complete, matching source activates atomically.
Replacing an active dataset also requires its `expected_active_id`. Failures or
cancellation retain the prior active version and leave inspectable incomplete
imports that can be discarded in bounded batches. Complete versions retain
their provenance and can be revoked with `expected_revision`.

Exact domain-qualified transaction/outpoint/script indexes establish matches;
validated addresses normalize to scripts. No truncated hash or Bloom match
grants attribution. Conflicting claims retain separate source records. Queries
support a subject plus chain/network or an exact entity label within a dataset,
with state-bound pagination and explicit historical status. Validity windows
apply at lookup time, not automatically at the transaction's date. Public
observer results admit only public datasets and exclude private book labels.

Limits are 8 GiB/source, 50 million claims and 64 KiB/record. Matching examines
at most 100,000 observed subjects and 5,000 claims; graph analytics have their
own visible bounds. It never loads an entire attribution pack into graph RAM.
A generated one-million-row test imported in 14 seconds with approximately
20 MB additional peak RSS on the development Mac; four matches needed one
indexed lookup. Those measurements are examples, not service guarantees.

The graph/result can be exported as JSON or CSV from the workspace. Exports are
explicit files containing the chosen investigation data. The new local tables
live in the project's SQLite/SQLCipher database and are not authored
accounting records.

## CLI and agents

All interfaces call the same focused core service. Examples:

```sh
kassiber --machine chain-analysis overview
kassiber --machine chain-analysis trace TXID --chain bitcoin --network main --direction backward --depth 8
kassiber --machine chain-analysis path TXID_A TXID_B --direction forward
kassiber --machine chain-analysis entropy TXID --max-states 200000
kassiber --machine chain-analysis entropy TXID --scenario @fee-scenario.json --max-states 2000000 --max-duration-ms 30000
kassiber --machine chain-analysis psbt analyze --file proposal.psbt --network main
kassiber --machine chain-analysis psbt compare --before original.psbt --after proposal.psbt --network main --payjoin @negotiated-parameters.json
kassiber --machine chain-analysis psbt entropy --file proposal.psbt --network main --scenario @fee-scenario.json
kassiber --machine chain-analysis datasets preview --file claims.csv --manifest @manifest.json --adapter am_i_exposed
kassiber --machine chain-analysis datasets import --file claims.csv --manifest @manifest.json --adapter am_i_exposed --expected-sha256 PREVIEW_SHA256
kassiber --machine chain-analysis datasets query --dataset-id DATASET_ID --label 'Exact entity name'
kassiber --machine chain-analysis datasets revoke DATASET_ID --expected-revision 1
kassiber --machine chain-analysis datasets discard INCOMPLETE_DATASET_ID
kassiber --machine chain-analysis cases list
kassiber --machine chain-analysis cases save --title 'Withdrawal route' --query @query.json --expected-snapshot-id SNAPSHOT
kassiber --machine chain-analysis cases compare CASE_ID
kassiber --machine chain-analysis labels import --document @labels.json
kassiber --machine --output plan.json chain-analysis acquire plan TXID --backend my-core --chain bitcoin --network main --direction both
kassiber --machine chain-analysis acquire apply --plan @plan.json
```

`query.json` contains the query object from an analysis result. CLI document
inputs accept a JSON object or `@path`; a machine response envelope is unwrapped
when supplied to a subsequent operation. `labels.json` has `{ "items": [...] }`
with `subject`, `chain`, `network`, `label`, `category`, `source`, `confidence`
and optional `cluster_defining` per item. Commands accept explicit
`--workspace`/`--profile` selectors.

In-app tools include `ui.chain_analysis.query`, `.entropy`, `.cases.*`, `.labels.*`,
`.psbt.*`, `.datasets.*` and `.acquire.{plan,apply}`. `.entropy.start`,
`.psbt.entropy.start` and dataset `.preview.start`/`.import.start`/`.discard.start`
return computation receipts; `.jobs.get` reads progress/results and `.jobs.cancel`
requests cancellation. The CLI uses equivalent synchronous operations. Two
workers, sixteen retained receipts and one-hour expiry bound process memory;
dataset jobs have a thirty-minute work limit. Locking/switching projects clears
file grants and cancels work. A late cancellation does not relabel a committed
import as cancelled. Results describe the submitted snapshot.

Native file selection grants only a purpose/book-scoped token, expiring after
thirty minutes. File identity is checked before bytes/EOF reach the parser;
import additionally checks the reviewed content hash before activation. AI
schemas accept selected PSBT tokens, never paths or raw PSBT text. Mutations
require chat consent; acquisition and dataset import require once-only consent
with server-recomputed effects. Acquisition artifacts and dataset import/
preview provenance are available to providers with full agent access (see
[agent access](ai.md#agent-access)), the default. A provider the user restricted
does not get them; a provider on this device always has full access.
Acquisition cannot inherit session-wide consent: every application needs a
new once-only approval. Denial, cancellation, timeout, changed scope and stale
plans make no node request. Opening the page, planning, inspecting PSBTs and
importing local datasets do not contact node or attribution services. Source
URLs inside dataset manifests remain metadata and are never fetched.

Restricted providers receive a curated topology/amount projection with opaque,
process-and-book-scoped references, instead of public txids, addresses, outpoints,
wallet identities or attribution prose. They can use those references to
continue a query. References expire on daemon restart; re-reading a case creates
new references. Topology and amounts themselves may be identifying: this is
minimized disclosure, not an anonymity guarantee. The desktop's **Ask assistant**
handoff obtains the same projection before constructing the prompt. Read errors
and stale case failures obey the same identity boundary.

## Implementation and verification

The native Rust backend now serves local overview/trace/path queries, synchronous
transaction entropy, saved-case list/get/compare, label listing, and dataset
list/get/exact-query reads through both CLI and daemon adapters. The
[R5 read checkpoint](rust-shell.md#chain-analysis-local-read-checkpoint-r5-partial)
records exact envelope and all-table comparisons. The
[completion checkpoint](rust-shell.md#chain-analysis-psbt-preview-and-receipt-completion-r5)
adds PSBT analysis/comparison/entropy, dataset preview, staged source grants and
the bounded receipt runtime. The AI projection (`crates/ai/src/analysis.rs`)
serves the assistant's view of an investigation.

`crates/wallets` owns immutable evidence indexing (`analysis_index`), the
closed public structure features (`analysis_features`) and authored
investigation operations (`analysis_ops`); acquisition and the AI
projection have separate modules. The CLI and daemon contain thin adapters.
Accounting still comes from journal processing; no investigation-specific
accounting interpreter exists.

Tests include independent topology and partition-count oracles, collaborative
counterexamples, cross-network isolation, confidential values, observer
visibility, stale/reorg/conflicting evidence, indexed scale, save/import
atomicity, concurrent revisions, provider projection and backend budgets.

`./scripts/integration-harness.sh chain-analysis` creates its own disposable
Core 31 Docker node with `txindex` and `txospenderindex`. Five scenarios cover
missing intermediate recovery and saved-case differences, four-script PSBT/Core
parity, two independently signing collaborative wallets, a receiver-signed
Payjoin, and actual relative/absolute lock enforcement. It removes only its own
container on exit; see [the live oracle contract](testing.md#local-chain-analysis-oracle).

Coverage is limited to locally retained Bitcoin and Liquid observations; the
index makes no whole-chain coverage claim. It does not provide a commercial
attribution database or arbitrary-chain analytics. Explicitly enabled local
watches evaluate while the book is unlocked. Research rationale and primary
protocol references remain in [the architecture research](../plan/17-local-chain-analysis.md).

### Local evidence watches

`chain-analysis watches` and `ui.chain_analysis.watches.*` share a typed local
watch service. Desktop actions on an output, current query or saved investigation
preview a baseline before **Start watching**. The existing investigation screen
contains watch status, pause/resume, manual local checking and a paginated inbox.
No initial alert is sent. Resuming catches up from the retained baseline; removing
a watch explicitly removes its inbox history without changing evidence.

Rules cover observed spends, explicit confirmation thresholds, newly supported
paths, direct attribution changes and findings changes. They consume the canonical
observer-visible analysis result. They never acquire data, call a model, assert
ownership, alter custody or book a transaction. A disappearing spend, expired
source, incomplete search or lost subject is missing coverage, never proof of
unspentness or a cleared finding. Confirmation counts require explicit local
observations; a block height or elapsed time does not imply confirmation depth.

Creation requires a keyed SQLCipher book, a bound chain domain or whole-book environment, the
current book identity/environment revision, an observer and a rule version. Generic
saved investigations keep their original cross-chain filters; selected physical
subjects retain their specific domain. Missing network values derive from the
bound domain, and ambiguous bare subjects require disambiguation. The
unchanged preview is verified again at activation. Changing the book/domain or
rule version makes the watch unavailable instead of reinterpreting its subject.
The watch definition, baseline, inbox and progress are local book data. Inbox append and baseline/cursor advancement are one atomic transaction.
Evaluation failures/cancellation leave the previous checkpoint intact.

An unlocked daemon owns a separate identity-checked database connection and checks
committed projection revisions and time-based source expiry. Lock/project switch
cancels and joins the worker before releasing book resources; restart catches up
from durable checkpoints. Notification delivery has a separate receipt and is
at least once. Both wake-up events and the desktop's in-memory notifications are
generic; subjects, attribution text and watch history stay in the encrypted book. The UI
also reads unread inbox state after reconnect, so a missed wake-up loses no event.
There is no OS scheduler, network permission or background AI authorization in a
local watch. Explicit recurring acquisition is a separate policy/service.

CLI example: `chain-analysis watches preview --document @watch.json`, then
`chain-analysis watches create --plan @preview.json`. A definition chooses one
`query` or `case_id` and a `rule` (`output_spent`, `confirmations`,
`connection_supported`, `attribution_changed`, `findings_changed`). Confirmation
rules accept `threshold`. `list`, `inbox --before <cursor>`, `configure --document
@configuration.json`, `acknowledge <id>`, `delete --document @deletion.json` and
`evaluate` use the same daemon service. Configuration/deletion bind `id` and
`expected_revision`; configuration also supplies `enabled`.

## Saved reports affected by chain changes

Completed accounting exports capture installation-local chain dependencies in
`core/filed_report_chain.py`, attached to the existing immutable saved/filed
report snapshot. Dependencies include authoritative observations for booked
journal inputs of the report's assets through its end date. Earlier inputs from
other wallets remain relevant because basis is pooled at profile scope. Eligible
reviewed carrying relations extend this set backwards across rails: an LBTC
result can depend on the original BTC acquisition and its source-pool inputs
through the carry date. Taxable conversions do not inherit that source basis.
This is a conservative engine-input dependency set, not a claim that a particular
lot supplied a disposal. Excluded, unbooked, unrelated-asset and future inputs do
not qualify. Old exports and arbitrary externally registered reports have no
reconstructed dependency history; re-export to capture current observations.

To explicitly mark the exact captured export as filed, use
`reports filed-snapshots create --state filed --saved-snapshot-id SNAPSHOT_ID`.
The original hash, kind, period, wallet/date scope and bounded summaries are
inherited; supplying conflicting values is rejected. Frozen local dependencies
are copied from that saved export, even if current history has since changed.
A local capture record distinguishes an actual export with no chain inputs from
an arbitrary external marker; absent local provenance cannot be reconstructed
through this reference. The original saved marker remains unchanged.

Successful wallet sync publication compares only closed observation facts and
appends linked items to **Chain analysis → Watches**. Confirmed block replacement,
confirmation reversal and explicit observer retraction retain before/after
evidence. The item identifies the original report hash, period and scope.
Repeated observations do not repeat an item; a failed wallet publication rolls
back its items with the source changes. Existing physical confirmation watches
also attach coverage-loss/reversal warnings to dependent reports. Qualified
subjects retain their captured domain and block occurrence; a different domain
or occurrence cannot flag an unrelated report. Missing graph
or wallet coverage is uncertainty, never proof that a transaction disappeared.

The existing report-ready journal rebuild appends exact classification/gain
comparison results. Unconfirmed or unavailable observations remain pending;
authoritative wallet refresh must restore coverage first, or an explicit
observer retraction must establish removal. Marking an item read is only an
inbox receipt. Neither refresh, rebuild nor acknowledgement rewrites the original
export, changes its saved/filed state, or asserts an amended filing. The desktop
item links to the current transaction when it still exists and to journals and
reports for review. Dependencies, chain impact attachments and their resolutions
stay local; no watcher, acquisition permission,
background network call or additional report snapshot system is introduced.

For reports containing balances, asset selection also includes booked holdings
from before the displayed period. Impact resolutions compare only the existing
bounded classification and gain summaries; `no_change` does not claim byte-for-
byte equivalence, unchanged holdings, or a complete replay of every report cell.

Native wallet refreshes retain validated block-hash/height changes even when
confirmation time is unchanged. Such changes generate report-evidence review
items without discarding timestamp-based pricing or replacing unrelated stored
transaction evidence. Generic imports do not gain this observation authority.

## Legacy hygiene compatibility

`ui.privacy_hygiene.snapshot` remains the separate Phase-1 compatibility scorer
over stored transaction JSON and durable wallet inventory. Its native port
preserves advisory tells, collaboration exclusions, inbound attribution and
explicit missing-data states. It performs no acquisition or graph-index write.
Its `coinjoin_pattern` finding uses the [CoinJoin shape rules](#coinjoin-shape-rules)
with impacts 20 (large), 18 (equal output) and 16 (distinct value).
The CLI-launched daemon serves the existing kind; no new CLI command is added.
`reports privacy-hygiene` continues to return the configuration report. See the
[native acceptance checkpoint](rust-shell.md#legacy-hygiene-daemon-acceptance-r5-privacy-legacy).
