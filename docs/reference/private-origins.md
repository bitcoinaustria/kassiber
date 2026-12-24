# Compare the histories of Bitcoin outputs

Use this local, watch-only read to ask whether combining specific unspent
outputs could expose a connection between histories. It reads stored wallet
inventory and uses the same public observer as PSBT privacy. It never syncs
or fetches a parent, chooses inputs, changes locks, constructs a transaction,
signs or broadcasts. For an actual proposal use the separate
[PSBT preflight](local-chain-analysis.md#psbt-preflight-and-payjoin-proposals).

## Compare two outputs on desktop

Open **Extras → Privacy Mirror → Show local outputs**. Select two unspent
Bitcoin outputs, even across different pages, then choose **Compare selected
outputs**. The panel shows what an observer could infer above the two
selected coins. Expand a coin to inspect its wallet ID and outpoint.
For a joint payment, enable the joint payment option before comparing.
A common spend alone cannot prove common ownership.

The explanation uses your optional answers about identity verification
and other identifying evidence. Leave the verification question open if
you do not know the origin. The comparison cannot verify live balances or fill gaps in
wallet history. Changing a selection or answer clears the previous result.

**Clear and close**, leaving Privacy Mirror, switching books, locking or
enabling either privacy mode discards the comparison. Starting a book
refresh clears it immediately. Wait for sync to finish before reopening it.
The desktop keeps answers in this panel only. It never writes a review file,
changes the public report or sends selected outputs to the assistant. For
more than two outputs or a revision history, use the local CLI workflow.

## Review a snapshot

Run `kassiber --machine reports private-origins` for the current book. The
optional `--workspace` and `--profile` selectors work as on other reports.
Inspect the network, holdings, omitted rows and worklist. Copy the snapshot
and two current outpoints into a **private** UTF-8 JSON file. The same
outpoint can appear once in the selection and once in each revision.
For example, after replacing the placeholders with your own values, save

```json
{
  "schema_version": 1,
  "snapshot": "SNAPSHOT",
  "network": "main",
  "selected": ["A:0", "B:0"],
  "batches": [{
    "revision": 1,
    "author_ref": "owner",
    "changes": [
      {"subject":"A:0","action":"confirm","method":"exchange","payment":"bank",
       "verification":"full","other_exposure":false,"evidence_ref":"receipt-1"},
      {"subject":"B:0","action":"confirm","method":"p2p","payment":"cash",
       "verification":"none","other_exposure":false,"payment_ref":"payment-2"}
    ]
  }]
}
```

Run `kassiber --machine reports private-origins --review-file review.json`.
Use a regular local file without symlinks or parent-directory components.
Omit `--review-file` for inventory alone. An empty path fails validation.
For a public comparison alone omit `batches`. For a review without comparison
omit `selected`. For a possible collaborative payment set `collaborative`
to true alongside the selection. The [desktop daemon](daemon.md#desktop-invoke-contract)
requires the active book's `expected_scope` and accepts this object as
`review`. Omit `review` to inspect the inventory. It accepts no file path
or book override.

Protect the file and the output as sensitive data. The file stays outside
the book, its encryption and its backups. The caller keeps the revision
history. Kassiber reads the file only on request, never stores or signs it,
and cannot authenticate its author or detect edits made outside the app.
The result includes outpoints, wallet IDs, amounts and review categories.
Keep it out of shared terminal captures. References to people, accounts,
payments, sources and documents stay in the review. The private read has
no assistant, MCP, disclosure, BIP-329 or automatic export route. It changes
no tags, journals, tax inputs, custody decisions, public labels or reports.

## Decisions and uncertainty

Each batch has a sequential revision starting at 1 and an `author_ref`.
Use `confirm` for a new answer, `revise` for a replacement. The named
outpoint is the subject of the answer. Reusing an account or counterparty
reference never applies an answer to another payment.

- `method` accepts `exchange`, `p2p`, `gift`, `income`, `other` or `unknown`.
  Use `service` only for an outgoing `spend:TXID` subject from the worklist.
- `payment` accepts `bank`, `cash`, `card`, `crypto`, `other` or `unknown`.
- `verification` accepts `full` for your identity, `third_party` for someone
  else's, `none` for confirmed absence of verification, or `unknown`.
  Record independent evidence such as a bank transfer revealing a name in
  the required boolean `other_exposure`. No venue implies verification.
- Optional `effective_at` records a date or timestamp for the assertion.
  `source_ref`, `account_ref`, `payment_ref`, `counterparty_ref` and
  `evidence_ref` are optional local references. Use 1–96 ASCII letters,
  digits, dots, underscores, colons or hyphens for all references.
- To withdraw or contest an answer, append a change containing just the
  subject and `"action":"reject"` or `"action":"dispute"`. To review an
  output as continuing earlier history, use `"action":"continue"`.
  These three actions also accept an optional `evidence_ref`. To undo the
  latest active batch, append a batch like
  `{"revision":3,"author_ref":"owner","undo":2}` without `changes`.

The whole review must validate against the current database, profile,
network, inventory and graph. The public observer supports mainnet, testnet3,
public signet and regtest. Regtest requires a bound chain instance.
Mixed histories and testnet4 are unavailable for this comparison.
After a stale result inspect the current holdings again before
reusing any decisions. No claim can add a coin to the inventory. A current
holding counts once under its wallet's coverage category. Amounts are decimal
strings in integer msat. A mixed history lists possible origins. It gives
no per-origin amount or input-to-output allocation. An observed link is the
earliest one found on the examined paths. It cannot establish that the
histories were previously anonymous.

A continuation follows only wallet inventory inputs of an observed spend.
Missing inputs, unsupported amounts, missing dates, collaboration and
disputes limit the result. Unreviewed and unavailable history remains
unknown. This read does not follow pooled accounts, assets other than BTC,
off-chain swaps or transactions outside retained inventory. It cannot
establish live chain freshness. Check sync coverage separately.

Selections accept 2–32 distinct current outpoints. Each pair reports public
linkage separately from owner history. An existing public cluster is a
hypothesis. A new link is possible under ordinary common-input assumptions.
Insufficient evidence gives no assurance. Compare the referenced outputs in
[Chain Analysis](local-chain-analysis.md) before drawing conclusions.
Public traversal uses the reduced PSBT baseline limits of 2,000 nodes, 6,000
edges and depth 12. Reaching a limit or encountering missing, conflicting or
stale history makes the public comparison inconclusive. An output with no
observed successor is an expected endpoint for this historical comparison.
It still needs separate confirmation of its current status. Your reviewed
identity evidence remains separate from public coverage.

The private walk allows 4,096 visits across holdings and
depth 32. The review accepts up to 512 batches and 1 MiB.
