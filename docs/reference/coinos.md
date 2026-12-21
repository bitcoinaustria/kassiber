# Coinos

Rust only. The custodial coinos.io account (Coinos v2) through its read-only
API token (`wallets sync-coinos`, `file_import/exchange_api/coinos.rs`).
Transport rules are the [framework's](rust-exchange-sync.md); the intake is
[the Coinos spec](../exchanges/coinos.md). Sources (2026-12-05): the official
server on git.coinos.io (`lib/auth.ts`, `routes/payments.ts`,
`lib/payments.ts`, `lib/types.ts` at d1db874a) and a recording of it on
regtest (`docs/exchanges/samples/coinos/`).

Coinos keeps one sats balance per account. Kassiber books every payment in
and out of it as a BTC deposit or withdrawal; it never books a trade, income
or price. Coinos Savings (v2 and v3) is a plain BIP84 on-chain wallet: add it
as a descriptor wallet. The self-custodial Coinos v3 spending account (Ark)
has no API; its history CSV is [coinos v3](coinosv3.md).

## Token setup

Sign in at coinos.io and open <https://coinos.io/docs>: the page shows the
account's **read-only token**, a JWT whose payload is `{"id": "<uid>-ro"}`.
Coinos accepts it only for reading payments and invoices (and creating
invoices); it never expires and cannot be revoked on its own. Never paste the
main token: it can spend.

```bash
kassiber backends create coinos --kind coinos --url https://coinos.io/api --token-stdin
kassiber wallets sync-coinos --backend coinos
```

A self-hosted Coinos server keeps its own URL (`--url https://host/api`).
The token never goes over plain `http://` to another machine: such a URL is
refused before any request; plain `http://` works only on this computer or
as a `.onion` address through a `tor_proxy` on this computer
([privacy and security](privacy-and-security.md)).

## Desktop setup

The desktop has one **Coinos** entry in Add connection (Merchant) for both
products, set up like BTCPay: guide, check, plan, create. The user pastes the
coinos.io read-only token, picks a coinos v3 history export, or both (an
account that moved from coinos.io to v3), and may add the Savings key. The
daemon decides what each input is, deterministically:

| Input | Recognized as | Wallet |
| --- | --- | --- |
| a JWT whose payload `id` ends in `-ro` | the coinos.io account sync | `coinos`, with its backend, as [exchange connections](exchange-desktop.md) make it |
| any other JWT, or no JWT at all | refused locally (`auth_error`, hint: the docs page), before any request; the main token can spend | none |
| a file with the [coinos v3 history header](coinosv3.md#mapping) | the Spending import | `coinosv3` on that file |
| any other file | refused (`validation`, naming the expected header) | none |
| a zpub or vpub, or an xpub or tpub (read as BIP84) | Savings | `descriptor`: `wpkh(xpub/0/*)` and `wpkh(xpub/1/*)`, the addresses of `wpkh([fp/84'/0'/0']xpub/<0;1>/*)`; a public key carries no master fingerprint, so the origin is left out |

coinos v3 shows the Savings zpub under Savings → Show public key. coinos.io
never shows its Savings key: it derives `m/84'/0'/0'` from the Savings seed
words with the account password as the BIP39 passphrase (`account/pass` in
the coinos.io app), so the user restores both in a wallet app that shows the
account xpub and copies it; Kassiber never takes seed words. Savings is
optional: skipped, the export's Savings rows stay unbooked with the import's
`next_step`.

Daemon kinds (Rust only, never AI tools; desktop allowlist only):

- `ui.connections.coinos.key_guide` (`url?`): the steps above and the
  server's docs page (`<base>/docs` of the API URL). No I/O.
- `ui.connections.coinos.test` (`token`, `url?`): the local token check, then
  the exchange key check (`GET /payments?limit=1`, `GET /me` must be
  refused). Nothing is written.
- `ui.connections.coinos.discover` (`token?`, `url?`, `file?`): the plan. The
  file is read locally as the import reads it, checked against the book's
  network. A token is checked locally, then by the key check, then the whole
  payment list is read once (`GET /payments`, the sync's read and mapping);
  each under a consent minted for this press. It answers `account` (`rows`,
  `skipped.unconfirmed_payments`) or null, `file` (`rows`, `held`,
  `savings_rows`, `skipped`, and the `preview_token` binding the plan to the
  export's bytes) or null, `wallets` (role, kind and a free label
  each; Savings `optional`), `counterparts` and `prompts` (`savings_key`,
  `held_rows`, `counterparts`, each with an English `message`). Nothing is
  written.
- `ui.connections.coinos.create` (`token?`, `url?`, `file?`, `preview_token`
  with `file`, `savings_key?`, `labels?` by role, `sync?`): checks every input
  and label first (`conflict` for a taken label; `import_preview_stale` for an
  export that changed since `discover` planned it, as a
  [file wallet's asset preview](imports.md#choosing-the-assets-before-the-first-import)
  refuses one), then creates the wallets (the account through
  `ui.connections.exchange.create`, the others through the wallet lifecycle).
  All local wallet, key and backend changes commit together. If a step
  fails, existing settings stay intact, including any previously hidden
  bootstrap backend. Once the save commits, `sync: true` starts the account's
  first sync (`ui.connections.exchange.sync`) and answers `sync` or
  `sync_error`. The `refresh` list names the file and Savings wallets, which
  the desktop refreshes when "Import the history right after adding" is ticked.
  The desktop looks up each name in the same reply's `wallets` list and
  sends its saved ID to [checked sync](daemon.md#freshness-jobs).
  Renaming a wallet while the account sync runs cannot redirect a refresh
  to another wallet that takes its old name.

Editing the token or file, leaving setup or closing the dialog discards
the current plan and stops a pending account check through
[`ui.connections.exchange.cancel`](exchange-desktop.md#daemon-kinds).
A save already submitted can finish. If its account sync fails, the
desktop names the saved account in the notification list even if setup
has closed or other wallets in the bundle still need a refresh. Retry
**Sync now** from the account wallet. This retries only the account.
If you close setup, lock or switch books, or quit after saving, any pending
Spending and Savings refreshes do not resume automatically. Open the original
book and refresh each unfinished wallet from its own page.

**Counterparts** are the on-chain (`txid`) and Liquid (`liquid_txid`)
transactions of the planned rows that no wallet of the book observes: no
transaction of a wallet other than a `coinos` or `coinosv3` one has the txid
as its identity. The desktop lists them and asks the user to add the wallet
on the other side (another of their own wallets, or a payee's, which they
then leave out). The list is display-only and local: it never creates a
wallet, grants ownership or links a transfer.

The Coinos API key card under Exchanges is gone; an existing `coinos`
wallet keeps its exchange sync card. The coinos v3 file card is shown only
when importing history into a wallet (Review's or a wallet's **Import
history**, `meta::history_only`): an existing `coinosv3` wallet imports a
newer export there and keeps its refresh hint, while new coinos v3 wallets
come from the Coinos setup.

A Savings key is checked against the book's network before any wallet is
written: a mainnet key (zpub, xpub) needs a mainnet book, a test key (vpub,
tpub) a test, testnet4, signet or regtest one, and the Savings wallet takes
the book's own network. Another family is refused (`validation`, naming
both).

## Requests

Every request runs only inside the user's explicit sync or key check, under
its consent ([privacy and security](privacy-and-security.md#external-requests-complete-list)).
Before any request, the token's payload is decoded locally (base64url JSON,
the signature is the server's business): a token that is not three
non-empty base64url parts, whose header is not a JSON object, whose payload
is not an object with a string `id`, whose
`id` does not end in `-ro` (the main token), or whose `exp` claim (none
upstream) is not a number in the future is refused with `auth_error`, and no
part of it is quoted.

| Read | Request | Notes |
| --- | --- | --- |
| Sync | `GET /payments` | `Authorization: Bearer <token>`. No `limit`, `offset`, `start` or `end`: Coinos then returns the whole list plus its archive, newest first. Its paging is broken (a later page comes back empty and `count` is the page size), so the sync never pages; a `count` other than the list's length, or one payment listed twice, is a `protocol_error`. |
| Sync, after the payments | `GET /invoices` | The account's invoices, stored as [merchant evidence](#merchant-invoices). Never in the key check. |
| Key check | `GET /payments?limit=1`, then `GET /me` | `/me` must answer 401 or 403: a token that reads it can spend and is refused. Answers `read_only: true`. |

On `/payments` and `/invoices`, a 401 or 403 stops the sync with
`auth_error`. HTTP errors report the status and omit the response body,
which could name a webhook or other payment data. The
[shared transport](rust-exchange-sync.md#retrying-a-page) can retry a
disconnect, HTTP 429 or HTTP 500, 502, 503 or 504. After retries a 429
yields `rate_limited` and those server errors yield `upstream_error`.
A failed invoice read with one of those statuses skips the optional
evidence with a warning. A failed payments read stops the import.
The read-only token cannot read `/me`, so there is no provider balance.

## Mapping

The kind table is `rail()` in the module. Direction follows the sign of
`amount` (negative on sends); every row is asset `BTC`, unpriced (Coinos's
`rate` is the display rate of the user's currency, kept only in raw_json),
with identity `coinos:<payment id>`.

| `type` | Stored | Rail marker (`raw_json.normalized_network`) | Chain evidence in raw_json |
| --- | --- | --- | --- |
| `lightning`, `bolt12` | `deposit` / `withdrawal` | `lightning` | a receipt's 64-hex `payment_hash`; the typed payment hash ([below](#lightning-payment-hashes)) |
| `bitcoin` | `deposit` / `withdrawal` | none | `txid` (a send's `hash`; a receipt's `ref` `txid:vout`, also `vout`), a receipt's address as `_kassiber_address` when it parses as a Bitcoin address |
| `liquid` | `deposit` / `withdrawal` | `liquid` | `liquid_txid` (never `txid`, which custody reads as a Bitcoin transaction), `vout` and a receipt's address as `liquid_address` |
| `internal`, `fund`, `reconcile` | `deposit` / `withdrawal` | `internal` | none |
| `ecash` | `deposit` / `withdrawal` | `ecash` | none |

Liquid payments move the account's sats over the Liquid network (owner,
2026-12-05): they are BTC, not a held `LBTC` balance like a Liquid wallet or
Kraken's LBTC, and the `liquid` marker keeps them from linking to an on-chain
row. Every marked row never links by amount and time
([custody](custody-resolution.md#exchange-movements-without-a-txid)); an
on-chain row links by its txid like Strike's
([exchange withdrawals](custody-resolution.md#exchange-withdrawals-that-name-their-txid)).

Amounts are integer sats, stored as msat:

- a receipt stores `amount + tip` (Coinos keeps a tip apart from the amount)
  and no fee;
- a send stores `-amount` with `fee + ourfee` as its fee (the network or
  routing fee and Coinos's own, as charged after its free-tier credit), plus
  `tip` for an internal send.

A payment with `confirmed: false` (an on-chain or Liquid receipt before its
first confirmation, a Lightning payment in flight) is not stored and is
counted in `skipped.unconfirmed_payments`; a later sync reads it again. A
Lightning payment that fails is deleted by Coinos and so never appears.
On-chain and Liquid sends are confirmed as soon as they are broadcast.

Coinos times are milliseconds and the book's are whole seconds, so a sync
tags rows that share a second with an order-sensitive row (the shared
same-second rule, as for Bitstamp). A `custom` wallet bound to Coinos links
by amount and time only for rows whose `type` is `bitcoin`.

### raw_json

An allowlist: `id`, `aid` (only when it is not the owner's user id, which
Coinos uses as the main account's id), `iid`, `currency`, `amount`, `fee`, `ourfee`,
`tip`, `created`, `rate`, `confirmed`, `type`, the rail marker and the chain
evidence above. Never stored: `ref` (a Lightning preimage, the counterparty's
user id), `hash` on Lightning, BOLT12 and internal rows (the invoice), `hex`
(the raw transaction), `memo` (free text or a Nostr zap request naming
pubkeys), `with` (the other user's profile), `path`, `items`, `uid`
([Lightning discard policy](lightning-opsec.md)).

### Lightning payment hashes

A settled `lightning` or `bolt12` payment stores its payment hash in the
typed `payment_hash` column with the `importer` source
([exchange contract](exchange-contract.md#payment-hash)). The record can
name it in three places, and every one present must name the same hash:

- a receipt's `payment_hash`;
- the bolt11 in a `lightning` row's `hash` (a send's paid invoice, a
  receipt's own), decoded for its hash and network and then dropped; its
  network must be the book's;
- the SHA-256 of the preimage in `ref`, computed and then dropped. It is
  the only source for what Kassiber does not decode: a BOLT12 send (Coinos
  books it as `lightning` with the BOLT12 invoice `lni1…` in `hash`) and a
  keysend (its `hash` is a 64-hex label). Such a send has no invoice network
  to check; without a preimage it has no hash, also when the record states
  one.

Any other `hash` on a `lightning` row must decode as a bolt11, and a
nonempty `ref` must be a 64-hex preimage. A bolt11 Kassiber cannot read, a
`ref` that is no preimage, hashes that disagree, or an invoice of another
network than the book's refuse the sync, naming the payment. `internal` rows never
get a hash, also when they carry the bolt11 Coinos minted for a transfer
between its users: no other wallet saw that payment.

The sync's rows have no import run. The sync marks each row whose hash it
wrote with the reserved raw key `_kassiber_payment_hash_by` (`coinos_api`),
which the import strips from every input, and no file imports into a
`coinos` wallet (`wallet_kind_mismatch`): a Phoenix export cannot fill a
hash onto a hashless sync row there. The journal loader names a hashed row
of a `coinos` wallet that no file import created and that carries the mark
`coinos_api`, and custody trusts its `importer` hash as an adapter's, like
Strike's CSV importer's; a hash without the mark stays self-reported. A
sync that fills a hash onto a row an earlier build stored without one
writes the mark with it.

The wallet a sync creates takes the book's chain and network, as a new
Phoenix or NWC wallet does, and a sync gives a wallet an earlier build
created with its backend alone the same (it never overwrites a stored
value), so its Lightning rows meet the owner's wallets on the book's
network.
A Coinos send then links by hash to the owner's Lightning wallet receiving
it (Phoenix, NWC, LND, Core Lightning, BTCPay Lightning, Bark, a coinos v3
`ln-receive`), and the owner's Lightning payment to a Coinos receipt links
the same way ([exchange Lightning payments](custody-resolution.md#exchange-lightning-payments)).
Two platforms' rows (a Strike withdrawal paying a Coinos invoice) never link
automatically; `transfers suggest` offers them as a `payment_hash`
candidate. A send that reached a coinos v3 wallet as an Ark `receive`
(through the coinos name service) names no hash there; the review's
amount-and-time heuristic offers that pair.

## Merchant invoices

The sync also reads the account's invoices (`GET /invoices`, which the
read-only token may read) and stores each one as merchant evidence in the
book's opt-in `merchant_evidence` tables, in the same write as the payments
(`coinos/invoices.rs`, `kassiber_transactions::merchant_evidence`). Evidence
only: an invoice never sets a row's price, basis, kind or ownership, and no
journal, custody decision or report reads it. A book whose account has no
invoice gets no such table.

Per invoice: its id, the account (`aid`, only when it is not the owner's
user id: Coinos uses the user id as the main account's id), the rail it is
paid on (its
`type`), when it was created, its amount and tip and what it received (and
still has pending on chain) in msat, a status, its currency and rate, a
plain-text memo, the POS items' name, unit price and quantity, and the
stored payments whose `iid` is its id (by their `coinos:<payment id>`, so a
book reset that re-imports the payments finds them again). A link names a
payment only while exactly one included (not excluded) row of the wallet
has that id: with `--changed-rows import` two rows can share it, and the
sync then stores no link for it, counts it in
`merchant_evidence.ambiguous_links` and warns; the reader likewise resolves
a stored link only to a unique included row (`transaction_id` null,
`ambiguous: true` otherwise), as after a reset re-imported a row twice. A
payment not yet confirmed is linked on the sync that stores it. The status is
`open` (nothing received), `pending` (an on-chain or Liquid receipt not yet
confirmed), `partial` (less than amount plus tip received) or `paid`
(amount plus tip received, or anything for an invoice that takes any
amount). An invoice that takes any amount has no amount and no fiat price.

Coinos stores no exact fiat amount: an invoice priced in fiat keeps the sats
it converted to at that moment and the rate (fiat per BTC). The fiat price
is therefore derived, amount × rate without the tip, kept at full precision
and marked `derived` (5 EUR at 92,000 EUR/BTC became 5,435 sats, stored as
5.0002 EUR). The rate is the invoice's own (its currency may differ from the
payment's display currency).

Never stored: the webhook `secret` (a credential) and `webhook` URL, the
`preimage` a settled invoice exposes, the invoice strings `hash` and `text`
(a bolt11, BOLT12 or BIP21 URI), `paymentHash`, `request_id`, `uid`, the
`user` profile, an item's id or image, and a memo that is JSON (a Nostr zap
request names pubkeys) or holds control characters. The memo is the
merchant's own text and is treated as personal data: no AI tool reads these
tables.

`wallets merchant-evidence` lists the stored records, newest first, each
with the rows it names (`--wallet`, `--transaction`, `--limit`); it reads the
book only. The desktop and the assistant do not show them yet (TODO.md).

An invoice Kassiber cannot read never stops the sync (owner, 2026-12-06):
its evidence is skipped, counted in `merchant_evidence.skipped`, and named
in `merchant_evidence.warnings`, and the payments are stored as usual. That
is an invoice without a readable id; whose `type` is not one of
`lightning`, `bolt12`, `bitcoin`, `liquid`, `internal` or `ecash`; whose
`amount`, `received` or `pending` is not a JSON integer of zero or more
(null included), or whose `tip` is neither null nor one; without a
`created` time; whose currency is not three capital letters or whose rate
is not a positive number; or whose items are not a list of objects with a
name, a price of zero or more and a whole quantity above zero. An invoice
listed twice (some older accounts list one repeatedly) is kept once; two
different records under one id are both skipped and warned about. A
failing `/invoices` never stops the sync either: an error answer (reported
by its status, never its body), a rate limit, or an answer that is not a
JSON list of invoices stores no evidence that sync, sets
`merchant_evidence.unavailable` and warns; the payments are stored as
usual. A refused token (401/403), refused consent, the offline gate or a
transport failure still stops the sync.
Invoices of a second account are not listed by Coinos and so not read.

The sync's envelope reports `merchant_evidence`: `inserted`, `updated`,
`unchanged`, `skipped`, `ambiguous_links`, `unavailable` and `warnings`.
The warnings stay inside `merchant_evidence`: exchange syncs have no
top-level warnings the desktop shows.

"Wipe everything" deletes the book's merchant records and their links;
"Reset book data" keeps them, like BTCPay provenance, so the resync names
the re-imported payments again ([book reset](book-reset.md)).

## Refusals

The whole sync stops, naming the payment, and nothing is stored:

- a `type` outside the table (quoted only when it is a short lowercase word);
- an `amount`, `fee`, `ourfee` or `tip` that is not a JSON integer, a
  negative fee or tip, a fee on a receipt, or an amount of zero without a tip;
- a negative amount with a tip on any but an internal payment: a send from
  before Coinos limited tips to internal sends (upstream `fd1617ea`,
  2026-07) and a receipt from before it clamped a receipt's tip to the amount
  received (`a9268a81`, 2026-08) both look like that, so its direction is
  unknown;
- a missing `confirmed` flag or `created` time;
- an on-chain or Liquid payment whose txid (a send's `hash`, a receipt's
  `ref`) is not 64 hex digits with a numeric output.

A token echoed in a response refuses the sync (`credential_echo`).

## Verification

`crates/kassiber/tests/desktop_coinos.rs` (the desktop setup through the
daemon: recognition, the main token refused without a request, the plan and
its counterparts, the wallets `create` makes, a Savings key of another
network refused before any write, rollback of the full setup after a failure via the
test-harness hook `KASSIBER_RUST_TEST_COINOS_FAIL_AFTER`), the desktop's
`a_coinos_v3_wallet_keeps_its_file_source`,
`crates/wallets/src/coinos_setup.rs` (counterparts, the Savings key, the
docs page), `desktop_api.rs`
(`coinos_history_reads_the_list_once_and_never_with_the_main_token`),
`crates/wallets/src/file_import/exchange_api/tests/coinos_api.rs` (the
regtest recording, synthetic records of every type, every refusal, the
token checks with zero requests), `coinos_invoices.rs` (the regtest
`/invoices` recording, every invoice status, the drop list against every
stored column with the main account's id, re-syncs, pending-to-paid
links, ambiguous links, skipped invoices, status-only errors),
`crates/setup/tests/merchant_evidence_reset.rs` (both resets), `desktop_api.rs`
(`coinos_check_reads_one_payment_and_proves_the_token_cannot_spend`), the
custody rules in `crates/custody/tests/exchange_txid_rules.rs` and
`crates/journals/tests/exchange_amount_time.rs`
(`coinos_off_chain_payments_never_match`), and the `coinos-*` and
`merchant-evidence-*` entries of
`crates/wallets/scripts/exchange_mutations.json`.
