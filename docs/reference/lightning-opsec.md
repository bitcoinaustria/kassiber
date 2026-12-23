# Lightning data — what to store, what to discard

Lightning nodes expose much more operationally than on-chain wallets do.
Kassiber's job is local-first Bitcoin accounting and tax reporting; the
node's API surface contains everything from preimages to route hop pubkey
lists that the routine tax/report computation does not need and that
carries meaningful privacy cost if the local database leaks. This
document is the discard policy the LND and Core Lightning clients under
[`crates/chain/src/lightning/`](../../crates/chain/src/lightning.rs) must apply
*before* they fill the `NodeSnapshot` shapes that cross the daemon
boundary.

The guiding principle:

> **Store the minimum that answers the tax question for you, plus the
> minimum that lets you defend that number under audit, and discard
> everything whose only purpose would be to deanonymize someone else.**

## Tier 1 — never store (drop at the adapter boundary)

For BTCPay Lightning and LNURL receipts, Greenfield can repeat the encoded
invoice in the payment prompt, nested payment and flattened payment list.
The BTCPay adapter drops the destination, payment link and prompt's
additional data before storing these records.
This applies when records are imported or refreshed. It does not rewrite
previously stored evidence on opening a book.

These fields are **not needed for routine tax/report computation**. They
are discarded at the adapter boundary, never persisted to SQLite, never
present on a `NodeSnapshot` field, never logged, never in diagnostics
bundles.

- **Preimages** (`payment_preimage`). Proof-of-payment material; a leak
  lets a third party forge proof that they paid an invoice they did
  not pay.
- **Payment secrets** (`payment_secret`). A leak enables payment
  probing and MPP-attack vectors against the issuer.
- **Full encoded bolt11 strings**. The string bundles `payment_hash` +
  `payment_secret` + route hints into one blob that operators
  routinely paste into support tickets. Decode it once, keep the
  decoded fields you actually need, throw the encoded form away.
- **Route hop pubkey lists** from `listsendpays` / `listpays`. The
  intermediate hops are the only place outside the sender where the
  full path exists; persisting them turns the DB into a
  payment-deanonymization tool. Keep `total_amount_sat` + `total_fee_sat`
  + destination pubkey only (and only the destination if you need it).
- **Route hints decoded from received invoices**. They reveal the
  *issuer's* private-channel peers — Kassiber should not undo someone
  else's confidentiality decision.
- **`failure_source_pubkey`** from failed payment attempts. Reveals
  which nodes you tried; no contribution to routine tax computation.
- **Macaroons, commando runes, TLS keys, Unix socket paths, RPC URLs**.
  SQLCipher-encrypted `backends.config_json` only, gated by the
  reveal-token round-trip. Never in envelopes, AI tool output, logs,
  diagnostics bundles, or a child process's argv or environment.
  `lightning-cli` takes a commando rune only in argv, which every local
  user can read, so Core Lightning commando connections are refused before
  any process starts (`ClnReportClient::new`); see
  [Core Lightning read-only sync](backends.md#core-lightning-read-only-sync).

### Evidence vault (future opt-in)

Operators who need proof-of-payment for legal disputes, full invoice
replay for corrupted-bookkeeper recovery, or chain-of-custody records
for audits can opt into an explicit encrypted evidence-export path
(out of scope for the scaffold; tracked as a follow-up in
[`TODO.md`](../../TODO.md)). Even then, evidence vault material must
be excluded from normal daemon, AI, and diagnostics surfaces. The
default daemon path remains the discard policy above; the evidence
vault is a separate, explicit, additive workflow.

## Tier 2 — aggregate, don't itemize

Per-event records are where rich node APIs leak the most. The accounting
answer almost always wants aggregates; the per-event detail is for
audit-trail confidence and reconciliation.

- **`listforwards`** → daily-per-channel routing revenue/cost rows.
  Per-forward records are a complete log of "X paid Y through me"
  patterns. Persisting them at the day-per-channel grain covers
  routine tax/profitability reports. Even daily granularity reveals
  weekday/weekend patterns, business hours, and holiday surges when
  combined with `short_channel_id` (which encodes the open block
  height) and capacity; operators with strict counterparty privacy
  requirements should consider weekly or monthly buckets, or accept
  that the local DB is an operational record and treat backup paths
  accordingly. Per-event retention may be legally required in some
  jurisdictions (mixed VAT regimes, EU cross-border counterparty
  classification); the default should be aggregated, and per-event
  retention should be explicit opt-in with explicit boundary
  redaction. If an adapter keeps per-forward rows for audit defense
  (Austrian record-keeping under § 132 BAO is 7 years), it MUST drop
  the peer pubkeys — channel id is enough for self-reconciliation;
  the peer pubkey is what creates the deanonymization graph.
- **Balance snapshots over time.** Daily bucket with finite retention
  (suggested: 13 months — covers a full tax cycle plus one). One row
  per sync is a payment-flow oracle. The scaffold's
  `NodeSnapshot.total_local_balance_sat` is the current snapshot; if an
  adapter persists historical balances, it must bucket. Daily buckets
  still leak weekday/weekend behavior and salary-day inflows when
  paired with capacity; weekly or monthly buckets are appropriate when
  counterparty privacy matters more than reconciliation detail.
- **Bookkeeper income (CLN `bkpr-listincome`).** Persist only rows that
  *become* wallet transactions (received invoices that are income).
  Routing fees and rebalance fees are already in the
  `NodeRoutingSnapshot` aggregate — itemizing them again as wallet
  transactions double-counts and inflates disclosure surface.
- **Payment memos and invoice descriptions.** Store when the user opts
  in for an invoice trail (they're critical for income classification:
  "Consulting Q2 invoice" vs anonymous). Treat as PII: never expose
  through AI tools, redact in shareable exports.

## Tier 3 — store with boundary redaction

Some data legitimately needs persisting but is identity-linking.

- **Operator's own node pubkey** (`NodeSnapshot.pubkey`). Needed for
  reports; tag as sensitive — never in AI tool output, never in CSV
  exports unless explicitly requested, never in diagnostics bundles.
- **Channel funding outpoints** (`NodeChannel.funding_outpoint`). Needed
  to reconcile the L1↔LN swap match (Kassiber already does this via
  `payment_hash` for Boltz/submarine swaps). Tag as identity-linking;
  diagnostics and AI tool surfaces should strip them.
- **Peer pubkeys on public channels**. Already in network gossip, so
  marginal privacy cost is near zero — keep for self-reconciliation.
- **Peer pubkeys on private channels** (`is_private=True`). The peer
  chose private gossip for a reason. Kassiber must not undo that
  decision. `NodeChannel.peer_pubkey` is intentionally
  `Optional[str]`; adapters MUST pass `None` for private channels
  unless the operator has explicitly opted in to identifying their
  private peers in the local DB.
- **Peer aliases.** User-content from gossip — treat like wallet
  labels (no AI exposure, not in shareable exports).

## Authored vs. received invoices

When an adapter ingests Lightning invoices, the privacy model differs
by direction:

- **Invoices you issued** — the route hints in the bolt11 are *your*
  private channels you chose to offer. Keep if useful for
  reconciliation; the hints don't add tax value beyond amount + memo.
- **Invoices you paid (someone else issued)** — the route hints reveal
  *someone else's* private-channel topology. Drop them entirely. Keep
  amount + memo + destination pubkey + total fee.

In both cases: drop the encoded bolt11 blob, drop the
`payment_secret`, keep the decoded structured fields you actually need
(amount, memo/description, `payment_hash`, timestamp, expiry).

## Storage envelope matters

The same data has different sensitivity depending on where it ends up:

- **SQLCipher-encrypted local DB** that never leaves the operator's
  machine: a Tier-2 itemization tradeoff trends toward "keep more for
  audit defense."
- **Backed-up DB** (cloud sync, automated backups): private-channel
  peer pubkeys, routes, and memos in a backup behave like a public
  leak the moment that storage is compromised. Trend toward "keep less."
- **Diagnostics bundle / support ticket export**: Treat as if it will
  be read by a stranger. Strip Tier 3 identifier-linking columns
  (operator pubkey, peer pubkeys, funding outpoints, payment memos)
  before serializing.

## Type enforcement

The shapes in [`crates/chain/src/lightning/snapshot.rs`](../../crates/chain/src/lightning/snapshot.rs)
encode the policy where they can:

- `NodeChannel.peer_pubkey` holds the node's value for public channels only;
  the clients set it to null for a private channel.
- `NodeChannel.short_channel_id` and `NodeChannel.funding_outpoint` pass a
  format-only validator when the client builds the channel
  (`validate_short_id`, `validate_outpoint` in `lightning.rs`). The validator
  does not verify the block height or that the txid exists; it rejects free
  text, JSON blobs, pubkeys, and similar smuggling attempts.
- `NodeForward` carries short channel ids and peer **aliases** only — no
  peer pubkeys. This is deliberate; do not add a peer pubkey field for
  forwards. Its `status` is a fixed categorical string, so raw node error
  strings (which may include `failure_source_pubkey`, payment hashes, or
  route-hint JSON) have no field to pass through.
- `NodeSnapshot` has no fields for preimages, payment_secrets, or bolt11
  strings. There is nowhere for a client to "accidentally" forward them; they
  must be discarded at the client boundary.
- The clients expose reads only — there is no pay, close, withdraw, or open
  surface, by construction. The capability block the daemon returns holds
  coarse booleans (`nodeSnapshot`, `routingProfitability`, `channelBalances`,
  `channelLifecycle`, `forwardEvents`, `invoiceActivity`, `paymentActivity`,
  `onchainBalance`) and must not contain endpoint URLs, peer ids, channel ids,
  descriptors, tokens, or wallet config.

### What a sync stores for the Lightning result

`reports lightning-profitability`, its CSV export and
`ui.reports.lightning_profitability` read the book and contact nothing. The
node syncs store what they need in `lightning_node_records`
([`earnings.rs`](../../crates/chain/src/lightning/earnings.rs)):

| `record_type` | One row per | Holds |
| --- | --- | --- |
| `forward_day` | UTC day and outgoing channel | routing fees earned, amount forwarded |
| `rebalance_day` | UTC day and outgoing channel | fees of payments that settled the node's own invoice |
| `channel_cost` | channel and transaction | the mining fee this node paid to open, close or sweep the channel, or `unknown` |
| `channel_funds` | channel and open or close | what it brought into or took out of the node's channels |
| `channel_state` | channel | short id, size, who opened it, open or closed, a public peer's alias; for an open one what it can send and receive, and whether its peer was connected |
| `node_funds` | node | its own balance over open channels and in its on-chain wallet |

The last two hold the latest sync only. Each sync overwrites them, so the book
never collects a history of channel balances, which would tell payments apart
(Tier 2).

A peer's alias is public gossip. LND adds it to its channel list when asked
(`peer_alias_lookup`); for Core Lightning the sync looks up each public
channel's peer in the gossip the node already holds (`listnodes <id>`). A
private channel's peer is neither looked up nor named.

No route, peer key, invoice or payment is among them. Of a payment's route
only the first hop is read, which is the node's own channel. A day's sums
never shrink: a smaller sum on a later sync means the node pruned part of that
day (`autoclean`), not that it earned less.

**Where the costs come from.** Core Lightning's bookkeeper states every mining
and rebalance fee with its channel (`bkpr-listincome`); fees of its own
on-chain wallet are no channel's cost. LND states none, so they are its own
arithmetic over its wallet's transactions (`/v1/transactions`): the funding transaction's
fee, split evenly over the channels it opened; for the opener, what a closing
transaction leaves out of the channel's capacity, and an anchor nobody swept;
a sweep's inputs less its output. A fee that cannot be computed that way, or a
macaroon that may not read on-chain transactions, leaves the cost `unknown`.
So does a Core Lightning channel the node opened without a fee in its
bookkeeper, because other coins funded it. It is never estimated and never
counted as zero. A fee once known stays known when a later sync cannot read it.

**When a read fails.** Core Lightning's result rows are written only by a sync
that read channels, forwards, payments and the bookkeeper's income and events.
Otherwise the rows of the last complete sync stand, and the report ends with
that sync's day.

### The Lightning result

Result = routing fees earned − rebalancing fees − channel mining fees, over
whole UTC days. Fees on the owner's own payments are stated beside it: they
would be paid without a routing node too. A channel funded by another wallet
of the book takes that wallet's recorded transaction fee. Fees no listed
channel explains are reported as `unattributed`.

Average funds are the node's own balance over time, rebuilt from
`channel_funds` and the wallet's ledger rows. They are stated only when that
arithmetic reproduces `node_funds` to the satoshi LND rounds each channel to;
otherwise history is missing and the figure is null. The yearly rate also
needs every mining fee to be known and 30 days of history.

The report also states the node as the last sync left it (`now`): funds in
channels and on-chain, and what it can send and receive. That is each side's
balance less the reserve it must keep, over channels whose peer was connected.
A channel the last sync no longer listed is `closing`: LND lists a channel
neither as open nor as closed until its close is settled on chain. A range
that begins after the last sync has no result, which is not a result of zero.
A fee without a date counts in ranges that begin before the sync that first
saw it.
`series` splits the same fees into calendar steps in UTC: days up to 45 days,
weeks up to 190, months up to three years, then quarters. The desktop's node
page is drawn from this report alone and contacts no node.

The CSV has one line per channel and leaves peer names out. It is written
through the shared CSV writer; storage failures use `export_write_failed`, and
a node that was never synced refuses with `lightning_result_unavailable`.

### Complete histories

LND histories page to exhaustion: only an empty page ends one. Any non-empty
page whose cursor does not advance refuses with `lightning_history_incomplete`,
whatever its size, because a proxy may cap pages below the requested size.
These reads occur only within an explicit sync or snapshot; constructing an
adapter contacts nothing.

### AI tool surface redaction

The daemon's AI dispatch path swaps the full payload (`NodeSnapshot::to_dict`
and the full Lightning result) for the redacted variants
(`NodeSnapshot::to_ai_dict` and the AI projection of
`ui.reports.lightning_profitability` in `crates/ai/src/projections.rs`). The AI payload drops the operator's own
`pubkey`, every channel's `peerPubkey` / `peerAlias` / `shortChannelId`
/ `fundingOutpoint`, every forward's peer aliases and short channel
ids, and the result's per-channel rows. The desktop / CLI
surface still returns the full payload — it is the operator's own
data, displayed in their own UI. The AI redacted shape applies even
when the operator owns the connection because tool transcripts are
easier to leak than the GUI.

When in doubt, discard. Adding a Tier-2 record later is a small change;
revoking it from a leaked DB is impossible.

## Acquisition boundary

`LndReportClient` and `ClnReportClient` in `kassiber_chain::lightning` serve
the node snapshot, the Lightning backend test and the wallet sync. All raw
response parsing stays inside them, with no raw-body error previews. Private
peer ids are used only inside a request to resolve aliases; a missing alias
becomes `private peer`. LND's alias lookup errors and Core Lightning's `alias`
object, which holds the channel's short ids, are never shown as a peer's name.

Exact-action grants cover book, profile, connection, window and private
backend configuration, with fresh checks between resources. Missing or revoked
consent, changed scope, offline mode and the product no-egress switch refuse
even local nodes and subprocesses. The fixed read-only subprocess API and its
consent, cleanup, observer and RAM-metadata boundaries are described in
[CLN acquisition egress](rust-port-egress.md#cln-profitability-subprocess-acquisition-r5-preparation).
