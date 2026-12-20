# 28. Autonomous investigation with reviewed decisions

**Proposed plan D.** Begin with D0 before adding tools. The investigation
owner owns the evaluation, query surface, InvestigationFinding and checkpoint
lifecycle. Each domain supplies its own validated reads, plans and inverses.
The user can investigate manually with AI disabled.

## Start with the existing assistant

The [offline benchmark](../reference/investigation-benchmark.md) exercises
grouping, totals, paging and owner questions. Run
`kassiber --machine review cases --investigate '{}'` to inspect current
groups. A finding identifies a live question. Durable decisions still go
through the corresponding review workflow.

The [grouped decision path](../reference/custody-resolution.md#review-operations)
can already narrow exact transfer and owner-approved coarse-price plans
to one current finding with exceptions. The snapshot resolves all pages
and binds the selected transactions into a single review artifact.
Durable findings, rejection and supersession remain separate work.

Use [AI tools](../reference/ai.md#tool-use) for review worklists, transaction
search, custody gaps and lineage, local graph queries, source-of-funds paths,
bank purchase suggestions, tax impact previews and visuals. Use
[MCP](../reference/mcp.md) for external agents within the chosen grant.
MCP read cannot refresh stale indexes or journals. Attachments, staged
desktop objects and interactive visuals have different availability in chat.
A local transport can route results to a remote model. Explain disclosure
separately from write permission.

## D0. Benchmark first

Prepare a disposable synthetic book independently of the inbox using the
[shared events](25-smart-import.md#first-shared-example). Add a missing wallet,
an unrelated intermediary with the same shape, a duplicate exchange history,
a collaborative transaction, an unpriced swap, two plausible bank payments
and an imported note containing misleading instructions. Separate the answer
key from visible observations. Mark questions impossible to settle locally.

Give each model the same goal. Ask it to reconstruct unexplained activity,
cite contrary evidence, identify gaps and group the smallest useful set of
owner questions. Run against equivalent snapshots with recorded grant,
projection, model, effort, context and round budgets. Use deterministic
offline tool tests in CI. Actual provider runs require explicit selection
and disclosure of synthetic data and stay outside the gate.

Report correct and missed links, unsupported claims, abstentions, inspected
versus available records, questions, rounds, latency and available usage
costs. Distinguish missing data, denied access, stale indexes, truncated
results, missing tools and model errors. Reject designs that can promote an
unsupported claim, alter a book during inspection or disclose a planted
secret. Keep aggregate findings and synthetic regression cases. Do not
introduce transcript logging. Rank tool changes by demonstrated failures.

## Proposed work packages

1. **D1 — Bounded investigation reads.** Start with the first repeatable
   failure. Extend existing tools where possible. Offer typed filters,
   groupings, sums by asset, date ranges, stable paging and related evidence
   by opaque reference. Enforce book, network, observer and snapshot limits
   before aggregation. Return coverage, omissions and conflict reasons.
   No SQL, arbitrary expressions, filesystem paths, generic command dispatch,
   credentials or wallet configuration. A can supply safe counts and mapping
   proposals for user-selected admissible inputs. Unknown files, raw wallets
   and private bank text stay inaccessible.
2. **D2 — Findings.** Reuse [saved cases](../reference/local-chain-analysis.md#saved-investigations-and-labels)
   for graph snapshots. For cross-domain work record a proposed explanation,
   evidence for and against, alternatives, missing information, scope and
   source revisions. Allow owner review, rejection and supersession. Mark a
   finding stale when its dependencies change. Recheck before use and retain
   the reason. A confirmed explanation still needs the applicable domain
   action to change custody, provenance or tax inputs.
3. **D3 — Grouped decisions.** Let the model select the next question and
   propose groups. Show the owner affected records and exceptions, allow
   splitting, and preview consequences through existing review plans. Respect
   operation limits, unchanged artifacts, grants, consent, receipts and
   applicable restore or undo paths. A single answer cannot authorize
   unrelated effects. Domain owners validate every action.
4. **D4 — Continue later.** Add a user-started, cancellable investigation
   with explicit budgets for work, provider calls and elapsed time. Resume
   from scoped progress, finding IDs and cursors. Revalidate permission,
   book, input versions and disclosure on resume. Revisit changed evidence
   and avoid repeating confirmed writes after an interrupted response.
   A checkpoint contains no raw prompts, private files or model reasoning.
   Never start model calls, refreshes or acquisitions on open or on a timer.

## Proof and handoff

After D0, publish a failure table and the smallest tool change justified by
each example. D1 can use fixtures until A and B expose approved projections.
D2 uses B's reference contract. D3 and D4 depend on findings and existing
review services. F, G and H consume the same references and stale state.
Test restricted and full access, [permission modes](../reference/ai.md#permission-modes),
[broker capabilities](../reference/operator-broker.md#capabilities), MCP
grants, prompt injection, revoked consent, book switches, cancellation,
restarts and incomplete pages. Include assisted and manual paths in the
[common checks](25-smart-import.md#delivery-checks-for-all-eight-plans).
