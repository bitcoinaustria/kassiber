# Balance checkpoints

A balance checkpoint is a balance someone other than the book reports for one
wallet at one time, compared with the balance the book gives that wallet at
that time. It is the most direct signal that an import or sync is complete:
when an exchange says the account holds 0.5 BTC and the book holds 0.4 BTC
for the same moment, history is missing.

Checkpoints are diagnostics, like
`kassiber_custody::quantity::balances::compare_wallet_balances`. They never
change custody, journals, cost basis, tax results or report blockers. A
differing checkpoint is a review item and a readiness warning ("the source
may be incomplete"), never an automatic correction.

The model lives in `crates/wallets/src/checkpoints.rs`; the derived chain
checkpoints and the request adapter in `crates/workspace/src/balance_checks.rs`.

## Origins

| Origin | Where it comes from | Stored | Created by |
| --- | --- | --- | --- |
| `api` | the exchange's own BTC balance, which the exchange contract already reads in the user's sync ([balances](exchange-contract.md#balances)) | yes | `wallets sync-<exchange>`, `ui.connections.exchange.sync` |
| `file` | the running balance after the last row of an imported file | reserved | not produced yet (see [limits](#limits)) |
| `chain` | the unspent outputs the wallet's last sync stored (`wallet_utxos` under the same source filter as the overview's chain balance), as of that refresh's `last_seen_at` | no, derived on every read | nothing: reading it opens no connection |
| `node` | the Core Lightning bookkeeper balances (`balance_snapshot` records, on-chain wallet plus channels) of the wallet's last successful node sync, as of its completion | no, derived on every read | nothing: reading it opens no connection |
| `node` (holdings check) | a Bitcoin backend's answer to a [holdings check](#checking-against-a-backend): the wallet's coins unspent at its tip, as of the moment it was asked (scope `known_outputs_unspent_at_tip` or `known_scripts_unspent_at_tip`) | yes | `wallets checkpoints check`, `ui.wallets.checkpoints.check` |
| `manual` | the user's own entry, e.g. from a statement, or a CSV import | yes | `wallets checkpoints add\|import`, `ui.wallets.checkpoints.add\|import` |

Stored checkpoints come only from an explicit action: a user-triggered sync,
import or holdings check, or a manual entry. Reading and comparing checkpoints uses stored
data only and opens no socket, HTTP request, RPC or probe.

### Exchange syncs

An exchange sync stores the provider's balance it already read as an `api`
checkpoint; there is no second balance read, extra request or background
read. `execute` (`crates/wallets/src/file_import/exchange_api.rs`) records it
with the imported rows, in a nested `WriteLock` inside the sync's write, before
the route is rechecked for publication:

- `asset` `BTC`, `amount_msat` the contract's whole-msat figure, `as_of` the
  balance's own time, `scope` the exchange's balance scope (the same text as
  `reported_balance.scope`), `origin_ref` `<kind>:api:<backend>`.
- The envelope adds `balance_checkpoint_id`; `provider_balance` and
  `reported_balance` are unchanged.
- An unknown figure (`provider_balance.status` `unavailable`) stores nothing.
- A checkpoint that cannot be stored rolls back alone; the sync still imports
  its history and reports `provider_balance`, without `balance_checkpoint_id`.
- A sync that fails, or whose route is revoked or goes offline before
  publication, stores neither rows nor checkpoint.
- A sync whose balance read itself fails keeps the
  [contract's](exchange-contract.md#balances) behaviour: an exchange that
  states its balance fails the sync closed on an answer it cannot read
  exactly.

Which exchanges state a balance, and which balance it is, is listed per
exchange: [Binance](rust-exchange-sync.md#request-sequences) (`spot_free_plus_locked`),
[Bitpanda](bitpanda.md) (`wallets_balance_after_latest_transaction`),
[Bitvavo](bitvavo.md) (`spot_available_plus_in_order`),
[Bitstamp](bitstamp.md) (`account_available_plus_reserved`),
[Bitfinex](bitfinex.md) (`exchange_and_funding_wallets`) and Bitcoin.de
(`account_statement_balance_after_last_booking`). Kraken and Coinbase syncs
read no balance and store no checkpoint. A differing checkpoint names what its
scope covers (`checkpoints::scope_note`), e.g. that Binance's API history does
not import spot trades.

### Checking against a backend

A holdings check asks one Bitcoin backend which of a chain-synced wallet's
coins are unspent now, independently of the wallet's last sync. It is how a
book is checked against the user's own node: a coin the book holds that the
node sees spent means a missed spend or a stale sync, and a coin the node sees
on one of the wallet's scripts that the book lacks means a missed receipt.

`wallets checkpoints check --wallet W [--backend B]`,
`ui.wallets.checkpoints.check {wallet, backend?, expected_input_version?}` and
the assistant's `ui_wallets_checkpoints_check`:

1. read the wallet's stored coins (`wallet_utxos`, BTC, under the wallet's
   chain checkpoint source filter): its unspent outputs and every script it
   has received to (`script_pubkey`, else the script its address encodes).
   Wallets that are not chain-synced Bitcoin are refused;
2. resolve the backend (the named one, else the book's default) and refuse
   one on another network than the wallet's;
3. ask it, with no write lock held, at one tip:

   | Backend | Asked | Coverage (`scope`) |
   | --- | --- | --- |
   | Bitcoin Core RPC | `getbestblockhash`, `getblockheader`, then `gettxout <txid> <vout> true` per unspent coin the book holds, then the tip again | `known_outputs_unspent_at_tip`: only coins the book knows |
   | Esplora / mempool | `blocks/tip/hash`, `blocks/tip/height`, then `scripthash/<hash>/utxo` per known script, then the tip again | `known_scripts_unspent_at_tip`: every coin on a script the book knows |
   | Electrum | `blockchain.headers.subscribe`, then `blockchain.scripthash.listunspent` per known script (batched), then the tip again | `known_scripts_unspent_at_tip` |

   Mempool coins count. A tip that moves during the check (or a Core
   `gettxout` answered at another block) is asked again once, then refused
   (`chain_moved`) with nothing stored. A wallet with more than 2,000 coins
   (Core) or scripts (Esplora, Electrum) is refused before anything is
   contacted;
4. store the total as a `node` checkpoint (the table's `origin` CHECK already
   admits `node`, so no schema change; the scope tells it apart from a
   Lightning node's derived checkpoint): `as_of` the moment the backend
   was asked, `scope` as above, `origin_ref` `<kind>:check:<backend name>`,
   `note` `Block <height> (<hash>)`, and compare it as in
   [Comparison](#comparison). The daemon's `expected_input_version` binds the
   write to the book that was read.

The answer is the stored checkpoint with its comparison, plus `check`: the
backend's name and kind, the tip height and hash, the coverage, how many coins
or scripts were asked about, and `differences`: `matched`, `spent_on_backend`
(the book holds it, the backend does not), `not_in_book` (the backend holds it
on a known script, the book does not) and `amount_differs`, each a count and
up to 20 outpoints with msat amounts. Scripts, addresses and URLs are never
listed. Neither coverage sees coins on scripts the book never learned; a sync
does that.

The check is one explicit request to that backend: offline mode and
`KASSIBER_NO_EGRESS` refuse it, and it tells the backend which coins or
scripts the user holds, so use your own node (see
[external requests](privacy-and-security.md#external-requests-complete-list)).
Like every checkpoint it never changes custody, journals, basis or tax
results; a differing check is a review item and the readiness warning below.

## Storage

`balance_checkpoints` (additive; see [database compatibility](database-compatibility.md)):

| Column | Meaning |
| --- | --- |
| `id`, `workspace_id`, `profile_id`, `wallet_id` | the wallet's book; deleting the wallet or book deletes its checkpoints |
| `asset` | `BTC` or `LBTC`; anything else is refused (altcoins and stablecoins by name) |
| `as_of` | UTC ISO-8601 instant the balance refers to |
| `amount_msat` | exact integer msat, non-negative |
| `origin` | `api`, `file`, `chain`, `node` or `manual` (only `api`, `file`, `node` from a holdings check, and `manual` are written) |
| `scope` | which balance it is, e.g. `spot_free_plus_locked` |
| `origin_ref` | the source, e.g. `binance:api:<backend>` or `csv:<file name>` |
| `attachment_id` | an existing attachment holding the statement (optional) |
| `note`, `created_at` | |

Recording an identical checkpoint again (same wallet, asset, origin, time,
amount, scope and note) adds nothing, so a replayed sync or re-imported file
is idempotent.

## Comparison

For each checkpoint the book balance is the sum of the wallet's
`journal_quantity_postings` (`location_kind = 'wallet'`, same asset) dated at
or before `as_of`, in exact msat. The result is:

- `matches`: the reported amount equals the book balance exactly. Tolerance
  is zero.
- `differs`: with `difference_msat` = reported minus book (positive when the
  source holds more). The message names quarantined transactions of the
  wallet (which may be missing from the book balance: a quarantined row may
  or may not keep its quantity) and excluded ones (which are not in it) and,
  for scopes that can
  legitimately differ, what the reported figure covers.
- `unknown`: not comparable, with a reason: `journals_stale`, `no_history`,
  `before_coverage`, `undated_postings` or `after_last_sync` (a `chain`
  checkpoint the book's later postings could explain). A posting or row
  dated with the unknown-time placeholder counts as undated, not as 1970.

Times typed by the user are a date (`2024-12-31`: the whole UTC day) or a
date-time with an explicit offset; a date-time without an offset is refused.
BTC amounts are plain decimals with at most 11 fractional digits.

## Reading

`report(profile, wallet?, history)` lists every wallet with checkpoints: for
each wallet and each origin and asset the latest checkpoint (`latest: true`),
the wallet's worst state (`differs` > `unknown` > `matches`), and counts over
the latest checkpoints. With `history` every checkpoint is listed.

## Balance trace

`wallets checkpoints trace --wallet W [--asset BTC|LBTC] [--start D]
[--end D] [--limit N]` and the assistant's `ui_wallets_balance_trace`
explain a book balance. They read one snapshot.

The book balance is the sum of the wallet's journal postings, each dated by
its own posting time; this is the figure checkpoints are compared with. The
walk takes those postings and the wallet's rows in time order; rows at the
same time keep their source order (the shared transaction order). Postings
that no row carries enter the running balance at their own time. Each row
shows:

- `effect_msat`: its signed movement from the shared `boundary_amounts`
  arithmetic (outbound `-(amount + fee)`, or `-amount` when the amount
  includes the fee);
- `counted_msat`: what the book actually posted for it to this wallet;
- `posted_at`: the time of its first posting here, which the walk uses;
- `left_out_msat`: what it should move minus what was posted. An excluded row
  should move nothing;
- its status:
  - `booked`;
  - `quarantined`: a hold may or may not keep the quantity; `counted_msat`
    shows which;
  - `excluded`: an old posting still counts until journals are processed,
    and is reported as left out;
  - `not_booked`;
  - `posted_via_other_wallet_row`: a posting here anchored on another
    wallet's row. A booked channel close posts the channel wallet's leg
    anchored on the receipt, and a row that moved wallets keeps its old
    posting until journals are processed. Its effect is the posting itself,
    with nothing left out;
- every current transfer pair on it (from the pair reviews selected through
  effective component membership), each with its counterpart, and
  `pair_count`;
- the book balance after it.

The payload also gives:

- the opening and closing balances: the book's, what they would be if every
  row moved what it should, and `left_out_msat`;
- totals per status;
- postings without a row;
- undated rows. A time that cannot be parsed, or the unknown-time
  placeholder, belongs to no bounded window and comes last otherwise;
- up to 50 of the wallet's checkpoints in the window, newest first (on equal
  times, the later-created and later-inserted first, as the checkpoint
  history orders them), with
  `checkpoints_in_window` and `checkpoints_omitted`. Each is compared as in
  [Comparison](#comparison), and adds `left_out_through_as_of_msat` and
  `difference_after_left_out_msat` (null when there is no difference to
  compare). A difference that the left-out rows explain ends at 0. For
  example, a quarantined channel close is not in the book, but it is in the
  statement balance;
- `journals.status` and `journals.input_version`.

A date in `--start` begins at its UTC midnight; a date in `--end` ends at
the day's last microsecond. For a chain-synced wallet, the desktop may
display the UTXO balance instead. Checkpoint import references and attachment
ids are left out (`checkpoints::PRIVATE_FIELDS`). The assistant's projection
applies its own checkpoint rule as well. The read is local; it contacts no
source and writes nothing.

In the desktop, open **Wallet → Details → Balance checks → Running balance**.
No saved checkpoint is required. Each row opens its transaction and shows
the posting time in UTC (or the transaction time for an unposted row), the
change actually posted to this wallet and the book balance afterwards.
**Issues only** shows rows where the balance went or stayed negative or
where a nonzero amount was left out.
A quarantined payment whose full quantity was posted is only flagged if the
balance was negative. The view warns when journals need processing.

`ui.wallets.checkpoints.activity` pages this same walk. It accepts a wallet,
asset (BTC or LBTC), zero-based offset, limit (1–500) and `issues_only`. Each page reads a
fresh local snapshot. Filtering and paging happen after calculating the running
balances and leave the full closing balance and counts unchanged. The response
uses exact decimal strings and leaves out transfer pairs, external identifiers
and checkpoint comparisons. The desktop asks for eight rows at a time.

## Surfaces

| Surface | Read | Write |
| --- | --- | --- |
| CLI | `wallets checkpoints list [--wallet W] [--history]`, `trace --wallet W [--asset] [--start] [--end] [--limit]` (read) | `wallets checkpoints add --wallet W --btc N --date D [--asset BTC\|LBTC] [--note T] [--attachment ID]`, `remove --id ID`, `import --file F`, `export [--wallet W] [--file F]`, `check --wallet W [--backend B]` (contacts the backend) |
| Daemon | `ui.wallets.checkpoints.list {wallet?, history?}`, `.activity {wallet, asset?, offset?, limit?, issues_only?}` (read) | `.add {wallet, btc, date, asset?, note?, attachment?, expected_input_version?}`, `.remove {id, expected_input_version?}`, `.import {csv, source?}`, `.export {wallet?}`, `.check {wallet, backend?, expected_input_version?}` (operator) |
| Desktop | a wallet page's Status card shows a differing (or waiting) latest check with its amounts, or one quiet row for a matching stored one; the **Balance checks** list on the Details tab; a mismatch mark in the wallets list; one Needs attention row naming the wallets whose reported balance differs (or waits for the next sync) | **Add balance** on the list and in the page's More menu (LBTC on a Liquid connection, BTC elsewhere); **View history** lists every checkpoint with **Remove** for stored ones |
| Assistant and MCP | `ui_wallets_checkpoints_list` ([AI](ai.md#balance-checkpoints)), without import references or attachment ids; `ui_wallets_balance_trace` ([balance trace](#balance-trace)) | `ui_wallets_checkpoints_add`, `ui_wallets_checkpoints_remove`, `ui_wallets_checkpoints_check` (also egresses): consented, bound to `expected_input_version` from the read |
| Report readiness | `ui.report.blockers` adds a `balance_checkpoint_mismatch` warning listing the differing checkpoints; `ready` and the blockers are unchanged. The desktop Reports page shows a "Reported balance differs" notice naming the wallets (masked as the privacy mode masks names), after the journal, quarantine and completeness notices | |

All seven kinds and the seven leaves are Rust only (`spec::RUST_ONLY_NEW_COMMANDS`,
`RUST_ONLY_KINDS`). The operator broker classifies each leaf by its own path
(`checkpoints_command` extends the command path and the envelope kind). The
daemon never receives a path: a client sends CSV text it read itself, and
`export` returns the CSV text. The CLI `export --file` writes a new file and
refuses an existing one.
The desktop sends list, activity, add and remove. Import and export stay CLI and
daemon only. The Needs attention row names the wallets, never an amount, and
opens the connection (the wallets list when several differ); it clears when a
later read shows the wallet matching. Like every notification it lives in
memory only.

## CSV

Columns `date,wallet_id,wallet,btc_amount,asset,origin,note,checkpoint_id`;
`wallet_id`, `asset`, `origin`, `note` and `checkpoint_id` are optional on import, and one of `wallet_id`
and `wallet` is required. A row names its wallet by `wallet_id` when that id
is in this book, else by `wallet` (id or label; a label export prefixed
with `'` is also found without it); an ambiguous label is refused. Every row
is checked before any is stored; one bad row refuses the file (the message
names the row), and so does a row with more or fewer fields than the header
(an unquoted decimal comma such as `0,5` splits into two). Imported rows
are `manual` checkpoints with `origin_ref` `csv:<file>`: a balance read
from a file is the user's statement, not an API or chain fact, so an
`origin` column other than `manual` is kept only as a note prefix
(`imported api checkpoint: ...`). Export writes stored
checkpoints oldest first; a wallet label or note starting with `=`, `+`, `-`
or `@` is prefixed with `'` so a spreadsheet does not run it. A row this book exported
names its checkpoint (`checkpoint_id`); when that stored row still has the
same wallet, asset, time, amount, origin and note (a `'`-escaped note counts
as its stored text), the import leaves it alone, so exporting and
re-importing adds nothing. A row that keeps the id but changes the note is
new evidence and becomes a manual checkpoint. Every other row is the user's own
statement and becomes a manual checkpoint, even when an API or chain
checkpoint has the same time and amount; only an identical manual row (same
note included) is not repeated. A file never gains another origin's
authority.

## Limits

- `file` checkpoints are not produced yet. Importers whose files carry a
  running balance (the Kraken ledger CSV `balance` column, Strike and Bull
  wallet statements) are a follow-up.
- Lightning node checkpoints exist for Core Lightning only; LND's balances
  are read live and never stored, so there is nothing to compare without a
  request.
