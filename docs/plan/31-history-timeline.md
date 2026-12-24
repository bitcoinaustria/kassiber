# 31. Interactive financial history

**Proposed plan G.** The history owner owns a bounded chronological read
and its native desktop presentation. Prototype now with synthetic data.
Integrate with E for private origins, F for missing-history questions and
D for optional investigation handoffs. A desktop owns the onboarding entry
point. Coordinate navigation changes there.

## Three views of the same selection

The [desktop timeline](../reference/desktop.md) covers the full local
selection with UTC activity counts, wallet lanes, paired flows, date zoom
and jumps to documented gaps and reviews. The [daemon](../reference/daemon.md)
and agent can request counts, wallet previews and event slices independently
of the table cursor. Asset totals, coverage evidence, cross-domain edits
and performance measurements remain open.

- **Overview.** Aggregate reviewed flows between wallets, historical accounts
  and counterparties. Keep asset units separate. Selecting a flow opens the
  corresponding period, accounts and direction.
- **Timeline.** Read left to right with a lane for each wallet or account.
  Distinguish exchanges, Lightning, Liquid and historical file-only accounts.
  Compress idle periods with explicit time markers. Show incoming and
  outgoing counterparties, unknown endpoints and gaps. Collapse other
  participants in shared transactions. Only show balances supported by the
  coverage at that time. Unknown spend status is distinct from unspent.
- **Investigation.** Open the existing [Chain Analysis](../reference/local-chain-analysis.md)
  or [payment path](../reference/source-of-funds-review.md) on the same
  reference. Preserve observer, book and network, time range and return
  position. No automatic expansion through a backend.

## Work packages

1. **G0 — Prototype the task.** Render a sparse decade, a dense Lightning
   interval, a large CoinJoin and one missing wallet. Reuse graph interaction
   from `crates/kassiber-desktop/src/provenance/`. Try fit, pointer zoom,
   date navigation, filters and progressive expansion. Validate that users
   can locate an unexplained receipt and the first visible linkage without
   opening every transaction. Measure first paint, interaction latency and
   peak memory on the recorded fixture and hardware before choosing limits.
2. **G1 — Serve bounded history.** The core returns viewport buckets, stable
   event and edge references, exact amounts by asset, time precision, gaps,
   coverage and a cursor tied to a snapshot. Preserve links crossing a page
   or compressed interval. Aggregate dense ranges before rendering. Expose
   filters and equivalent tables through CLI and daemon. Agents may choose
   approved filters and references. All figures come from the core.
3. **G2 — Work through unknowns.** Show actionable questions separately
   from warnings. Offer recent counterparties, own wallet, someone else,
   unknown, skip and next. Use E's review for private answers and F's
   dedicated flows for custody, pricing and evidence. Explicitly preview
   selection scope for bulk actions, list exclusions and permit undo where
   supported. Recheck versions and preserve position after an edit.
4. **G3 — Share deliberately.** Pair color with symbols, line styles and
   accessible names. Provide keyboard and list equivalents, localized
   strings and both privacy modes including tooltips and accessible text.
   Consider playback and image export after review works. Require a separate
   redaction preview and export authorization. Topology and dates may also
   identify a person. Keep recipient PDFs on their existing disclosure path.

## Proof

At overview, filtered and expanded levels the same selected flows must
reconcile without duplicated legs. Unknown time stays unknown. Test a
late import, changed snapshot, narrow layout, hidden amounts, navigation
back from review, keyboard-only completion, stale bulk action and undo.
The screen works offline without an AI provider. A cold read, pan, hover,
filter or zoom triggers no network or model call. Use the desktop scene
and projection checks in [plan 25](25-smart-import.md#delivery-checks-for-all-eight-plans).
