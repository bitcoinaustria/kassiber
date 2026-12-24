# Privacy Mirror

Privacy Mirror summarizes the locally observable exposure of the active profile.
[Chain Analysis](local-chain-analysis.md) is the investigation workbench. They use
one immutable observation index and one implementation of structural rules,
clustering, multi-hop patterns, public attribution and conditional entropy.
Mirror does not maintain its own graph interpreter, weighted score or detector
catalog. Settings → Privacy retains the separate configuration-posture report.

## Surfaces and boundaries

For private owner assertions and a watch-only comparison of selected Bitcoin
inputs, use [Private origins](private-origins.md). It reuses the public
observer without feeding answers back into Mirror.

- Open **Extras → Privacy Mirror** to see a local Bitcoin
  example when a path is available, then a summary of your activity and coverage.
  The **Tools** menu (•••) opens the full investigation, draft spend checks,
  attribution datasets and the assistant when enabled.
  Findings about your spends or outputs take
  priority regardless of severity. Otherwise the summary explains whether
  local transactions or owned outputs are missing, the evidence is insufficient,
  or the checks found only surrounding activity or no findings. Surrounding
  findings never upgrade an unassessed book. The header shows how many findings
  the report returned when it hit the display limit. Each bar counts returned
  personal findings of one evidence type. Select a row to filter by that type
  and select it again to clear the filter. When an observed personal finding
  in that selection has advice, the summary shows it immediately. Small diagrams illustrate script
  reuse and common inputs. They explain a rule without assigning ownership.
  Surrounding activity and executed checks
  start collapsed. Coverage status, gaps and analysis limits stay visible.
  Expand a group to review up to five findings at a time, including their
  assumptions and limitations where available. Both privacy modes replace
  transaction, output and script identifiers with local sequence numbers.
  Findings open Chain Analysis with the public observer, physical subject and
  chain/network preserved. Flow keeps the finding context only for the same
  book, query and snapshot. For a reused script, step through matching outputs
  in the current result. The full graph and table remain available.
  Transaction details
  use the same focused workbench link rather than loading the entire profile's
  Mirror report.
- CLI: `kassiber reports privacy-mirror` returns the same report through the
  shared report service. JSON is schema version 2 inside the existing envelope;
  table/CSV output lists findings and executed-check coverage.
- Assistant: `ui_reports_privacy_mirror` is a read-only local tool. The general
  page prompt reads this safe projection; finding-specific prompts first use
  `ui.chain_analysis.ai_context` to bind opaque references to the displayed
  snapshot. A changed snapshot requires a fresh report.
- PSBT v0/v2 preflight, Payjoin comparison, local dataset management, graph
  exploration and detailed partition scenarios live in Chain Analysis. The
  CLI `reports psbt-privacy` retains its reduced local-inventory what-if adapter
  over the shared parser, features and observer components.

These reads do not sync, discover endpoints, contact nodes, fetch missing
history, select coins, sign, broadcast, rebuild journals or change accounting.
Network acquisition stays an explicit, consented workbench operation. Selecting
an existing connection is not permission to contact it implicitly.

## Reading a path

The desktop offers up to twelve examples from the same public observation.
Each arrow follows an output to a transaction that spent it. A path shows up
to three hops and may include a second input from a different transaction.
The last transaction spends a wallet output or creates one for the wallet.
In the latter case the inputs may all belong to other people. The number of
locally linked inputs can exceed the two highlighted branches. Each station
shows the transaction's observed input and output counts when available.
If the counts are missing or conflict with visible connections, the diagram
marks them unknown. A crop of the graph cannot supply those totals. Wide
layouts draw up to six short strokes on either side for context. Narrow
layouts keep the counts and put the second branch in its own lane.

Select **Public**, **Exchange** or **Recipient** to change the explanation.
The latter two scenarios assume knowledge of the first withdrawal or the
final payment respectively. They do not assert that an exchange or customer
was identified. Selecting a step shows the specific output. Changing
perspective keeps the selection. **Explore path** carries both into
[Chain Analysis](local-chain-analysis.md#investigating-a-movement). Each
amount belongs to a single output. Two successive amounts may differ because
other inputs joined the transaction or because it has other outputs. The
diagram cannot track individual sats or establish a payment between branches.
The CLI and assistant projections omit the desktop examples.

## Evidence and relevance

`core.privacy_mirror` projects `chain_analysis.analyze_snapshot` using the public
observer. Observer visibility is applied before traversal and analytics. Private
wallet ownership only selects relevance: **own spend**, **owned output**,
**received context**, or **nearby context**. Private branch/change metadata,
source-funds narratives and private labels do not become public links.

Mirror groups canonical findings and hypothesis edges by their transaction
anchor. Each result keeps its rule code, evidence authority, assumptions,
limitations, canonical source references and snapshot-bound investigation query.
Counterparty structure is contextual information, not a warning against the
receiving wallet. Own-spend common-input/change hypotheses and script reuse can
need attention, but they remain conditional. Physical spends establish
connectivity, not common ownership, input-to-output allocation or taint.

CoinJoin/Payjoin evidence suppresses common-input and change ownership
assumptions. An imported private collaboration marker is an observer exclusion,
not proof that a passive observer can identify the protocol. Public structural
candidates remain hypotheses. Missing, stale and conflicting observations are
coverage limitations rather than current actionable findings. Duplicate wallet
observations do not multiply physical transactions or linkage findings.

Public attribution uses only locally imported public dataset claims. A sourced
label or path to one is inspectable context, not verified identity, payment or
misconduct. No labels available locally means attribution is unavailable; it
never means an outside analyst has no labels.

## Coverage and computation limits

The report compares examined transactions with locally available transactions,
not the whole blockchain. It lists missing, stale and conflicting nodes, actual
rule-family coverage and stopping reasons. It returns at most 100 findings from
an overview bounded to 2,000 nodes, 6,000 edges and depth 12; counts and omitted
work stay visible. Empty or unowned evidence is unavailable. A report without
priority findings is not a privacy guarantee.

Conditional partition counts use the shared solver on at most 12 selected
transactions, prioritizing own spends. Computation is capped at 5,000 states and
25 ms per transaction, and 300 ms overall. Exact results, proved lower bounds,
unsupported models and omissions remain distinct. Liquid confidential values,
unknown amounts and joint-payment assumptions cannot be filled in by a score.
These counts describe an explicit model, never ownership probabilities. The
workbench can inspect the same transaction with a larger explicit budget and
participant-fee scenarios.

Each report first synchronizes the local analysis index (a no-op when no source
changed; incremental after a sync or edit; a full build only the first time a
book's index is built) and then runs one bounded read. It keeps no report cache
of its own, so every call reflects the committed book. The daemon answers it on
the request loop like other reads. On the ~1,100-transaction demo book a call
with an up-to-date index takes about 0.45 s, after a small change about 0.8 s,
and a first full index build about 4 s.

## Audience projection

**Show local outputs** opens a separate [private comparison](private-origins.md).
Only the explicit action reads the inventory for this panel. The selection,
answers and results stay out of the public report and assistant handoffs.

The desktop daemon receives local physical references for navigation. CLI
exports and AI dispatch instead receive book/process-scoped `ca-ref:` handles
through the existing Chain Analysis provider projection. They preserve rule
codes, counts and limitations while excluding raw chain identities and dataset
prose. Descriptors, xpubs, raw wallet configuration, endpoints, credentials,
derivation paths and raw PSBT bytes are not part of this report.

Legacy private provenance and reviewed source-funds projections remain separate
from this public-observer report. They do not grant public attribution or
accounting authority. See [source-of-funds review](source-of-funds-review.md).
