# 32. Privacy-aware coin control

**Proposed plan H.** The privacy analysis owner owns a read-only comparison
of selected Bitcoin outpoints. E supplies the private history and G can
display the result. The shipping boundary remains watch-only. Composition,
payment signing, broadcasting and automatic input selection are outside
this plan.

## Start with a question

The [current comparison](../reference/private-origins.md) accepts two
selected outputs in Privacy Mirror or 2–32 in a local report request.
It distinguishes observed public linkage from the owner's history. The
standalone comparison never constructs a payment.

If I combine these inputs, which previously separate histories might I link?
Use [Privacy Mirror](../reference/privacy-mirror.md) for public exposure,
the existing [PSBT preflight](../reference/local-chain-analysis.md#psbt-preflight-and-payjoin-proposals)
for an explicitly selected proposal, and [plan 29](29-private-provenance.md)
for owner knowledge. Show each perspective separately. Identity verification
is not an anonymity guarantee, and common inputs in a collaborative payment
do not establish common ownership.

## Work packages

- **H0 — Scenario contract.** Write synthetic comparisons now for two
  unrelated origins, previously linked coins, a manually named collection,
  ambiguous history and a collaborative spend. Distinguish newly possible
  linkage, existing linkage and insufficient coverage. Record observer,
  assumptions, source references and limits. A collection name or lock is
  a user preference, never an identity assertion.
- **H1 — Read-only comparison.** Once E2 is available, resolve the selected
  references against one book, wallet inventory, network and current graph
  snapshot. Compare baseline and proposed relationships with the existing
  observer logic. Explain why a link matters and offer history inspection.
  Unknown or stale inputs never produce an all-clear. Keep the decision
  with the user. Recompute after selection, inventory or claim changes.
- **H2 — Surface and interoperability.** Expose the local comparison in CLI,
  daemon and desktop. Return only permitted summaries and opaque references
  to agents, respecting staged-PSBT and MCP boundaries. No arbitrary file
  access, raw proposal, keys, scripts or private identities. Use E4's
  explicit label export for external wallet workflows.
- **H3 — Conditional integration.** If the experimental
  [Pro work](https://github.com/bitcoinaustria/kassiber/pull/1038) later
  supplies an accepted proposal preview on main, let it consume H1.
  Recheck its actual interface and privacy rules at that point. Warnings
  must leave selection, locks, recipients, fees and proposal bytes unchanged.
  H1 and H2 can ship independently.

## Proof

Show a new association for two previously separate histories under the
chosen observer, then add a prior link and verify the warning changes.
Repeat with a missing parent, spent coin, duplicate selection, wrong network,
reorg, changed PSBT and revoked source claim. Test private and public
results separately. Compare the same snapshot across callers. Assert zero
network access, no spending side effects and no private data in default
exports or agent output. Follow [plan 25 checks](25-smart-import.md#delivery-checks-for-all-eight-plans).
