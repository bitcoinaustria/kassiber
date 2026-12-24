# Rust exchange API sync

The shared Rust implementation is in
`crates/wallets/src/file_import/exchange_api.rs` with one module per exchange.
See [imports](imports.md#dalirp2-inspired-exchange-imports) for user-facing
behavior and the [exchange contract](exchange-contract.md) for the shared
mapping and storage rules. The port notes below refer to the former Python
reference at the `archive/python-backend` tag
([plan 22](../plan/22-python-removal.md)).

## Where exchange sync runs

All nine `wallets sync-<kind>` commands use this client. The
[desktop exchange kinds](exchange-desktop.md#daemon-kinds) use it for the
explicit key test, optional asset preview and sync, including the first sync
requested with a preview token. Saving a key alone and reading local status
need no provider request. Neither general wallet sync nor background
freshness or AI tools trigger the exchange reads.

The CLI and desktop use the same three stages. The book resolves the
backend and wallet and binds the grant. The reader fetches and maps the
pages, normalises the rows and checks any preview token. Only then does
publication reserve the writer. It rechecks the book, source, wallet and
asset scope and commits the rows, balance checkpoint, merchant evidence
and success record together. A failed status write rolls everything back.
The CLI runs these stages inline. A desktop provider worker holds just
the request data and its revocable grant. It cannot access the database
or publish its result. The [daemon](daemon.md) can serve other requests
during the read. A changed source invalidates the result without changing
that source's status. The daemon keeps the verified book context through
dispatch. Saving a new connection rechecks it under the same reservation
that writes the wallet and backend. The first sync uses the saved wallet's
profile, even if a different process changes the active book.

## Echoed credentials and shared helpers

Every exchange read goes through `HttpClient::authenticated_response` or
`authenticated_response_holding` (`StatusPolicy::Exchange`), which keeps every
credential each request carried (key, secret, computed signature, URL and
proxy userinfo) at any length (`HttpClient::display_credentials`).

- A successful body is data and is never rewritten. The client checks for
  credentials of at least 16 characters from every attempt of the action,
  including earlier pages and failed attempts. It detects plain and JSON
  escaped values (`HttpClient::echoed`). A test, preview or sync cannot
  succeed with such an echo. The sync refuses publication with
  `credential_echo`. Shorter values are ordinary
  data and never match. After such a page, an error a read or the mapping
  returns (sync and desktop key check alike) that still holds eight or more
  consecutive characters of a credential once whole values are withheld is
  replaced by that refusal: an adapter error may quote a truncated field,
  and no whole-value scrub finds a prefix.
- For a provider-specific error status the client withholds credentials on
  decoded strings before giving the body to the adapter. Other non-success
  statuses give only the status and local guidance. No response excerpt
  reaches a generic exchange error.
- The adapters use local lists of documented codes. Kraken's JSON error
  list is kept in scrubbed `details.kraken_errors` in the immediate error.
  The desktop uses typed reasons, permissions and bounded wait times.
- Every error a sync, setup preview or key check returns is scrubbed again with
  every request credential (`scrub_error`); a numeric detail equal to one is
  dropped.

`exchange_api.rs` also holds the helpers the adapters share:
`exact_msat`/`btc_decimal` (whole msat by the amount's own digits, never
rounded), `strict_decimal`, `canonical`, `asset_code`, the `malformed` and
`refusal` error builders, and `tag_same_second` (tags rows whose order
within one second across imports is uncertain). See
[credential echoes](credential-echo.md).

## Retrying a page

A key check has two minutes and a preview or sync has one hour, including
waits. A page keeps its parameters on retry. Only an explicit read can be
retried. Each attempt rechecks access and rebuilds the request, including
the timestamp, signature or bearer JWT. Limits apply at two levels.

- The shared HTTP transport allows three attempts and at most 120 seconds
  of total backoff for that exchange read. HTTP 429 becomes a retryable
  `rate_limited` and 500, 502, 503 or 504 an `upstream_error`. Bitfinex
  also uses 500 for key errors, so its adapter classifies that status.
  `Retry-After` can be seconds or an HTTP date. For Bitvavo 429 the longer
  of that and the rounded-up reset time wins. Without a hint the transport
  uses exponential backoff with jitter. A connection reset or interrupted
  framed response can be attempted again after one or two seconds. TLS
  trust, malformed HTTP and permission failures stop the read.
- A provider can report a transient error in JSON, including HTTP 200.
  Only an explicit rate limit (10, 20, 40, 60 seconds) or service failure
  (1, 2 seconds) repeats the page. A provider-specified delay takes
  precedence. Kraken's throttle timestamp can therefore require a pause
  longer than two minutes during a history read. If the delay would exhaust
  the action's budget, the error returns immediately. An exhausted HTTP error never enters
  the JSON retry loop. A Binance HTTP 418 stops immediately.

A nonce lock spans signing and the corresponding HTTP reply, with the
host slot already acquired. The lock is released before retry delays.
Before sending an exchange GET on an idle connection, the transport checks
locally for a peer close (for example during a Binance pacing pause). It opens
a fresh connection if needed, without sending a probe. A disconnect during
the request returns to the retry loop for a fresh signature. Kraken, Bitfinex
and Bitcoin.de use rising per-process nonces.
Waiting for a host or retry rechecks access at least every 100 ms.

For [live desktop reads](daemon.md#exchange-and-coinos-reads), the transport
counts each HTTP attempt. Both retry paths and the adapters' pacing waits
publish the current wake time to the same in-memory counter. The daemon
samples those values in its existing completion poll. It never requests
additional pages to compute progress.

The host limiter admits up to eight in-flight requests to a public host
and 32 to a private one. A provider limit can also require the adapter to
pace later pages. The [desktop preview](exchange-desktop.md#flow) can try
Bitcoin locally on a crypto validation failure, without starting a second
download. The subsequent sync is a new authorised read. A failed required
page cannot publish the pages before it.

## Request sequences

The following rules apply to the CLI sync.

- The backend is resolved by name (`backends.resolve_backend`). The key comes
  from the first non-blank of `token`, `api_key` or `username`, and the secret
  from `auth_header`, `api_secret` or `password`. Both are stripped. The base
  URL is `url` or the provider default, without a trailing `/`. `timeout` is a
  decimal integer (default 30). Only `tor_proxy` routes the request. Chain
  trust overrides (`insecure`, `certificate`) and `batch_size` do not apply.
- The wallet is resolved or created before the first read. A failed sync
  can leave an empty wallet with a retryable connection. The desktop
  validates the Kraken, Coinbase or Coinos credential format locally
  before saving a pasted key.
- After all required reads and normalization the shared wallet record
  coordinator publishes the rows together with the sync outcome.

| Exchange | Requests | Paging | Signature |
| --- | --- | --- | --- |
| Kraken | `POST /0/private/TradesHistory`, then `/0/private/Ledgers`. Only a sync with relevant BTC movements reads `/0/private/WithdrawStatus` and `/0/private/DepositStatus` ([imports](imports.md#kraken-api)) | `with_cursor=true`, initially `ofs=0`, then the opaque `cursor.next`. Trades request 100 rows. A legacy count can require offset pages. Funding uses `next_cursor` separately | `API-Key`, `API-Sign` = base64 HMAC-SHA512(base64-decoded secret, path ‖ SHA-256(nonce ‖ body)) |
| Coinbase | `GET /v2/accounts`, then `GET /v2/accounts/<quoted id>/transactions` for every crypto account in either scope | `pagination.next_uri` must stay on the same origin and collection | [CDP](../exchanges/coinbase.md#api-key) ES256 bearer JWT bound to the method, host and path. The private key remains local |
| Binance | `GET /sapi/v1/account/apiRestrictions`, then `/sapi/v1/fiat/payments` (`transactionType=0`) from `1498867200000` to now; `/sapi/v1/capital/deposit/hisrec` and `/sapi/v1/capital/withdraw/history` (`coin=BTC`), `/sapi/v1/asset/assetDividend` (`asset=BTC`), `/sapi/v1/convert/tradeFlow`, each in time windows from `1498867200000` to now; then `/api/v3/account` (Python sent one request each for the first four, and no Convert or balance read) | fiat pages require a stable total and unique order IDs. Deposits and withdrawals by `offset`; dividends and converts by halving a full window ([imports](imports.md#binance-api-and-supplemental-csv)) | `X-MBX-APIKEY`, query `...&timestamp=<ms>&signature=` hex HMAC-SHA256(secret, query) |
| Bitpanda | `GET /v1/api-keys/current`, `/v1/assets`, `/v1/currencies`, `/v1/operations`. Unlisted asset IDs from booked legs can require more `/v1/assets?id=…` reads ([Bitpanda](bitpanda.md)) | assets and operations use `page_size=100` and `next_cursor` while `has_next_page` | `x-api-key` |
| Bitvavo (Rust only) | `GET /v2/account/history?fromDate=0&toDate=<ms>&page=<n>&maxItems=100`, then on sync `GET /v2/balance?symbol=BTC` and the BTC funding histories needed for correlation | `page` from 1 to the first page's `totalPages`; a page that is not the one asked for, or a moving count, fails closed | `Bitvavo-Access-Key`, `Bitvavo-Access-Signature` = hex HMAC-SHA256(secret, timestamp ‖ `GET` ‖ path with `/v2` and query), `Bitvavo-Access-Timestamp` (ms), `Bitvavo-Access-Window: 10000`; re-signed on each retry |
| Bitstamp (Rust only) | `POST /api/v2/user_transactions/` with `limit=1000&since_id=<n>&sort=asc`; when they hold a BTC deposit or withdrawal (sync only, never the setup preview), `POST /api/v2/crypto-transactions/` with `limit=1000&offset=<n>` ([Bitstamp](bitstamp.md#crypto-transactions)); then `POST /api/v2/account_balances/btc/` for the reported balance | `since_id` from 1, then one past the last id, until a page holds fewer than 1,000 rows; ids out of cursor order fail closed. Crypto transactions by `offset` from 0 until a page lists fewer than 1,000 entries | `X-Auth: BITSTAMP <key>`, `X-Auth-Signature` = hex HMAC-SHA256(secret, `BITSTAMP <key>` ‖ method ‖ host ‖ path ‖ content type ‖ nonce ‖ timestamp ‖ `v2` ‖ body), `X-Auth-Nonce` (random UUID per attempt), `X-Auth-Timestamp`, `X-Auth-Version: v2` |
| Bitfinex (Rust only; [reference](bitfinex.md)) | `POST /v2/auth/r/permissions`, `/ledgers/BTC/hist`, `/trades/hist`, `/movements/BTC/hist`, `/wallets`, JSON bodies | `end` = the oldest millisecond of the last page (inclusive) until a page is shorter than its limit (2,500; movements 1,000) | `bfx-apikey`, `bfx-nonce` (rising microseconds, one request of the process at a time), `bfx-signature` = hex HMAC-SHA384(secret, `/api/` ‖ path ‖ nonce ‖ body) |
| Bitcoin.de (Rust only) | `GET /v4/permissions` (refuses a key that can write), then `GET /v4/btc/account/ledger?datetime_start=2011-01-01T00:00:00+01:00` and `GET /v4/btceur/trades?state=1` | `page` from 1 until `page.current` reaches `page.last`; another page than asked for fails closed; waits for `credits` up to 120 s | `X-API-KEY`, `X-API-NONCE` (ms, rising per process), `X-API-SIGNATURE` = hex HMAC-SHA256(secret, `GET#URL#KEY#NONCE#` MD5 of the empty body); re-signed with a new nonce on each retry |
| Coinos (Rust only; [reference](coinos.md)) | the read-only token's JWT payload is checked locally first (no request for the main or an expired token), then `GET /payments` and `GET /invoices` ([merchant evidence](coinos.md#merchant-invoices)) | none: one read of each whole list (Coinos's `limit`/`offset` paging is broken upstream) | `Authorization: Bearer <read-only token>` |

Kraken's JSON limits include `EAPI:Rate limit exceeded`,
`EAuth:Too many requests` and `EService:Throttled`. A throttle timestamp is
a Unix time in seconds. After a throttle the client allows the Starter
counter to decay between pages (6.2 seconds for histories and 3.1 seconds
for funding). A refused key, nonce or permission takes precedence over a
limit. Unknown errors remain `protocol_error`.

The [asset scope](exchange-contract.md#the-asset-scope-is-a-filter)
filters events locally. Kraken reads both histories in either scope and
groups the ledger by `refid` ([mapping](imports.md#kraken-api)).

In both scopes the envelope gains `assets` (`scope`, `skipped` and `excluded`
by ticker, and `next_step`) and `swap_pairs`. A Kraken sync sets `skipped` to
`{"fiat_only_entries", "other_asset_entries", "internal_moves"}` counts.

Binance, Bitvavo, Bitstamp and Bitfinex read their BTC balance on sync.
Bitpanda and Bitcoin.de derive it from the history they read.
Coinos reports none: its read-only token cannot read the balance.
The [contract](exchange-contract.md#balances) reports it as
`provider_balance`/`reported_balance` and stores a known figure as an `api`
[balance checkpoint](balance-checkpoints.md#exchange-syncs) with the rows,
without another request. Kraken and Coinbase read no balance.

## Stored rows

Each exchange record is a Python import dict: `txid`, `occurred_at`,
`direction`, `asset` (BTC or LBTC only in `bitcoin` scope; any crypto asset,
stored exactly to 11 decimals, in `crypto` scope), absolute `amount` and `fee`, the ten
pricing fields (exact `exchange_execution` pricing for fiat-quoted trades and
Binance fiat buys, otherwise null), `kind`, `description`, `counterparty` and
`raw_json` (the provider row, sorted keys). Before a record is built, its
amount and fee in an asset other than Bitcoin are checked as the provider
gave them: finer than 11 decimals or too large to store refuses the sync,
naming the transaction, before any rounding. The coordinator writes the same
`transactions` rows, import runs, journal invalidation and update reports as
a JSON file import with those dicts. Re-syncs deduplicate by external id and
fingerprint. Changed pricing updates the existing row. Reviewed exclusions and
tags survive.

The Coinbase transaction `network` object is payment metadata on a `coinbase`
wallet only. Python drops it from network evidence for that wallet kind, and
the Rust import guard now does too. On any other wallet kind it fails the
network guard in both implementations.

## Credentials and privacy

- Credentials are read only from the resolved backend (the book's `backends`
  row, merged with seeded configuration). They are never logged and never
  appear in the output. The envelope reports `backend_url` through
  `redact_backend_url`.
- No request starts without a consent the CLI mints for this exact command.
  The grant binds the book identity, profile, wallet, exchange kind and the
  transport snapshot (URL, timeout, proxy). Every request and the publication
  savepoint recheck the gate, so offline mode or revocation stops the import
  without writing transactions.
- The credential scrub covers the actual signed request URL, including
  Binance's query signature, headers, proxy credentials and configured
  secrets. Literal, percent-encoded and JSON-escaped spellings of a
  credential are withheld. See [credential echoes](credential-echo.md).
- Pagination and row limits bound the work (10,000 pages and 1,000,000
  rows where a collection uses the shared limits). A non-positive timeout
  is refused before I/O. The transport refuses redirects. A Coinbase
  continuation must still identify the exact collection and signed path.

## Shared seams this port corrected

- **Non-finite amounts.** Python keeps a `NaN` or `Infinity` amount as a
  Decimal until the row's fingerprint converts it to msat. That is after the
  network guard, and before the row's lookups and price-currency check. The
  shared Rust record coordinator raised the error while normalizing. It now
  defers the error to the same point, for file imports as well.
- **Coinbase network objects** (see stored rows). The shared import guard now
  receives the wallet kind.
- **Freshness book results** follow Python's key order (`profile`, `results`,
  `force_full`, ..., snapshot), with a wallet sync's journal step last.
- **`abs()` of a quiet NaN** keeps its sign in the exchange normalizers, as
  Decimal does. The River importer's shared helper still drops it. That path
  is unverified and is left as is.

## Python reference findings

Two reference bugs this port found are fixed in Python (round 8) and matched
here; `tests/rust_port/repro_exchange_reference.py` checks they stay fixed:

- Exchange error details repeated echoed credentials. Both now withhold them
  (above).
- A sell without a quoted price got a negative implicit `fiat_rate`
  (`fiat_value / signed amount`). The rate now divides a positive value by
  the absolute amount; a value that is not positive prices nothing (the row
  stays `missing_spot_price`). A Kraken trade without `price` takes cost /
  volume.

## Verification

- `tests/test_rust_exchange_api.py` compares Python and Rust over signed
  loopback fakes (`tests/rust_port/exchange_api.py`). It checks the exact
  envelope, the stable request sequence (path, cursor, parameters), and every
  table named by the schema manifest, on plaintext and SQLCipher books:
  - first import with a throttled first request, a re-sync over reviewed
    state, and a pricing update;
  - failure and edge pages: throttling and outage exhaustion, server errors,
    malformed and non-UTF-8 bodies, a BOM, Kraken error shapes, counts and
    paging, Coinbase and Binance shape errors, and missing, wrong and fallback
    credentials;
  - secrets that `binascii` decodes leniently;
  - hostile field values (non-finite, underscored, non-ASCII digits, booleans,
    containers, huge and out-of-range timestamps);
  - redirect refusal and the custom-wallet network refusal;
  - echoed credentials in Kraken error strings and lists and in non-2xx bodies,
    at the truncation cut and in escaped forms;
  - the registered CLI through `hybrid_cli.py`, served by Rust with zero
    fallbacks.
- `crates/wallets/tests/vectors/python_exchange_api.json` (from
  `crates/wallets/scripts/generate_exchange_api_vectors.py`) pins each
  normalizer against Python over 4,718 payloads. The Rust unit tests in
  `exchange_api/tests.rs` replay them and pin the codecs.
- `crates/wallets/scripts/exchange_mutations.json` lists the mutation entries.
  `exchange_mutation_check.py` checks that each one is killed by its named
  Rust tests.
- `tests/test_rust_freshness_product.py` covers native `ui.wallets.sync` for
  sourceless selections (exchange API and empty wallets, all and single wallet,
  with and without journals) and the remaining direct-path refusals.

## Old branches

Two interrupted workers started this port on an older base:

- `t3code/r5-exchange-sync-a` committed a Kraken port (feecccc85) and left a
  Coinbase draft. This port keeps their consent-binding design, the loopback
  fake and the CLI wiring. It replaces their normalizers, which worked on
  lossy JSON at precision 28 instead of the process context's 32 and skipped
  the coordinator's metadata bindings.
- `t3code/r5-exchange-sync-b` drafted a Binance importer (Python-value based)
  plus unrelated Lightning/probe edits. Its row semantics informed the Binance
  module. The Lightning, probe and chain edits are out of scope and were not
  taken.
