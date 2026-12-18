# 29. Private provenance and identity exposure

**Proposed plan E.** The provenance owner owns ProvenanceClaim, the
derived history read and its coverage rules. Start E0 on a synthetic graph.
Use B's [evidence references](25-smart-import.md#proposed-shared-contracts)
for durable claims. F can suggest origins, G displays the read and H compares
selected inputs. No dependency on Pro or a model.

## Questions to keep separate

[Private origins](../reference/private-origins.md) currently replays
snapshot-bound assertions from an owner-controlled review and traces
observed Bitcoin inputs. A file supplied by the owner stays outside the
encrypted book. Book-managed claims and off-chain attribution remain open.

| Question | Authority |
| --- | --- |
| What moved? | Observations and their coverage on the correct network |
| Which value remained mine? | Reviewed custody and exact allocations |
| Where did I acquire it and who verified whose identity? | Private owner assertions and their supporting evidence |
| Which histories could an observer link? | Observer-specific graph analysis with assumptions and stopping reasons |
| What basis or tax consequence follows? | Existing journal and country rules |
| What may a recipient see? | The separately reviewed disclosure selection |

[Privacy Mirror](../reference/privacy-mirror.md) describes a public observer.
[Source of funds](../reference/source-of-funds-review.md) explains selected
amounts for disclosure. Neither is a general private KYC classification.
Do not place private identity assertions in public graph labels, transaction
notes, report text or ordinary exported tags.

## Work packages

- **E0 — Specify the model.** Exercise source, payment, account and outpoint
  references on a disposable graph. Separate acquisition method, counterparty,
  payment method, full or third-party verification, no verification, unknown
  and other observed exposure. A bank transfer may reveal a name even without
  platform verification. Treat templates as suggestions. Preserve per-payment
  overrides, disputed evidence, author, revisions and effective dates. Never
  infer verification solely from a venue name or a P2P protocol.
- **E1 — Review private claims.** Provide a cross-wallet inflow and outflow
  worklist, reusable counterparties and recent answers. Confirm, revise,
  reject or undo a batch in one version-bound operation. Preserve history.
  D's suggested labels stay pending. Offer CLI and daemon operations and a
  desktop editor. Use the existing agent gates and a reduced projection
  with opaque subjects and coverage. Keep private identities out of default
  disclosures, including AI results and logs.
- **E2 — Derive origins and exposure.** Follow reviewed internal transfers,
  time-ordered account movements and supported swaps. Carry uncertainty
  across missing dates, allocations and confidential amounts. Show exact
  economic contributions only where supported, with estimates clearly
  distinguished. A common spend may reveal linkage without identifying
  which input funded an output. Stop unsupported propagation across
  collaborative activity, custody gaps and ambiguous pooled balances.
  Keep foreign contributions distinct. Recompute affected paths after an
  edit, undo, re-import or retraction. Bound traversal and disclose limits.
- **E3 — Explain the first link.** Show current UTXOs and per-wallet totals
  with verified-identity, no-verification, mixed, partial and unknown coverage.
  Count each holding once. Show an additional exposure when a previously
  separate history reaches an identity-linked service. Distinguish the first
  observed link in available history from a claim about all past history.
  Include why, when, which evidence and what could change the result.
- **E4 — Interoperate.** Test a versioned opt-in convention with synthetic
  Map Your Sats and Sparrow examples. Reuse the BIP-329 reader and writer.
  Preview selected outputs, labels and disclosure, preserve existing labels,
  separate authored from derived values and ignore unsupported extensions
  safely. A re-imported claim starts as an external assertion. Never
  auto-export private analysis to an adviser, bank or wallet.

## Proof

Start with two unrelated receipts of 0.30 and 0.20 BTC, one verified and
one cash purchase with owner-confirmed lack of verification. Follow change,
then a common spend with a fee and two outputs. Show the first observable
link without inventing a per-output satoshi split. Repeat with a CoinJoin,
missing parent, unknown service, third-party account and later contradictory
claim. Confirm changing only a private label changes the private read while
journals, taxes, custody, public findings and existing bank PDFs stay stable.
Run [common checks](25-smart-import.md#delivery-checks-for-all-eight-plans)
including export opt-in, round-trip conflict, undo and stale projections.
