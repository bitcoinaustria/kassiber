# Imports Reference

Kassiber can ingest transactions and metadata from several sources. Imported data lands in the local SQLite store and then participates in the normal journal and report workflow.

To add a provider that is **not** in this list, start from
[docs/exchanges/TEMPLATE.md](../exchanges/TEMPLATE.md) and the worked examples
under [docs/exchanges/](../exchanges/README.md). Capture the provider's
custodial model, row types, and export format in a spec before any importer is
written.

## Supported import paths

For several local exports or a folder, start with
[Smart Import](smart-import.md). It checks formats, overlap and destinations
offline. The desktop imports eligible files on drop and offers Undo.
The CLI requires confirmation. After a changed import the desktop loads
[missing prices from Kraken](price-history.md) automatically when online.

- [Smart Import file histories](../exchanges/history.md#8-implemented-coverage),
  including BittyTax transaction records, Coinbase retail activity, Coinbase
  Pro fills, Crypto.com, Koinly, CoinTracker, Exodus and Trezor Suite
- generic JSON / CSV transaction files
- generic ledger: a fill-in Excel (`.xlsx`) or CSV/TSV template for manual entry
- local-AI photo/PDF OCR drafts (`wallets preview-document` / `wallets import-document`)
- BTCPay CSV / JSON exports
- BTCPay Greenfield confirmed wallet history
- Wasabi Wallet sanitized RPC/export bundles
- Phoenix CSV exports
- coinos v3 history CSV exports (Spending; Savings is a descriptor wallet)
- River Bitcoin Activity / Account Activity CSV exports
- Bull Bitcoin order CSV exports
- Bull Bitcoin unified wallet transaction CSV exports
- Coinfinity order CSV exports
- 21bitcoin transaction CSV exports
- Pocket Bitcoin account CSV exports
- Relai order history CSV exports
- Trade Republic transaction CSV exports (crypto rows)
- Strike CSV exports
- Bisq 1 trade history and Funds > Transactions CSV exports (escrow ledger)
- Bitvavo transaction-history CSV exports and the Bitvavo read-only API sync
- Bitfinex Reports trades, movements and ledgers CSV exports and the Bitfinex read-only API sync
- Bitcoin.de BTC account statement CSV exports and the Bitcoin.de read-only API sync
- the Coinos (coinos.io) custodial account through its read-only API token
- CoinTracking transaction CSV exports with complete history (Bitcoin rows;
  other crypto assets with the wallet's `asset_scope` set to `crypto`)
- Blockpit transaction CSV exports with filters cleared (Bitcoin rows; other
  crypto assets with `asset_scope` `crypto`)
- prior tax-report files preserved as external evidence
- bank statements (CAMT.053, bank CSV) preserved as source-of-funds evidence ([bank statements](bank-statements.md))
- Samourai/Whirlpool descriptor and account-xpub source sets
- Silent Payments watch-only receiving sources (`silent-payment` wallets)
- BIP329 JSONL labels

Format references used by the dedicated importers:

- BTCPay Greenfield API: <https://docs.btcpayserver.org/Development/GreenFieldExample/>
- Wasabi RPC export methods: <https://docs.wasabiwallet.io/using-wasabi/RPC.html>
- coinos v3 history CSV, pinned from the app's source at git.coinos.io (`coinos/v3` `8249966`): `src/app.js` (`historyCsv`), `src/features/ark.js` (`arkCsvRow`, `ONCHAIN_ARK`), `src/ark/manager.js` (movement types), `src/i18n.js` and `src/locales/*.json` (`savingLabel`, `spendingLabel`) ([spec](../exchanges/coinosv3.md))
- River Account Activity CSV: <https://support.river.com/hc/en-us/articles/45513824178963-How-do-I-download-my-account-activity>
- Bull Bitcoin order CSV export from the Bull account order history
- Bull Bitcoin wallet CSV export from the Bull mobile wallet transaction-history export
- Coinfinity order CSV export from the Coinfinity account order history
- 21bitcoin transaction CSV export from the 21bitcoin app
- Pocket Bitcoin account CSV export
- Relai order history CSV (Transactions → export), layout pinned by a public sample ([spec](../exchanges/relai.md))
- Trade Republic transaction CSV (in the app since April 2026), layout pinned by public samples ([spec](../exchanges/traderepublic.md))
- Strike CSV export from Strike transaction history
- Bisq 1 Portfolio > History and Funds > Transactions CSV exports, pinned from the source: <https://github.com/bisq-network/bisq/blob/7d6f5b089f2ef0e53d182805c74c3899f43f44ea/desktop/src/main/java/bisq/desktop/main/portfolio/closedtrades/ClosedTradesView.java> and <https://github.com/bisq-network/bisq/blob/7d6f5b089f2ef0e53d182805c74c3899f43f44ea/desktop/src/main/java/bisq/desktop/main/funds/transactions/TransactionsListItem.java> ([spec](../exchanges/bisq.md))
- Bitpanda transaction history CSV export (Account → Transaction history → Export), undocumented, layout pinned by real exports ([Bitpanda](bitpanda.md#csv-export))
- Bitvavo transaction-history CSV export (Transaction history → Export), layout pinned by public samples: <https://support.bitvavo.com/hc/en-us/articles/44936625205137-How-can-I-download-my-tax-report>; Bitvavo REST API: <https://docs.bitvavo.com/docs/rest-api/introduction/>
- Bitfinex Reports CSV columns: `bfx-report` (<https://github.com/bitfinexcom/bfx-report>); API v2: <https://docs.bitfinex.com/docs/rest-auth>
- Bitcoin.de BTC account statement CSV (mein Bitcoin.de → Kontoauszug), layout pinned by public samples; Trading API v4 as archived: <https://web.archive.org/web/20201202191159/https://www.bitcoin.de/de/api/tapi/v4/docu>
- Coinos REST API: the server source on git.coinos.io (`routes/payments.ts`, `lib/payments.ts`, `lib/auth.ts`) and the signed-in <https://coinos.io/docs> page ([spec](../exchanges/coinos.md))
- CoinTracking transaction CSV export: <https://cointracking.freshdesk.com/en/support/solutions/articles/29000031008-create-backup-restore-or-export-your-account-data>
- CoinTracking transaction types: <https://cointracking.freshdesk.com/en/support/solutions/articles/29000042783>
- Blockpit transaction CSV export: <https://intercom.help/blockpit/en/articles/12137149-how-to-export-my-blockpit-transactions-as-a-csv-file>
- Blockpit transaction labels (English): <https://intercom.help/blockpit/en/articles/12137143-basics-on-labeling-and-merging-of-transactions>
- Blockpit transaction labels (German): <https://intercom.help/blockpit/de/articles/12137143-basiswissen-fur-das-labeling-und-merging-von-transaktionen>
- Samourai Whirlpool account docs: <https://samourai.kayako.com/article/82-understanding-deposit-premix-and-postmix-accounts>
- Samourai Whirlpool pool-fee docs: <https://samourai.kayako.com/article/81-understanding-pools-and-pool-fees>
- Samourai BIP44/BIP49/BIP84 docs: <https://samourai.kayako.com/article/65-bip-44-bip-49-and-bip84>
- Drongo Samourai crypto/account helpers:
  <https://raw.githubusercontent.com/sparrowwallet/drongo/master/src/main/java/com/sparrowwallet/drongo/crypto/SamouraiUtil.java>
  and
  <https://raw.githubusercontent.com/sparrowwallet/drongo/master/src/main/java/com/sparrowwallet/drongo/wallet/StandardAccount.java>
- Historical Sparrow Whirlpool mix-status code:
  <https://code.sparrowwallet.com/sparrowwallet/sparrow/src/commit/78f0721168f8035f418f0a01fb89ea8e942038c0/src/main/java/com/sparrowwallet/sparrow/control/MixStatusCell.java>
  and
  <https://code.sparrowwallet.com/sparrowwallet/sparrow/blame/commit/176e440195f975253cdfeab08636b1a897bf78a5/src/main/java/com/sparrowwallet/sparrow/wallet/UtxoEntry.java>
- BIP329 labels JSONL: <https://bips.xyz/329>
- BIP352 Silent Payments: <https://github.com/bitcoin/bips/blob/master/bip-0352.mediawiki>
- BIP392 `sp()` descriptors: <https://github.com/bitcoin/bips/blob/master/bip-0392.mediawiki>

## Silent Payments watch-only sources

Kassiber can track BIP352 receives as a local-first, watch-only wallet source.
This is accounting infrastructure only: it does not spend, sign, broadcast,
construct PSBTs, manage sender contacts, or choose a hosted Silent Payments
server for you.

Create a wallet with BIP392 watch-only material and an explicitly selected
backend:

```bash
kassiber backends create sp-local \
  --kind custom \
  --url local://silent-payments \
  --chain bitcoin \
  --network main \
  --silent-payments \
  --silent-payment-scan-file /path/to/sp-scan.json

kassiber wallets create \
  --label "SP receive" \
  --kind silent-payment \
  --backend sp-local \
  --sp-descriptor-stdin \
  --sp-scan-start-height 850000
```

`--sp-descriptor` accepts watch-only `sp(spscan...)` material, or the BIP392
two-key watch-only shape where the scan key is private and the spend key is
public. Spend-private forms such as `spspend` are rejected. Prefer
`--sp-descriptor-stdin`, `--sp-descriptor-fd`, or `--sp-descriptor-file` over
argv so scan material does not land in shell history.

Every Silent Payments wallet must declare a scan birthday: either
`--sp-scan-start-height`, `--sp-scan-start-date`, or explicit full-history mode
with `--sp-full-history --sp-acknowledge-full-history-warning`. Kassiber does
not silently scan from genesis and does not claim completeness before the
scanner reports the requested range complete.

Backends must be deliberately marked Silent-Payments-capable with
`--silent-payments` and must provide either a local scanner JSON file
(`--silent-payment-scan-file`) or a server-assisted scan endpoint
(`--silent-payment-scan-path` plus wallet `--sp-scan-mode server-assisted
--sp-acknowledge-server-warning`). The desktop backend settings dialog exposes
the same capability bit and replacement scan file/path fields; already-saved
scanner paths remain hidden in normal safe reads. Ordinary Esplora/Electrum
scripthash sync is not enough to discover BIP352 outputs; unsupported backends
fail with `silent_payment_backend_unsupported` rather than returning a clean
zero balance.

Server-assisted scans are a trust/completeness tradeoff, not just a transport
choice. The selected backend may learn enough to correlate the wallet, and if
it omits Silent Payments scan candidates, Kassiber cannot independently prove
that a reported-complete range found every payment. Prefer a local scanner or a
self-hosted SP indexer for accounting-critical books. Server-assisted scanner
endpoints must be HTTP(S); Electrum `ssl://` / `tcp://` backends can only be
used with local scanner-file mode.

The local scanner file is outside Kassiber's SQLite/SQLCipher boundary. Treat
it like wallet metadata: keep it in a private, local directory and do not place
it in shared, cloud-synced, or world-readable locations. On POSIX systems,
Kassiber refuses to read scanner JSON files that are not regular files owned by
the current OS user, or that grant any group/other permissions; use `chmod 600`
for scanner output files before syncing.

The local scanner JSON shape is intentionally simple and scanner-agnostic:

```json
{
  "descriptor_fingerprint": "sha256-of-compact-sp-descriptor",
  "complete": true,
  "range": {"from_height": 850000, "to_height": 851000},
  "transactions": [
    {
      "txid": "64-hex...",
      "block_height": 850100,
      "block_time": "2026-06-01T12:00:00Z",
      "outputs": [
        {
          "vout": 0,
          "amount_sats": 50000,
          "script_pubkey": "5120...",
          "silent_payment": true
        }
      ]
    }
  ],
  "utxos": [
    {
      "txid": "64-hex...",
      "vout": 0,
      "amount_sats": 50000,
      "script_pubkey": "5120...",
      "spent_by": null
    }
  ]
}
```

Every scanner payload must be bound to the wallet with `descriptor_fingerprint`
(the hex SHA-256 of the whitespace-compacted `sp(...)` descriptor) or a
matching `wallet_id` / `kassiber_wallet_id`. A `wallet_label` may also be
included and is rejected when it mismatches, but labels are profile-local and
are not accepted as the only binding. The binding fields may be top-level or
inside a top-level `wallet` object. A mismatched or unbound payload is rejected
so one wallet cannot accidentally ingest another scanner result.

Detected outputs must include concrete Taproot scriptPubKeys and must be
explicitly marked with `silent_payment: true`, `owned: true`, or
`matched: true`; unmarked transaction outputs are ignored. Top-level `utxos`
must correspond to those marked transaction outputs or the scan is rejected.
Spend transactions that consume owned inputs must include `fee_sats` (or
`fee_sat`) and should mark owned inputs in `inputs` / `vin` with the same
ownership flags so the inventory can mark the previous outpoint spent.

Receives import as ordinary BTC inbound transactions and active UTXOs; later
spends mark the same UTXO spent and import an outbound BTC transaction.
Re-running sync is idempotent. The reported `range.from_height` /
`range.start_height` or `range.from_date` / `range.start_date` must cover the
wallet's configured scan birthday. If a scanner reports `complete=false`, a
too-narrow range, or another degraded state, Kassiber records partial success,
blocks report readiness for that source, and does not apply a full UTXO
snapshot update until the range completes.

## Import originals

Encrypted books retain exact transaction export bytes in SQLCipher on a
successful file import. This covers Smart Import, provider CSV readers,
generic tables and workbooks. A paired Bisq import retains both files. The Bitfinex Reports ZIP preview
chooses the CSV by transaction type and report number.
Each book stores identical bytes once by SHA-256. A [later export](#re-importing-a-newer-export)
can replace a saved copy when it contains all its data. A link to an existing
payment that received a price conveys no rollback authority over that
payment. Attaching an original supplies no tax, custody or ownership decision.

[Transaction details](smart-import.md#finding-a-transaction-in-its-original-file)
show the linked originals. In connection details, expanding a saved file
under **Imports** opens the same table from the first record. The preview
uses up to nine rows at a time, shortens long cells and never executes
formulas. It requires a supported table of at most 32 MiB, 200,000 CSV
rows or 50,000 workbook rows, 512 columns and two million CSV cells.
The preview can identify a single visible provider table alongside a notes
sheet. Custom workbooks need one nonempty visible sheet. If the file list
cannot load, **Retry** in connection details requests it again. Larger
archived files can still be saved from transaction details.

Only regular, hashed files up to 256 MiB qualify. API traffic, inline input,
JSON, wallet backups and files containing recognized signing material or
Cashu tokens are excluded.
Bank statements and document images use managed attachments. Old imports
need their original bytes and recorded hash for recovery. See
[privacy and security](privacy-and-security.md#selected-exports) before
choosing a folder or sharing an export.

## Text files and dates

Wallet transaction CSV and JSON files accept UTF-8 with or without one
leading byte order mark (BOM). The reader removes it before parsing quotes,
column names or JSON. The original file and its recorded hash stay unchanged.
Use unique column names. A repeated name, including differences only in case
or surrounding or repeated whitespace, can hide a fee or change an asset.
Kassiber refuses these tables before mapping rows. Empty spacer columns in a
ledger sheet or CSV are ignored. Multiple unnamed CSV columns containing data
need unique headings.

Smart Import checks the full width of every record before a provider uses
its own columns. The fixed layouts for Binance Transaction History,
Bitcoin.de, Bitfinex Reports, coinos v3 and Wirex also accept annotation
columns such as `Metadata`, `Export label` and numbered `Extra` fields.
The original keeps those cells. Missing required columns, shifted values
and additional financial or status fields still go through provider checks.

The generic ledger also accepts UTF-16LE and UTF-16BE with a BOM. A malformed
signed file is refused. The workbook evidence viewer can label an unsigned
file as assumed Windows-1252. For booking, verify the encoding and save a
UTF-8 copy first.

Generic CSV, JSON and ledger dates accept ISO dates, RFC3339 timestamps and
day.month.year (for example `31.12.2025`). A date alone keeps day precision
for exchange transfer matching. A clock without an offset uses UTC.
Use an explicit offset for local times, especially around daylight saving
changes. Convert ambiguous slash dates and Unix times to ISO before import.
Provider fields have their own units. Wasabi history uses seconds and
Binance dividend `divTime` uses milliseconds. Both reject epoch conversions
before 3 January 2009, including seconds supplied as Binance milliseconds.

Binance supplemental, Bull Bitcoin, Coinfinity, Ledger Live, Pocket Bitcoin,
River, Strike and 21bitcoin files write amounts with a decimal point. A comma
counts only as a thousands separator, as in `1,234.50`. `0,01`, and a lone
`1,234` that could mean either, stop the import. This happens when a
spreadsheet saves the export with its own number format. Import the
provider's original file. Bull Bitcoin's whole-satoshi columns accept `1,234`.

## Checking settlement before booking

An extra status can change the meaning of an otherwise familiar row.
Generic CSV, JSON and ledger files and the provider readers that accept
additional columns check explicit transaction, order and payment statuses
and cancellation flags before discarding unmapped fields. A pending,
cancelled, conflicting or unknown status stops automatic booking. A provider
with its own cancellation, reversal or confirmation rules still applies
those rules to its native fields. An absent optional column does not prompt
for a status. In JSON this check concerns the transaction object itself,
leaving nested evidence alone.

[File histories](../exchanges/history.md) also check independent execution
prices against the corresponding gross leg. River Account Activity checks
a stated cash total including fees, its currency and sign, and the execution
price even without a total. A market estimate on a transfer has no such authority.
21bitcoin checks the trade type and fee currency. Bull Bitcoin and Pocket
check the exchange amounts before matching payments. Coinfinity compares
the rate with both gross and net cash. A sale fee exceeding the proceeds
stops booking instead of creating a zero-value disposal. Kraken API
preview and sync require positive sale proceeds. Without a cash ledger
leg a quoted fee can represent crypto, so zero does not establish a payout.

A generic CSV or JSON transaction that supplies both a rate and a value
must price the same principal with both. For mapped trades the column
matcher removes any included cash fee before checking the unit price
against the total. Contradictions stay out of automatic booking.

## Generic transaction imports

The [extension SDK](extensions.md#produce-a-crypto-draft) can prepare generic
JSON for fee-free crypto deposits and withdrawals. Review the asset, account,
direction, amount and provenance before importing. Other instruments stay in
the extension preview. The normal wallet scope and import checks still apply.
Draft IDs include the package digest by default. Before importing from a new
build, [check source continuity](extensions.md#produce-a-crypto-draft) to avoid
counting an observation twice.

Generic wallet imports accept JSON arrays or CSV files with these fields:

- `occurred_at`
- `confirmed_at` (optional)
- `txid` or `id`
- `payment_hash` (optional, 64 hexadecimal characters identifying a Lightning payment)
- `direction`
- `asset`
- `amount`
- `fee`
- `amount_includes_fee`: for an outgoing row, whether `amount` already
  contains `fee` (the wallet debit) rather than being sent on top of it.
  `true`, `1` or `yes`, or `false`, `0` or `no` (any case); JSON also takes
  `true`/`false`, `1`/`0`. Blank, absent or JSON `null` says nothing: see
  [fees on sends](#fees-on-sends). Any other value refuses the import, in CSV
  and JSON alike, so a spelled-out `false` never moves the fee into the amount
- `fiat_rate`
- `fiat_value`
- `pricing_source_kind`
- `pricing_provider`
- `pricing_pair`
- `pricing_timestamp`
- `pricing_granularity`
- `pricing_method`
- `pricing_external_ref`
- `pricing_quality`
- `kind`
- `description`
- `counterparty`
- `swap_ref` (optional): the reference both legs of one crypto-to-crypto swap
  share; the import pairs the outgoing and the incoming leg with that
  reference, so the profile's country decides the swap's tax treatment
  ([plan 24](../plan/24-crypto-assets.md))

`amount` should be positive. If you pass a negative amount, Kassiber normalizes it and infers direction when possible.

### Ecash tokens

A Cashu token is money: whoever reads it can spend it. Every import replaces a
token (`cashuA…`, `cashuB…`) in any field of a row, its stored evidence
included, with `ecash-token-removed:` and a short fingerprint before anything
is written, so a file that holds one never makes the book a hot wallet. The
fingerprint is the same each time, so importing the file again still finds its
rows. Logs and text sent to an AI provider drop tokens like private keys.
A row an earlier build stored with a token as its transaction ID is not
recognised again, so importing that file refuses instead of adding it twice.
Kassiber does not change the file itself, and a file you attach to a
transaction is kept as it is: remove tokens from it first.

### Fees on sends

A send's amount and fee fit two readings: 25,418 sat with a 418 sat fee is
either the whole debit (25,000 sat left the wallet) or what was sent with the
fee on top (25,836 sat left). Dedicated importers know their export's reading.
The generic routes cannot: generic CSV and JSON, the
[generic ledger](#generic-ledger-import) (template or mapped columns, also from
the assistant) and [document drafts](#local-ai-photopdf-ocr-drafts). Since
2026-12-05 a file on these routes must say it for every outgoing row with a
fee in its own asset (`BTC`, `LBTC`, another crypto asset), with a positive
amount; a receipt, a fee-free send or a fee-only row reads the same either way.
Earlier builds read a blank as "fee on top", which counted the fee twice for
every export that writes the whole debit, as most wallet exports do.

- A row's own `amount_includes_fee` states it for that row.
- The file states it for its blank rows: `--amount-includes-fee true|false` on
  `wallets import-csv`, `import-json`, `import-ledger` and `import-document`,
  `amount_includes_fee` on `ui.wallets.import_file`, the document import and
  the assistant's import plans, and the desktop's "Fees on sends" choice. A
  row's own value wins. Rows that took the file's statement keep it in their
  stored record (`_kassiber_amount_includes_fee`).
  For a chat attachment with no positive-amount sends carrying a fee,
  Kassiber ignores a file-wide convention supplied by the model. The
  preview and the saved rows both omit that unnecessary statement.
- A file wallet keeps the desktop's answer in its configuration
  (`source_amount_includes_fee`); every sync and import of a file of the
  wallet's own source format reads its sends that way. A file of another format
  asks again.
- Without either, the import refuses and stores nothing
  (`fee_convention_unstated`, naming the count and the first row);
  `wallets analyze-file` and the ledger preview report `sends_with_fee` and
  `fee_convention_needed` first, and the assistant's plan blocks with
  `fee_convention_unconfirmed` until the user answers. A plan whose explicit
  column map leaves out the file's fee column blocks with
  `fee_column_unmapped`.
- A send that includes its fee is valued at what it moved: a `fiat_rate`
  alone prices the amount less the fee, and a value-only row's rate check
  divides by it. Its fee may not exceed its amount.
- Importing the file again with `true` repairs the copy an earlier run of the
  same format stored with the old default: same direction, amount and fee, no
  authored custody review anchoring it, and no stored statement that the fee
  was on top. A stated reading is never flipped; the import names such rows in
  `corrections_ignored` (`field` `amount_includes_fee`). The repaired send
  invalidates the journals, as in [re-importing a newer export](#re-importing-a-newer-export).

CoinTracking and Blockpit define their own reading; their importers do not
take the option ([fees in these exports](#fees-in-these-exports)).

A generic row without `txid`, `id` or a valid payment hash is identified by its date, direction, asset, amount
and fee, plus its occurrence among identical rows of the file (River's
reference-less rows the same way). The first occurrence keeps the identity
earlier builds gave every copy, which merged identical rows into one; a
re-import of such a file adds only the merged copies, never a second set. See
[re-importing a newer export](#re-importing-a-newer-export).

`asset` (default `BTC`) must be one the wallet holds
([plan 24](../plan/24-crypto-assets.md)): `BTC`, `LBTC` or a 64-hex Liquid
asset id in any wallet, another crypto ticker (`ETH`) only when the wallet's
`asset_scope` is `crypto`. A fiat code (`EUR`), a Bitcoin unit (`SATS`) or a
metal is never stored as a holding. The import refuses such a row, naming it
(`csv row 3`) and, for another crypto asset, the command that sets the scope.
A Bitcoin alias (`XBT`) is refused with a request to write `BTC`: earlier
builds stored it as written, a separate asset.
The same applies to BTCPay's `Currency`. A ticker cannot tell a coin from a
stock (`AAPL`), so check what a `crypto`-scope generic file stores.

If imported transactions carry `fiat_rate` or `fiat_value`, Kassiber stores both
the legacy numeric value and an exact decimal string plus pricing provenance.
Fiat values and rates must pass the shared [pricing limits](tax.md#rates-and-tax-input-quality).
When only a fiat value is supplied, import validates the rate derived from that
value and the Bitcoin amount before storing the transaction, but does not store
that inferred rate. The imported total remains a value assertion, so a later
amount correction cannot silently rescale it as a unit-price assertion.
Generic imports default to `pricing_source_kind=generic_import`; source-specific
exports may pass stronger kinds such as `exchange_execution`,
`btcpay_invoice`, `btcpay_payment`, or `btcpay_payout`. Stronger later pricing can replace weaker
earlier pricing for the same transaction.

On an inbound buy or outbound sale marked `exchange_execution`, the total
can include trading fees while the unit rate quotes the market price.
Journals use the total for that trade. Other generic rows with both fields
must agree within rounding precision.

Pricing provenance is separate from observer authority. When a supporting import
matches a transaction whose payload is a chain observation still under its own
closed provenance commitment, the import updates pricing and still-empty
metadata columns but does not replace that stored observation. Only another
authoritative refresh may correct or withdraw it, so a CSV price row cannot cost
the book the evidence a later journal build needs.

If imported transactions do not carry `fiat_rate` or `fiat_value`, `journals process` first tries to backfill pricing from the local rates cache. When `confirmed_at` is present, Kassiber prices from that timestamp; otherwise it falls back to `occurred_at`. Liquid Bitcoin import spellings such as `L-BTC` are normalized to `LBTC` and use the BTC fiat rate because L-BTC is pegged one-to-one with BTC. Coarse provider samples such as daily historical fallback are stored with provenance but quarantined for pricing review instead of being silently accepted as exact FMV.

For inbound transactions, explicit earn-like `kind` values such as `income`,
`interest`, `staking`, `mining`, `airdrop`, `hardfork`, `lending_interest`, and
`routing_income` are preserved and later promoted into earn-like receipts
during journal processing. `wages` is preserved as source provenance but books
as a normal valued acquisition: wage-tax calculation remains outside Kassiber.
Unlabeled inbound rows stay conservative and process as acquisitions.

A generic import into a `custom` wallet keeps that wallet's kind, so its
rows of an exchange account never link to the owner's wallets as exchange
movements. Bind the wallet to the platform its rows come from with
`kassiber wallets update --wallet W --config '{"exchange_platform_binding": "kraken"}'`
([platform bindings](custody-resolution.md#platform-bindings)); a
`counterparty` naming the exchange does not bind it.

## Moving from CoinTracking or Blockpit

The desktop migration flow lives under **Add connection -> Files**. It offers
three separate sources:

- **CoinTracking** imports the provider's complete transaction CSV into a dedicated
  historical wallet.
- **Blockpit** imports the provider's unfiltered transaction CSV into a dedicated
  historical wallet.
- **Prior tax report** copies a PDF or other report file into Kassiber's managed
  evidence store, records its provider and tax year, and never treats the
  report's totals or lot assignments as transaction facts.

The dedicated provider wallets are historical accounting containers, not
on-chain wallet discovery. Import and sync each real descriptor/xpub wallet
separately when you want authoritative ownership, balances, UTXOs, and automatic
overlap reconciliation. The provider CSV can stand alone when only the historical
accounting record is available.

The two CSV paths create ordinary rollback-capable import runs and preserve
each original provider row in `transactions.raw_json` for audit.
Straightforward trades, deposits, withdrawals, income, mining, staking,
interest, gifts, fees, and losses map to Kassiber's existing transaction
taxonomy. Complex loans, derivatives, liquidity-pool events, collateral
movements, and other labels whose tax meaning cannot be inferred safely fail
closed. Review those rows and enter the resulting facts through the Generic
ledger rather than relabeling them automatically.
Blockpit files built on the "Blockpit Excel" manual-import template, whose
optional columns end in `(optional)`, import their fee, comment and
transaction id the same way.
Blockpit documents one export schema with English columns, while label values
follow the account language; Kassiber accepts the documented English and
German labels for the transaction kinds above. Country selection changes
Blockpit's tax calculation and report configuration; Kassiber does not branch
this transaction parser by tax country.
Blockpit's `Non-Taxable (In)` / `Steuerfrei (Ein)` labels import as ordinary
acquisitions rather than income. `Non-Taxable (Out)` / `Steuerfrei (Aus)` rows
retain a dedicated non-sale kind and go to explicit review instead of being
silently taxed as market sales.
CoinTracking's non-taxable receipt variants import as acquisitions rather than
income. Its non-taxable expense variant is retained as an outflow but goes to
the existing non-sale-disposal review gate instead of being taxed as a sale.
A migration wallet is never bound to a platform ([platform
bindings](custody-resolution.md#platform-bindings)): one export mixes every
account, so CoinTracking's `Exchange` or Blockpit's `Integration Name` column
never makes its rows an exchange's. To link an exchange account's movements,
import that account's own export (or a generic file of only its rows into a
bound `custom` wallet).

### Fees in these exports

The two tools state the same trade differently, and both say so in their help.

| | CoinTracking | Blockpit |
| --- | --- | --- |
| A fee in a currency of the row | is already inside the amounts; the fee column only informs | is apart from the amounts |
| Buying 1 BTC for EUR 500 plus a EUR 5 fee | Sell 505 EUR, Fee 5 EUR | Outgoing 500 EUR, Fee 5 EUR |
| A sale that pays out EUR 101.40 after a EUR 0.25 fee | Buy 101.40 EUR, Fee 0.25 EUR | Incoming 101.65 EUR, Fee 0.25 EUR |
| Sending 1 BTC with a 0.001 BTC fee | Withdrawal 1.001 BTC, Fee 0.001 BTC | Outgoing 1 BTC, Fee 0.001 BTC |
| A fee in a third currency | moves a balance only through its own `Other Fee` row | moves the balance |

Sources, read on 2026-12-23: CoinTracking,
[Entering fees](https://cointracking.freshdesk.com/en/support/solutions/articles/29000007202-entering-fees)
and [How fees are handled](https://cointracking.freshdesk.com/en/support/solutions/articles/29000039588-how-fees-are-handled-within-cointracking);
Blockpit, [Trade](https://intercom.help/blockpit/en/articles/12137158-transaction-label-trade)
and [filling in the template](https://intercom.help/blockpit/en/articles/18487966-transfer-an-unsupported-exchange-csv-file-into-the-blockpit-excel-template-guide)
("outgoing, incoming and fee together must exactly match the movement on your
account"). No real export has confirmed them yet.

Kassiber reads each file by its own tool's rule. A CoinTracking send is stored
as the wallet debit with `amount_includes_fee`, and a fee larger than its
amount is refused. An `Other Fee` row in another crypto asset is a fee-only
spend, like a fee a trade names. If both name the same fee (exchange, time,
asset and quantity), it is booked once; without such a row the fee the trade
names is kept. The [export](#moving-to-cointracking-or-blockpit) and
the [comparison](#checking-cointracking-or-blockpit-against-the-book) follow
the same rules. A CoinTracking file that Kassiber itself wrote before
2026-12-23 states a send without its fee: export it again instead of importing
it. A Bitcoin receipt from which Blockpit takes a fee still books
the amount before that fee.

**CoinTracking imports from earlier builds** put the fee on top, so a purchase
cost too much, a sale brought too little and a send left twice its fee.
Import the complete export again:

- sends take the right reading and trades against fiat the right value, both
  counted in `updated`; process the journals afterwards. A price you set
  yourself stays, and a send a custody review anchors is named in
  `corrections_ignored`;
- where the earlier reading stored other quantities (in a wallet that holds
  other crypto assets: a receipt with a fee in the received asset, an
  `Other Fee` row, a swap with a fee in what was given), the import stops with
  `import_earlier_fee_reading` and writes nothing, so no transaction is booked
  twice. [Undo the earlier run](#import-runs-and-rolling-one-back), then import
  again.

### Assets: Bitcoin by default, other crypto assets by choice

Which rows import depends on the provider wallet's `asset_scope`
([plan 24](../plan/24-crypto-assets.md)). Both scopes report what they did in
the result's `assets` field (`scope`, `skipped` and `excluded` rows by
ticker, and with skipped assets a `next_step` naming the command that keeps
them) and its `swap_pairs` count.

- **`bitcoin`** (the default): BTC and L-BTC rows import as they always have.
  Rows in other crypto assets are skipped and counted by ticker. A row that
  trades BTC for another crypto asset, or pays a fee in a third asset, stops
  the import. Its hint names
  `kassiber wallets update --wallet W --config '{"asset_scope": "crypto"}'`,
  which imports it.
- **`crypto`**: every crypto asset imports, in the same 10^-11 unit as BTC.
  Amounts finer than 11 decimals are refused, never rounded.
  - Buys and sells against fiat carry the fiat leg as their exact execution
    value, as for BTC, with a fiat fee in the trade's currency read as the
    [tool defines it](#fees-in-these-exports).
  - Deposits, withdrawals, income, staking, mining, airdrops, forks, gifts
    and losses import as for BTC, unpriced until priced in review.
  - A crypto-to-crypto `Trade` becomes two unpriced `swap` legs (outbound
    and inbound) that the import pairs with the policy the profile's country
    recommends. Elsewhere the swap is taxable, and its legs wait in missing
    price review. In Austria it is tax-neutral and carries the basis, but the
    engine still needs both legs' prices. Until they are priced
    (`journals quarantine resolve price-override`, or the desktop's price
    review), `journals process` holds the pair as
    `at_swap_basis_carry_unresolved` with `missing_spot_price`. The rate cache
    prices only BTC.
  - A fee in either leg's own asset stays on that leg, as a BTC fee does on a
    BTC row. A fee in a third crypto asset becomes its own outbound `fee` row,
    a fee-only spend (amount 0, the quantity as its fee) that the tax engine
    books under the country's fee rule rather than as a sale. In a
    CoinTracking export an `Other Fee` row for the same fee books it instead.
  - A fiat fee on a crypto-to-crypto trade is refused, because there is no
    fiat leg for it to belong to.

Neither export names the currency of its value columns. Blockpit's export
has none. CoinTracking's transaction export and import template have only
"Buy/Sell Value in Account Currency"; its Trade List view names the currency
("Buy value in EUR"), but in a different column layout. So swaps stay
unpriced rather than assuming the profile's currency.

Tickers carry no asset type in these exports, so the `crypto` scope refuses
what might not be a crypto asset, naming the row:
- Bitcoin units such as SATS;
- ISO 4217 currencies outside the supported fiat list, and metals such as XAU;
- malformed tickers;
- a two-asset row that is not a `Trade`.

Re-imports deduplicate. Rows with a provider id (`Tx-ID`, `Trx. ID`) keep it
as their external id. Blockpit fills that column with the exchange or chain
id where it has one, otherwise with the user's own id. Rows without an id are
identified by their date, asset, direction, amount and fee, plus their
occurrence among identical rows. Neither format gives a swap an id that is
certain to exist and be unique, so a swap's legs are identified the same way
from the whole trade:
`cointracking-swap:` or `blockpit-swap:`, then
`<sha256 of its date, legs, fee and provider id>:<occurrence>` and `:out`,
`:in` or `:fee`. Re-importing the same export, or turning the
scope on and importing it again, adds only the rows that were not there and
authors each swap's pair once.

If a later export updates a row and resolves an ambiguous wallet match,
Kassiber closes the automatic import question. A confirmed match stays
excluded as evidence. A row with no remaining match counts again. Your
own inclusion decisions and review status take precedence.

Command-line equivalents:

```bash
kassiber wallets import-cointracking \
  --workspace W --profile P --wallet "CoinTracking history" \
  --file cointracking-transactions.csv

kassiber wallets import-blockpit \
  --workspace W --profile P --wallet "Blockpit history" \
  --file blockpit-transactions.csv

kassiber documents import-report \
  --workspace W --profile P --provider CoinTracking --tax-year 2025 \
  --file CoinTracking_Tax_Report_2025.pdf
```

These wallet imports require the target wallet to exist; the desktop flow
creates it automatically. The CLI rejects a provider CSV aimed at any other
wallet kind, especially a descriptor wallet, so imported provider metadata can
never overwrite the authoritative observation. A prior tax report is supporting
evidence for the migration and later review, not a substitute for transaction
history.

### Choosing the assets before the first import

`ui.wallets.import_preview` (`source_file`, `source_format`, `label?`;
local, nothing stored) reads a provider file under both asset scopes before
its wallet exists and answers `other_assets` (rows per crypto ticker the
`bitcoin` scope would skip, the `assets.skipped` an import would report),
`excluded` and `unread` (as an import reports them), `bitcoin_only` (with
`bitcoin_only_error` when the `bitcoin` scope cannot import the file, such
as a trade of BTC against another coin) and `choice` (whether there is
anything to choose). Formats that keep no other crypto asset, and Bitfinex
and Bitcoin.de, which read only BTC, offer no choice. When neither scope can
read the file the preview returns the error the import would, before any
wallet exists. A file the `crypto` scope cannot read names the reason in
`crypto_error` (the other assets cannot be kept, so there is no choice).
`ui.wallets.create` takes the answer as `asset_scope`. The preview's
`preview_token` binds the book and the file's bytes: `ui.wallets.create` and
`ui.wallets.import_file` with it refuse a file that changed since
(`import_preview_stale`, nothing created or imported), so the answer always
covers what is imported. With `binance_history_csv`, both read a Binance
Auto-Invest or dividend export as the `binance_supplemental_csv` it is: the
preview's `source_format` says so and offers no choice, and the import defaults
to `mode: "relevant"`, which only adds to entries the book has. On the command
line, create the wallet with
`--config '{"asset_scope": "crypto"}'` (or `wallets update` later).

The desktop's **Add connection** runs this check before it creates a provider
wallet from a file and asks nothing (owner decision, 2026-12-24): when the file
holds other crypto assets the `crypto` scope can read, the wallet is created
with that scope and keeps them all; otherwise it keeps the default. When the
`crypto` scope cannot read them, the dialog says why before importing Bitcoin
only. The scope holds even when the file is imported later (the box to import
right away unticked). The import right after the create carries the preview's
token: when the file changed after the check, the dialog checks once more and
then stops, and an import after the create refuses and says so. **Track Bitcoin
only** on the connection's page turns other coins off for later imports; an
existing `bitcoin` wallet keeps the import result's notice and its **Also track
these assets** confirmation.

### Reconciliation with descriptor wallets

Descriptor/xpub wallets remain the authoritative, watch-only source for the
on-chain history they observe. The provider CSV and descriptor wallets can be
added in either order. Kassiber runs the same idempotent reconciliation after a
provider import and after an authoritative descriptor/xpub sync:

- one canonical transaction-id match tags and excludes the provider copy;
- multiple chain matches, or exact timestamp/direction/asset/amount without a
  shared chain id, tag and exclude the provider row for review; and
- provider-only history remains active.

CoinTracking's standard transaction CSV may omit its optional `Tx-ID` column.
Those rows still import, but an exact economic collision is held for review
instead of being treated as a proven chain duplicate. If the source itself
contains multiple identical ID-less rows, Kassiber stores each occurrence. One
counts and each further one is held for review; include it if both are real.
Rows of the same moment and amount that differ in kind or value are all held.
Rows the book already holds stay held until you include one, and the same file
is still recognized on a repeat import.

This cross-wallet pass complements the normal wallet-local fingerprint dedupe,
so importing the same CSV again remains harmless while a later descriptor sync
can still resolve overlap. It does not guess that similar timestamps or amounts
are the same event. Reconciliation tags and exclusion changes are transactional,
run inside the same transaction/savepoint as the triggering import or sync, and
mark journals stale only when their accounting state actually changes.

Blockpit exports reduce linked transfers to their underlying deposit and
withdrawal rows. Kassiber therefore imports those rows conservatively; run the
normal transfer-matching and review workflow after import instead of assuming
the former Blockpit link proves ownership.


## Moving to CoinTracking or Blockpit

`kassiber transactions export --export-format cointracking-csv` and
`--export-format blockpit-csv` (or the desktop **Export** dialog; `--period` or
`--from`/`--to` narrow it to a calendar period) write the
book's transactions, or the wallets named with repeated `--wallet`, in CoinTracking's custom
CSV import format or the "Blockpit Excel" manual-import template. The wallet
label becomes CoinTracking's Exchange and Blockpit's Integration Name; dates
are UTC.

Each row's type comes from the processed journal: buys and sales with a cash
leg become trades, income/mining/staking/airdrop/interest keep their kind,
payments become Spend/Payment, own-wallet transfers become withdrawal/deposit
legs with the Kassiber pair ref in the comment. What the processed journal
applied decides, not the policy requested when pairing: a conversion it books
as a disposal and an acquisition becomes a sale and a purchase at the booked
proceeds and cost, so the tool sees the same gain (zero for a basis-carrying
conversion, a speculation gain for converted Austrian Altbestand). A swap the
journal books as tax-neutral (`neu_swap`) has no import row there; it is
exported as plain transfer legs and listed in the export's warnings for review
in the target tool. Payments and income reviewed as not taxable use the tools'
non-taxable types (CoinTracking "Expense/Income (non taxable)", Blockpit
"Non-Taxable (Out/In)"). A row that is part own-wallet transfer and part
payment or income, or a conversion reviewed as not taxable, cannot be one
import row without changing its tax result, so the export stops with
`platform_export_unsupported` and names those rows. Assets without a ticker (issued
Liquid assets) are written by asset id. Value columns are in the book currency.
The export refuses to run on stale journals, failed sources, or quarantined
transactions in scope, so the other tool never receives a guessed event.
Formats live in `core/transaction_formats.py`; another tool is one new entry.

## Checking CoinTracking or Blockpit against the book

`kassiber reports cross-check --tool cointracking|blockpit --file <export.csv>`
compares a tool's own transaction CSV with the book without importing it. The
file is read with the same parser as `wallets import-cointracking` /
`import-blockpit`, but one unreadable row does not stop the rest: it is listed
as unreadable with the importer's message.
Non-finite tool value cells also mark only their own row unreadable; healthy
rows continue through matching and totals.

Rows are paired by transaction id and direction first (Kassiber's own tool
exports carry the txid, or the Kassiber row id for rows without one), then by
id against transactions excluded in Kassiber. Only then is a row without an id
match paired with a transaction of the same direction and asset whose amount
matches to the satoshi, with or without the fee folded in, within a day; these
show as matched "by amount and time", and two different on-chain txids are
never paired this way. A whole-hour clock offset that most id matches share (a
tool account kept in local time) is applied and reported once; ordinary drift
is not mistaken for one.

Each pair is checked for amount, fee, value in the book currency (beyond 1 % or
one unit), time and type. Two dates in different tax years of the book's
calendar are a tax-relevant difference however close they are. Types compare
by tax meaning: a tool's deposit next to Kassiber's acquisition from an unknown
sender agrees, a tool's withdrawal next to Kassiber's disposal does not. Stale
journals switch the type comparison off with a notice instead of blocking.
Malformed stored book timestamps refuse the comparison with `validation`;
they cannot become year-1 dates or silently disappear from a year filter.

The result lists every row as `different`, `only_tool`, `only_kassiber`,
`excluded_in_kassiber`, `matched` or `not_comparable`, with per-asset totals.
`pairs` puts each Kassiber wallet next to the tool's name for it (CoinTracking's
Exchange, Blockpit's Integration Name: the name whose rows matched that wallet
most), and every row carries its `pair`. A wallet only one side has is one
`kassiber_only` or `tool_only` pair rather than a list of missing rows. `--year` uses the book's calendar; `--wallet` and `--source` are
repeatable filters. With every wallet in scope, wallets imported from the same
tool are skipped, since they would only match themselves
(`--include-tool-wallets` keeps them). By default only BTC and L-BTC rows are
compared and other assets are counted. `--xlsx <path>` writes the comparison as a workbook
with Summary, Differences, Only in tool, Only in Kassiber, Excluded in
Kassiber, Matched and Not comparable sheets.

The desktop **Reconcile** screen's **CoinTracking & Blockpit** mode runs the same comparison on a
file picked there. It recognizes which tool wrote the file from its header,
lists the wallet pairs, and shows each transaction with the tool's and
Kassiber's side next to each other.

### Other crypto assets in the comparison

`--include-other-assets` (on the desktop **Include other crypto assets**)
compares every crypto ticker. The rows are read as an import into a wallet with
`asset_scope=crypto` reads them, with the same
[fee conventions](#fees-in-these-exports). It affects this comparison and its
workbook only, never a wallet's import scope.

- A swap counts as two rows and a fee paid in a third asset as one more. Each
  keeps the file's row number, source and id.
- Quantities compare exactly, to 11 decimals; BTC and L-BTC keep their
  tolerance of under one satoshi. A row with a finer amount is listed as
  unreadable. The workbook writes these quantities as text to keep every digit.
- Values come from a payment in the book currency, else from the file's own
  value columns, as in the Bitcoin comparison. A trade paid in another currency
  without either is reported as a currency difference, and income without a
  value leaves the income total open.
- Tickers are compared as text. A match says nothing about the token's network,
  ownership or tax treatment.
- CoinTracking's site numbers some codes (`SOL2`, `DOT2`, `UNI2`). If an export
  writes them, those rows do not match `SOL`, `DOT` or `UNI` in the book.

## Generic ledger import

The generic ledger is a fill-in template for entering transactions by hand —
useful when there is no provider export, or for one-off corrections. It is the
column-mapped, Bitcoin-scoped front end over the generic import shape above, so
you do not have to know Kassiber's internal field names.

Write a blank template, then import the filled file:

```
kassiber wallets ledger-template --file ledger.xlsx   # or ledger.csv
kassiber wallets import-ledger --workspace W --profile P --wallet WID --file ledger.xlsx --dry-run  # preview
kassiber wallets import-ledger --workspace W --profile P --wallet WID --file ledger.xlsx            # import
```

`ledger-template` does not need a database. The `.xlsx` template ships a
`Transactions` sheet (with a `Type` dropdown) plus a `Legend` sheet; the `.csv`
template is the header row with example rows. The importer reads `.xlsx` (via
the native Rust XLSX reader) and CSV/TSV (delimiter sniffed). Legacy binary `.xls`
is not read — save as `.xlsx` or CSV first.

The native Rust importer reads stored and DEFLATE-compressed XLSX members in
memory, without extracting files or resolving external XML entities. It limits
archives to 4,096 entries, 32 MiB per decompressed member, 128 MiB for the input
archive and total decompressed members, and a 200:1 compression ratio.
Rectangular cell ranges total at most 1,000,000 cells across the workbook; XML is limited
to 64 nested elements and 4,000,000 nodes per part. A shared 512 MiB
materialization budget accounts for XML nodes, namespace and attribute copies,
shared strings and worksheet allocations before making them. Overlapping ZIP
members, mismatched local headers and CRC failures are refused. Files exceeding
these limits return validation errors before importing observations.

`--dry-run` previews what would import (also a no-DB read): it returns
`{rows_read, mapped, errors, problems[], preview[], confident, detected[]}` and
persists nothing, collecting a row-numbered problem for every rejected row at
once (the real import stops at the first bad row). In the desktop, open
**Add source → Files → Use Kassiber template** to download or import a
template. The template reader preserves fields such as payment hashes and
transaction IDs. Drop or select an unfamiliar table in Smart Import to open
the [column preview](#matching-the-columns-of-any-table) directly. To force a
preview for a known format, use **Add source → Files → Custom CSV / Excel**.

### Bring your own file (auto-detected columns)

You do not have to use the template. A file that isn't in the template shape (no
`Type` + Received/Sent columns) is **auto-detected**: `infer_ledger_columns`
matches common header aliases — date; a `Type`/`Side` column, or a
direction/sign, or separate sent/received columns; fee; fiat currency/price/value;
note; transaction id — and remaps each row onto the ledger shape, so it imports
through the *same* normalizer and its `Type`→tax-kind taxonomy + exact pricing.
Rows without an explicit type become `Buy`/`Sell` when a cash counterleg is
present, or `Deposit`/`Withdrawal` by direction when only a valuation price/value
is present. When the columns can't
be recognized the import returns a `ledger_unrecognized` error (the desktop
opens the file's [columns](desktop.md) to match them); the dry-run/preview
returns `confident: false` with the detected columns instead of raising. Template
files are unaffected — they still take the native path.

Column names and row values are both matched in English and German (`Typ`/`Art`,
`Richtung`, `Menge`/`Betrag`; `Kauf`/`Verkauf`, `Einzahlung`/`Auszahlung`,
`Eingang`/`Ausgang`, `Empfangen`, `Gesendet`), so an Austrian export usually
needs no mapping at all. Deliberately *not* mapped: `Überweisung`/`Transfer`,
which does not state a direction — an unrecognized `Type` is rejected with a
row-numbered problem rather than guessed.

**Check that the Type column was recognized.** With no `Type` and no direction
column, each row's direction is the amount's sign alone, so an export whose
amounts are all positive imports every row — sales included — as an inbound
`Deposit`, and nothing is rejected. `analyze-file` reports this as
`row_kinds_from_amount_sign: true` with `next_step.action = map_row_kinds`; map
the file's own Type column (with `type_map` for its vocabulary) unless the export
really is transfers only.

**Check the units.** An amount column whose header does not name an asset
(`Amount`, `Menge`) is read as BTC. When the file states nothing *and* the
amounts are too large to be BTC, `analyze-file` reports
`amount_units_unconfirmed: true` with `next_step.action = confirm_amount_units`
rather than importing a satoshi column 1e8 too high. Headers that do name the
unit (`BTC Amount`, `Sats Amount`, `L-BTC Amount`) are believed and converted;
otherwise map an asset column or pass `amount_header_asset`.

An amount that would fall back to BTC needs extra care. If an unused
asset column contains a value, or an otherwise unrecognized column contains
`BTC`, `XBT`, `LBTC`, `L-BTC`, `SAT` or `SATS`, the generic importer can
stop with `asset_column_unmapped`. The analyzer reports `map_asset_column`.
Map `asset` or map `received_asset` and `sent_asset` for separate amounts,
then check the preview again. This check also applies to the CLI. It
prevents a row stating 12 SATS from silently becoming 12 BTC when the unit
column is left out. It cannot recognize every name or abbreviation. A
recognized description column containing “BTC” alone does not set the unit.

**Choose the header below a preamble.** Kassiber takes the first
non-empty row as the header, so a bank-style export whose first line is the
account holder or a date range has its columns misread. `analyze-file` detects
this structurally (the row is narrower than the rows below it), reports
`header_is_preamble: true` with `next_step.action = strip_preamble`. In chat
the assistant can try `columns_row` and `sheet` on the original file. On the
CLI, remove the lines above the real header in a copy and analyze it again.
The analyzer withholds a suspected preamble from remote models. You can also
[match the columns](#matching-the-columns-of-any-table) below it.

### Matching the columns of any table

`ui.wallets.table_match` ([daemon](daemon.md#matching-a-table)) and `--plan` on
the CLI read any CSV, TSV or XLSX table. Kassiber suggests what every column
is, asks what the file leaves open, and shows each row as it would be booked.
A matched timestamp column accepts 10-digit Unix seconds and 13-digit Unix
milliseconds. The preview and ledger receipt retain nonzero milliseconds.
The book clock uses whole seconds. Within a matched file, rows sharing a
second take their source positions in order of their precise times, with
file order breaking ties.

```
kassiber wallets analyze-file --file export.csv --plan '{}' > match.json      # suggest, no DB
kassiber wallets import-ledger ... --file export.csv --plan @match.json --dry-run
kassiber wallets import-ledger ... --file export.csv --plan @match.json
kassiber wallets inbox-plan --path export.csv --columns 1=match.json          # or as a file of a drop
```

The import is the one of [Smart Import](smart-import.md): the same comparison
with the book, the same review for rows that may repeat one, the same undo in
the desktop.

It finds the sheet, the delimiter, the encoding and the header row below a
title by itself. Columns are matched by their header (English and German) and
by their cells. When named columns tie for the amount or coin, pick the
correct column. The plan leaves those candidates unassigned until you choose.
The figures go through the same normalizer as the template.
An explicit total stays a total regardless of the implied exchange rate.
Received and sent amounts can carry a fiat or crypto unit. An invalid amount
on either side blocks the row, even in a one-row export.
For a BTC/EUR purchase the received side is BTC and the sent side is EUR.
A sale reverses those sides. The pair, currency and amounts must agree.
A separate total must match the cash side or the principal before an
explicitly included fee. A negative execution price blocks the row.
When several fee columns have values, choose the one containing the full fee.
If the charges are separate, combine them in the source file first.
If the fee has no unit, the matcher asks which side paid it. Answering
whether the amount includes the fee does not settle its currency.
A price of 60 EUR per mBTC values 10 mBTC at 600 EUR. If a sale includes
a crypto fee in the amount sent, the execution price applies only to the
quantity sold. The priced asset must match the trade. Conflicting
denominations in an amount or fee block the row.
An unfamiliar code in the Type column needs a label decision even when
the received and sent amounts suggest a purchase or sale.
An empty status in a named status column needs confirmation before booking.
A plan keeps type labels in `kinds` and settlement answers in `statuses`.
For example, `{"kinds":{"":"Deposit"},"statuses":{"":"final"}}` answers
both questions when the type and status are blank. Use `skip` in the
corresponding map to leave out rows with that label.
An amount headed `Liquid Bitcoin` is denominated in LBTC.
A note such as `Refund` does not cancel a deposit.

**Asked, never assumed.** Rows stay `open` and out of the import until the plan
answers:

| Question | When |
| --- | --- |
| `date_order` | `03/04/2025`, and no day past the 12th in the column |
| `decimal` | `1.820`, and neither the column nor another one's marks settle it |
| `unit` | whole amounts from 21 up without a sats header, sats below 1, a unit Kassiber does not know, or a fee that could be coins or money |
| `currency` | money without a currency |
| `label` | a row type Kassiber does not know, a transfer without a sign, or an unknown status |
| `no_type` | no column says what a row is |
| `fee_included` | nothing shows whether an amount has its fee in it |

**Fixed ticker.** Set `unit` on an amount column to use a single coin, for
example `{"index":2,"field":"amount","unit":"PEPE"}`. The amount stays exact
to eleven decimal places. A contradictory ticker keeps the row out. A fixed
altcoin supplied for an unlabeled column is local to that import. Reusing the
same headings in another export cannot transfer that ticker.

**Crypto tickers.** The matcher reads a ticker from an asset, coin, symbol or
ticker column, from the base of a trading pair, or alongside the number in
a heading or cell (`Amount ETH`, `0.12 ETH`). A table with an asset class
must identify the row as crypto. A ticker alone cannot distinguish a token
from a security, so check the preview of a file without an asset class.
A new Smart Import wallet keeps the recognized crypto assets. An existing
Bitcoin-only wallet needs a different destination or an explicit change of
scope before it can take a matched table containing other coins.

A row can have one crypto leg and an optional fiat leg. For a receipt
with a fee in the same asset, including BTC, the matcher asks whether
the amount already includes the fee if the saved mapping leaves this open. Only a gross amount needs the fee deducted. The matcher checks
the amount and fee separately to 11 decimal places before subtraction.
Conflicting units and fees in a third coin stay out for correction.

**Units.** BTC, sats, mBTC, bits (µBTC), kSats and msat are converted exactly
when the header, a unit column or the cell names them. Any other word for
bitcoin (`nBTC`, `MSats`, `Tsd. Sats`) is asked, with no suggestion. An amount
finer than 1 msat in a unit other than BTC or L-BTC stays out (`amount`).

**Status.** With a status column only final rows are booked (`Completed`,
`Ausgeführt`). Anything else Kassiber knows (`Pending`, `In Bearbeitung`,
`Refunded`, `Cancelled`) is skipped. An unknown status, a blank or a number is
a `label` question with the options `final` and `skip`; its `column` is the
status column and the answer goes to `statuses`. Older `final` answers in
`kinds` are read as status confirmations. A `skip` in `kinds` applies only
to the type, so an unknown status may need confirmation once more.
A column mapped to a date
or time can be named `Completed` or `Confirmed` without becoming a flag.

A price per coin settles `fee_included` for fees in money: 0.01 x 60,000 is
600, so a total of 601.20 has the fee of 1.20 in it. A plan that is sent back
holds only what is settled, so it never answers a question by accident.

**Left out**, and counted in `left_out`:

- crypto-to-crypto trades, including trades against a stablecoin, and rows classified as non-crypto (`unsupported_asset`);
- rows priced in another currency than the book's (`currency`). Set the total,
  the price and the fee to `ignore` to import them without a price;
- a sign against the row's type (`no_direction`);
- rows whose status is not final, and closing totals (`other`).

Times without an offset are read as UTC unless the plan names a `timezone`.

**Counted once.** Importing the file again, or after answering a question, adds
only the missing rows. Every booked row keeps a digest of its file row. The
same row under another reading (sats for BTC, day for month) stops the import
with an `overlap` decision: `import` keeps the book's version, on the command
line `--changed-rows skip`. To take the new reading, undo or roll back the first
import.

A table does not say which account it is from, or whose clock it kept. So each
row is compared with the whole book, the wallet it goes to included: the same
direction and a near amount within 26 hours is held for review with the row it
may repeat. Exports and API syncs that come later are compared with the table
the same way. A purchase the table itself shows leaving again, and coins that
only passed through a wallet, are no repeat.

**Remembered.** A finished import keeps the matching in the encrypted book,
under the names and order of the header: columns, units and labels, no rows.
Smart Import reuses a complete mapping automatically when previously
imported cells also establish the destination. A shared header alone only
suggests the mapping. See [tables with matched columns](smart-import.md#tables-with-matched-columns).
The book keeps the latest 64 mappings. Wiping its data deletes them.

Files with keys or recovery words are refused. A column that only repeats a
few words (`Deposit`, `Sell`) is not taken for a phrase here. A run of five or
more different words with a valid checksum is.

### Mapping the columns yourself (`--column-map`)

When auto-detection can't recognize a file — an exchange with no predefined
importer, unusual headers, or a non-English label vocabulary — supply the plan
explicitly instead of retyping the data into the template:

```
kassiber wallets analyze-file --file export.csv            # headers + inferred plan, no DB, no network
kassiber wallets import-ledger ... --file export.csv --column-map '{"date":"Ausfuehrung","amount":"Stueck"}' --dry-run
kassiber wallets import-ledger ... --file export.csv --column-map @plan.json
```

`analyze-file` needs no database and makes no AI call: it reports the file kind,
the header row, the plan `infer_ledger_columns` guessed, how many rows would
import, and which rows would be rejected and why. `@path` reads the JSON from a
file. The daemon kinds are `ui.wallets.analyze_file` (read-only) and
`column_map` on `ui.wallets.ledger_preview` / `ui.wallets.import_file`.

A plan maps ledger fields to the file's **own** header values. Fields are the
keys of `infer_ledger_columns`' plan (`date`, `type`, `direction`, `amount`,
`received`, `sent`, `fee`, `fiat_currency`, `fiat_value`, `fiat_rate`, `note`,
`txid`, `counterparty`, …), plus:

- `type_map` — translate the file's `Type` values onto canonical ledger Types,
  e.g. `{"ACQ-MKT": "Buy", "LIQ-MKT": "Sell"}`. Targets must already be
  recognized Types, so a mapping can rename vocabulary but never invent a tax
  kind. **It can still name the wrong one.** Mapping `Kauf → Sell` is accepted:
  the Type is real, and on an amount-only file the direction is derived *from*
  the mapped Type, so there is no cash-leg sign to contradict it. This is the one
  place where a mapping decides a tax kind rather than just a column name —
  check a `type_map` in the preview before importing.
- `*_header_asset` (`amount_header_asset`, `fee_header_asset`, …) — state what a
  numeric column is denominated in when its header does *not* say (e.g. a plain
  `Amount` column that is really L-BTC). A hint that contradicts a header which
  already states an asset is rejected — relabelling a `BTC Amount` column as
  `SATS` would import every row 1e8 too small with no rejected row to notice.
  These fields cannot be set from chat at all: an asset is a value, not a name.

A plan is validated against the file's real headers before anything is read as
money: an unknown field, a column the file does not have, one column claimed by
two fields, or a `type_map` target that is not a real Type is rejected. A minimum
usable plan is a date column plus one amount column.

**Check the amounts even if all rows parse.** The same normalizer reads
each value from the file. Two columns can both contain valid numbers.
Mapping a balance as an amount can still produce the wrong transaction.

### Columns

| Column | Meaning |
| --- | --- |
| `Type` | What happened (see the table below). Required. |
| `Date` | `YYYY-MM-DD`, a full timestamp, or `DD.MM.YYYY`. Required. |
| `Received Amount` / `Received Asset` | What came in. For a Buy: the Bitcoin you bought. |
| `Sent Amount` / `Sent Asset` | What went out. For a Buy: the fiat you paid. |
| `Fee Amount` / `Fee Asset` | Optional. A blank `Fee Asset` means the fee is in Bitcoin (on-chain/network fee). A fiat fee must be in the same currency as the row's fiat amount. Whether `Sent Amount` includes a Bitcoin fee is the file's to say ([fees on sends](#fees-on-sends)). |
| `Fiat Value` | Fair-market value in the book currency. Use it for Income/Mining/Spend/Gift rows that have no cash leg. |
| `Counterparty` | Optional. Exchange, merchant, or person. |
| `Note` | Optional free text, stored as the transaction description. |
| `Tx-ID` | Optional but recommended — the dedup key. Without it, rows dedup by their economic fingerprint (date/direction/asset/amount/fee) and their occurrence among identical rows, so two identical rows stay two rows. Earlier builds merged them; re-importing such a file adds only the copies they merged. |

Each row carries exactly **one Bitcoin leg** (`BTC`, `LBTC`, or `SATS`); the
other side, when present, must use a supported fiat code such as EUR, USD or
CHF before it can become exact `exchange_execution` pricing. Altcoins,
stablecoins and unknown symbols on the cash side are rejected with the row
number; an explicit `Fiat Value` does not turn those assets into fiat. For a
separately valued Bitcoin leg, omit the opposing asset and amount and enter
its reviewed `Fiat Value` in the book currency. Crypto-to-crypto rows (Bitcoin
on both sides) are rejected. Amounts are in BTC (e.g. `0.05000000`) unless the asset is `SATS`,
in which case whole satoshis are converted. Amount suffixes accept `L-BTC` as
well as `LBTC` and case-insensitive unit spellings such as `sats`.
An amount's unit must agree with its asset column: `1000 sats` with asset
`BTC`, or `0.5 L-BTC` with asset `BTC`, is rejected. Use asset `SATS` for
satoshi amounts; the importer converts them exactly to BTC (1 sat = 1,000 msat).
The same check applies to sent amounts and fees, including a fee's default unit.
Numbers may use either a dot or a
comma decimal separator (`0,05` and `3.000,00` are read the same as `0.05` and
`3000.00`), so a sheet exported from a German/Austrian-locale spreadsheet
imports correctly. Fiat columns must be in the book's currency — a EUR book
rejects a row priced in JPY; import into a matching book or drop the fiat value
and let Kassiber price the row.

### Types

The `Type` maps to a direction plus a tax `kind`. Income kinds become earn-like
receipts. The **outbound** disposals `Gift sent`/`Donation`/`Lost`/
`Stolen` are deliberately routed to the non-sale-disposal quarantine for
explicit review instead of being booked as ordinary market sales. `Gift
received` is the inbound counterpart and is booked as a plain acquisition at the
fair-market value you enter (`Fiat Value`), the same as a `Buy` without a cost.

| Group | Types | Direction |
| --- | --- | --- |
| Acquire | Buy, Deposit, Gift received | inbound |
| Dispose | Sell, Withdrawal, Spend | outbound |
| Earn | Income, Mining, Staking, Interest, Airdrop, Fork | inbound |
| Outflow (review) | Gift sent, Donation, Lost, Stolen | outbound |

A transaction that arrives from anywhere else — a Lightning invoice you were
paid, a synced deposit, a gift — has no `Type` to carry, so it stays
**unclassified** and the engine books it as a plain acquisition: cost basis
recorded, no income declared. That is the safe default, not a verdict. Classify
it yourself when it was actually earnings, or a
[customer payment](tax.md#customer-payments-and-refunds) to your business:

```bash
kassiber metadata records kind set --transaction <txid> --kind income
kassiber metadata records kind set --transaction <txid> --kind customer_payment
```

The same control is the desktop UI's **Recorded as** field on a transaction's
Tax tab. Kinds are direction-checked (an income kind only applies to an inbound
row) and the change is recorded in the transaction's edit history, where it can
be reverted.

It is stored as an *override*, next to the kind the import recorded rather than
on top of it. So re-importing never overwrites your classification, clearing it
restores exactly what the source said, and provenance the rest of Kassiber
relies on — such as the Lightning payment-hash check that pairs a self-transfer
— keeps working on a reclassified row. Tags are *not* a substitute: they are
cosmetic and the tax engine never reads them.

To record moving Bitcoin between two of your own wallets, import a `Withdrawal`
into the source wallet and a `Deposit` into the destination wallet with the same
`Tx-ID`; transfer matching pairs them into a non-taxable move.

A row with an unrecognized `Type`, no Bitcoin leg, a missing `Date`, or a
direction that contradicts its `Type` fails the whole import with a
row-numbered, actionable message — fix the file and re-import (dedup makes
re-imports safe).

## Local-AI Photo/PDF OCR Drafts

For providers that only send a PDF statement, receipt image, or paper note,
Kassiber can ask a local Ollama vision/OCR model to draft generic transaction
rows:

```bash
kassiber wallets preview-document --file receipt.png --model glm-ocr
kassiber wallets import-document --wallet WID --file receipt.png --model glm-ocr
# A long statement needs an explicit contiguous range (up to 8 pages):
kassiber wallets preview-document --file statement.pdf --pages 9-16
```

`preview-document` is read-only. It requires a local loopback AI provider
(`http://localhost:11434/v1` by default) and an installed vision/OCR model.
The reader skips models tagged `:cloud` or `-cloud` and refuses explicit
requests for them before sending any document content.
Recommended Ollama models are `glm-ocr`, `qwen3-vl:8b`,
`qwen3-vl:4b`, `llama3.2-vision:11b`, and `minicpm-v:8b`.
The desktop picker lists only configured local providers; remote providers are
never offered for document extraction. Desktop selection is capability-bound:
the native picker stages the canonical path in a short-lived daemon session and
the renderer receives only an opaque document token and display filename. Raw
paths cannot be supplied to the desktop preview endpoint.

PDFs up to eight pages are scanned completely by default. Longer PDFs are not
silently truncated: choose an explicit contiguous `--pages START-END` range or
split the statement. The preview reports the total and rendered page set, and
source regions outside that set are quarantined. Rendered page dimensions and
encoded byte totals are capped before raster data reaches the local model.

Document import (`crates/wallets/src/file_import/document/pdf.rs`) prepares
PDFs with the system `pdfinfo` and `pdftoppm` in
[isolated readers](privacy-and-security.md#isolated-document-readers).
Install Poppler and, on Linux, Bubblewrap. A failed sandbox launch prevents
PDF extraction. The calling process pipes the snapshot to each reader and
validates rendered page bytes in memory before passing them to local OCR.
Report preview and export use the separate `crates/pdf` engine. The backend
redacts generic database failures and removes a managed copy
after a source-digest mismatch; these
[privacy deviations](privacy-and-security.md) from the Python backend avoid
disclosing source values or retaining untracked sensitive evidence. The CLI
commands and the desktop's document sessions
(`ui.wallets.document_import.preview`, `ui.wallets.document_import.import`)
use the same path.

The preview returns draft rows with `ready` / `quarantined` status, per-row and
per-populated-field confidence, every financial field, evidence text, source
regions when the model provides them, and a normalized `import_record`.
Missing/low cell confidence, invalid fee/fiat numbers, currency-less prices,
and prices outside the active book currency remain quarantined. Negative fiat
values are never converted to positive values. A selected send with a fee
needs the document's statement of whether its amount includes the fee
(`--amount-includes-fee`, `amount_includes_fee`; [fees on sends](#fees-on-sends)).

The desktop selects no rows by default and displays date, direction, asset,
amount, fee, fiat currency/value/rate, counterparty, description, per-cell
confidence, and source page before the user opts rows in. The CLI
`import-document` command likewise prints the exact draft and requires an
interactive row-number selection; machine/non-interactive mode returns
`interaction_required`. `--include-quarantined` may expose confidence-only
rows for explicit review, but never makes structurally invalid rows selectable.
Imported rows copy the source image/PDF into the managed attachments tree for
every inserted or enriched transaction. The preview carries a SHA-256 digest
of the local source,
and import rejects the draft if that file changed during preview or between
review and commit. For the desktop flow, the normalized rows and source digest
remain authoritative in the daemon session; import sends only the token and
selected ready-row ids. Neither renderer-supplied drafts nor hidden import
records are trusted on the write path. Fiat-only/generic amounts and
unparseable dates stay quarantined instead of being guessed as Bitcoin
transactions. Stable source-and-row identities preserve the same transaction
identity across reordered OCR retries. A priced reimport can still count as an
update and add another evidence copy, even when the supplied price is identical.
Desktop success payloads omit source and managed-storage paths.

Off-device AI providers are hard-disabled for this path even if they are
configured for chat. URLs are also rejected: open Google Drive/Docs links in
the logged-in browser, download the PDF/image, and import the local file.

### From the assistant

A photo or PDF attached to a chat can go the same way. `ui_wallets_read_document`
reads it with the first enabled local provider (or one named), runs the model
off the daemon's main thread, and keeps the draft like the desktop preview. The
model gets each row's values, status, flags and confidence with full agent
access, counts only when restricted, and never the path, evidence text or
source regions. `ui_wallets_import_document_plan` then plans importing the
draft's **ready** rows into a file or exchange wallet or a new `custom` one,
without changing the book, and `ui_wallets_import_document_apply` imports
exactly that plan after once-only consent: it is bound to the draft's rows
(a second read of the page is a new plan, even if only a fiat value moved),
the document's SHA-256, the book's input version and the plan digest. Rows held
for review are never imported from chat; the plan says how many and points to
the desktop's OCR import. An import whose evidence copies would exceed the
storage budget is blocked in the plan, before consent is asked. The document
is kept as evidence on each imported row, and the rows, their evidence and the
import run are written together or not at all; because rolling the run back
would also delete that evidence, the rollback is done in the desktop.

## Wallet completeness and scan bounds

Kassiber cannot prove that a book holds every wallet you own, and most sources
cannot prove that one wallet's history is whole. `wallets list` and the daemon's
`ui.wallets.list` (and so the assistant) therefore state, per wallet, what kind
of source it is and the observed edges of its history. Both come from
`crates/wallets/src/completeness.rs`; they read the wallet kind, whether a
source is configured (never its descriptor, xpub, addresses or path), the last
sync time and the wallet's non-excluded transactions.

`completeness_class`:

| Class | Source | What it can miss |
| --- | --- | --- |
| `descriptor-derived` | descriptor, xpub, Silent Payments scan key, Samourai group | scripts past the gap limit; anything before a declared scan start |
| `address-list` | a fixed address list | change and unlisted addresses (incomplete by construction) |
| `lightning-node` | a connected CLN/LND node | history the node itself no longer has |
| `provider-api` | exchange API, BTCPay store | what the provider does not return |
| `exchange-export` | a custodial platform's file export | everything outside the exported file |
| `file-import` | another wallet or tool's file export | everything outside the exported file |
| `manual` | generic ledger or no source | everything not entered |
| `untracked` | no source; reviewed-custody placeholder | everything |

`scan_bounds`: `first_transaction_at` / `last_transaction_at` (dated rows only),
`undated_transactions`, `last_synced_at`, `declared_scan_start_at` /
`declared_scan_start_height` (wallet birthday or Silent Payments scan start),
`deficit_assets`, `history_before_first_transaction`, and `warnings`.
`history_before_first_transaction` is `scanned` when a synced live source
(descriptor, address list, node) covers every earlier block, `declared_start`
when the scan begins at a declared birthday or scan start, and `unknown`
otherwise — every file, export, API and manual source, and any live source that
has never synced. Warnings:

- `incomplete_by_construction` — `address-list` or `untracked`.
- `never_synced` — a live source with no successful sync.
- `history_starts_after_first_funding` — some asset's running balance goes
  negative, so the wallet spends coins its history never received; the earlier
  funding history is missing. `deficit_assets` names the assets.
- `no_transactions`, `undated_transactions`.

These are bounds, not verdicts: a `scanned` wallet can still be one of several
wallets you own that the book does not know about.

An exchange API wallet stores the outcome of every sync, CLI or desktop
(`config_json.exchange_sync`, plus `last_synced_at` on success), so a synced
`provider-api` wallet no longer reports `never_synced` after a restart. The
record keeps the sync's counts (`imported`, `updated`, `fetched`, `skipped`),
each an integer or, like Bitpanda's `skipped`, integer counts per category,
and of a failure only its error class.

These bounds feed [source coverage](desktop.md#sources-live-sync-and-file-snapshots):
how far each source reaches for a period end, whether it is live or a file
snapshot, and the one action that brings it current (`wallets coverage`,
`ui.sources.coverage`). A file source covers the rows its files held, never the
import time; a user statement such as "no activity after 2025-12-31"
(`wallets attest-coverage`) closes a coverage gap only from the source's covered
end onward and changes nothing else.

## Cross-source checks for direct files

Choosing an exchange wallet in setup or with `wallets import-*` selects
the destination. Full exchange exports still use the
[Smart Import comparison](smart-import.md#what-kassiber-decides) under
the book's write lock. Exact repeats stay out, uncertain matches wait
excluded for review, and missing transactions count. The receipt names
`already_in_book`, `held_for_review`, `unclear_swaps` and `payments_priced`
when applicable. A conflict requiring a choice between sources directs
the user to Smart Import. Evidence-only matching keeps its own rules.

A direct Blockpit or CoinTracking file uses the same
[account rule](smart-import.md#tax-tools) as a single-file Smart Import.
A represented account can therefore leave out a purchase the exchange
export did not contain. Review coverage before relying on the result.

## Whole import history

Every book records each confirmed Smart Import selection as one
action. A direct wallet file, a matched table and an approved staged
ledger import each get the same protection. An API sync, a chain scan and
a bank statement have different lifecycles. This history starts with new
imports. It cannot reconstruct previous values for older runs.

**Imports → Import history** shows the import time, counts and up to three
current source labels, filenames and date ranges. **No transaction changes**
means the import recorded only coverage or evidence. Select **Preview Undo** to see
how many transactions and connections would be removed, which transaction
values would be restored and how many saved originals would disappear.
When Smart Import or a desktop file import automatically joins two
[entries for the same wallet](chain-observers.md#one-wallet-that-arrived-twice),
the receipt names the surviving wallet. Undo reverses the join along
with the import. A standalone CLI wallet file import leaves joins to
separate journal processing.

If a duplicate supplies a price or classification to an existing
transaction, Undo restores the previous values. If a longer import
becomes the counted history and inherits those details, Undo removes
it and the earlier copy counts again with its original values.
If the journals only establish the link later, Kassiber blocks Undo to
protect the dependent transaction. The history keeps dates and counts
after a reversal.
**Roll back file** in connection details still targets only that run.
If a reviewed transaction
replaced a previously counted one, Kassiber blocks rolling back just its
file or deleting its wallet while the earlier transaction would stay
excluded. Reverse the review decision first or undo the entire import.

```sh
kassiber imports list --history
kassiber imports list --history --before 'whole:<last-id>'
kassiber imports rollback --batch 'whole:<id>'
kassiber imports rollback --batch 'whole:<id>' --confirm --plan-digest '<digest>'
```

The first rollback command previews the changes and supplies the digest.
The second rechecks them and applies all of them together. A more recent
import that changed the book must be undone first. Later repeats that
only recorded coverage go with it. The [dependency checks](smart-import.md#undo)
protect subsequent work. An older preview can become stale, so preview
again before confirming. If a later price or other edit to an imported
transaction prevents Undo, **Open transaction** shows one affected transaction.
Review its history before deciding what to keep. The preview never discards
an edit. A successful whole-import Undo keeps the book unlocked.

Removing a connection or one of its public keys clears the connection's
saved configurations from Undo. Imports that needed those values remain
in history with their dates and counts. You can no longer undo those
imports or earlier ones as a whole.

Undo records use the book's encryption setting. **An unencrypted book
stores previous values in plain text**, including private information that
an import replaced. Only encrypted books save the original file. See
[retention](privacy-and-security.md#selected-exports).

## Import runs and rolling one back

File imports normally record a run (`import_batches`), so an import that
mapped columns wrongly can be undone without deleting the connection.
Each run also records what its file held: `first_row_at` and `last_row_at`
(the first and last dated row, counting every row read, including rows the
book already had), `rows_read`, the file's `file_sha256` (streamed, up to
256 MiB, regular files only) and `file_size`. Coverage uses them for a file
source's window. Every successful file import records its run, also one that
added no rows (`rows_inserted` 0): such a run has no members, nothing to roll
back, and `imports list` does not call it rolled back. Runs recorded before
these columns have NULLs; coverage then uses only the rows those runs created.
A run's range counts only as far as the rows that import runs of the same
wallet and importer (`source_format`, its identity scheme) created still
reach; rows entered by hand, synced from an API, or created by another
importer never support it. When rollback removes transactions, it clears
`first_row_at`, `last_row_at` and `rows_read` on other runs of the same file
(`file_sha256`) in the same wallet and profile that have no remaining members.
The runs themselves, their hash and size stay. Removing an empty run leaves
other runs' ranges intact. `profiles reset` clears the ranges on every run.
Re-importing an identical file records a run with no new rows, and the desktop
says "nothing new". Exchange API syncs
record no run: the next sync re-imports any rolled-back row by its exchange ID,
so a rollback could not stick; their outcome is stored on the wallet instead.
Rows deduplicate by external ID and fingerprint, so a CSV and an API sync into
the same exchange wallet match only where both carry the same transaction ID
scheme.
An exchange import or API sync (Kraken, Coinbase, Bitpanda, Bitvavo, Bitstamp,
Bitfinex, Bitcoin.de) also matches the rows other wallets of the book hold for
the same account wherever both carry the exchange's own provider ID, so those
rows are not booked twice across wallets. Binance takes no part — its history
CSV, supplemental CSV and API fallbacks build most IDs from row content, so its
rows deduplicate only within one wallet — and content-derived rows (such as
Bitcoin.de statement rows and Coinbase API fallbacks) likewise stay per-wallet.
- A row another wallet already holds enriches the stored copy there (what the
  other source lacks, such as a price, fee or txid) instead of being stored
  again. The result counts these rows in `already_in_other_wallets`.
- New rows go to the wallet holding most of the incoming rows, instead of the
  one the import named; the import stays put while the named wallet holds at
  least as many. The result's `merged_into` then names the wallet
  (`wallet_id`, `wallet`), the one the import named (`requested_wallet`), and
  how many of the rows both already held before
  (`duplicates_left_in_requested_wallet`, copies the owner excludes there).
  The rows take the [transfer markers](#exchange-wallets-and-transfer-markers)
  of that wallet's platform, and a withdrawal the import shows cancelled
  refuses it while either wallet still books it.
- A row is the account's when the other wallet holds it under the same
  external ID, direction and asset, and that wallet is of the exchange's kind
  or the row names the exchange as counterparty. Excluded rows do not count.
  A receiving wallet holding a withdrawal's txid, a move between two accounts
  of one exchange (opposite directions), an ID that is a chain transaction
  hash (one batched transaction can pay several accounts), and an ID Kassiber
  built from the row's content where the export has none (the Coinbase API
  fallback, Bitcoin.de statement rows) are not the same row: two accounts can
  produce the same one.
- An API sync that lands in a wallet of the exchange's kind without a key also
  gives that wallet the key, making it a hybrid source; the named wallet loses
  that key only when it holds no transactions. A generic file wallet holding
  the account's rows gets the rows, not the key. `merged_into.key_moved` says
  which happened. A successful sync's outcome is recorded on the wallet that
  holds the key afterwards, so its card shows it; a failed one rolls the key
  move back and stays on the named wallet.
- Two wallets with different asset scopes are not merged: the import is
  refused (`conflict`) until their scopes match. An API sync compares the
  scope it read the rows for.

Wasabi bundle files record runs, and so does a Wasabi history the desktop
imports. Other callers of `ui.wallets.import_file` ask for a run on an inline
Wasabi bundle with `record_run: true`. Document OCR imports have no batch
rollback token.

### Checking older files

Open the connection's Imports panel or run `kassiber imports list --wallet W`.
The list and rollback preview include `import_review` for suspect runs. Its
`rows` count covers active transactions created by the run, once each.
`csv_bom` means an older reader kept a BOM on a top-level source column.
`dividend_time` means a Binance supplemental row with a dividend timestamp
was booked before Bitcoin existed. The check is local. It cannot find
discarded columns, missing raw evidence or runs that only enriched other rows.
An alert alone does not establish that the booking is wrong. In generic CSV
files this check covers IDs, dates, direction, asset, quantities, fees,
fiat values, payment hashes, refund references and raw evidence. A BOM on
a descriptive heading such as `Memo` or `Label` does not block a repeat,
even without a transaction ID. Comparison preserves the cell value.

Older books can contain transactions with no recorded import run. The same
check on active wallet rows also protects these transactions during import
and sync. Such rows have no run to undo. Compare the original with the book
and review affected rows individually before excluding any. If a repeat
import matches an excluded row with a BOM in a source heading, it keeps
the exclusion and reports it under `corrections_ignored` with field
`excluded`. Other rows continue importing. Check the original booking
before including it again.

1. Compare the original first column with the stored direction, asset, fee
   and transaction ID, or check the dividend date. If you already repeated the
   import, compare both runs. Multiple movements can share an ID.
2. Back up the book and preview the **whole** run with
   `kassiber imports rollback --batch <id>`. Review the dependent data below.
   The suspect count can be smaller than the number that would be deleted.
3. If the run can safely be undone, confirm the rollback, correct the source
   if needed and import once. Otherwise preserve the original evidence and
   review the affected transactions individually before excluding or replacing
   any. Recheck balances and journals.

While candidates are active, another file import of that format into the
same wallet stops with `conflict`, including file sync. This prevents a lost
identifier, direction or asset from creating a second booking. Listing runs
and previewing a rollback leave historical transactions unchanged.

For importers that record a run:

```bash
kassiber imports list --workspace W --profile P
kassiber imports rollback --batch <id>            # reports the plan, deletes nothing
kassiber imports rollback --batch <id> --confirm --plan-digest <plan_digest>
```

Use the `plan_digest` from the preview you reviewed. The desktop carries it
automatically from the rollback dialog on the connection's detail screen.
The daemon uses `ui.imports.list` and `ui.imports.rollback` (`dry_run` for
the plan, then `confirm: "DELETE"` with that plan's `plan_digest`).
Before deleting, the service checks the book input version, run, membership,
transactions, dependent rows, affected custody legs and other runs whose
coverage will change under the writer lock. Replacing an attachment or
changing a custody link invalidates the plan even if counts stay the same.
On `rollback_plan_stale`, review the fresh preview before confirming again.
The desktop requests a new preview automatically. The assistant requires
consent and blocks deletion of reviewed work, detachment of custody links,
loss of checkpoint evidence links and deletion of the last saved copy of
an import file.
See [onboarding with the assistant](#onboarding-an-unsupported-exchange-with-the-assistant).

What a rollback does and does not remove:

- **Only rows the run created.** An import that *enriched* an existing
  transaction (added pricing, a note, a label) touched a row that predates the
  run, so that row stays. An import that inserted nothing records a run with
  no members. Rolling it back removes the run and its evidence links.
- **Saved originals.** The preview and receipt count copies that lose their
  last reference in `import_originals_removed`. Restoring a missing file or
  changing which runs share it can invalidate the preview. Files on disk
  stay untouched.
- **Dependent deletions.** The preview and receipt report rows removed by
  `ON DELETE CASCADE` in `also_removed`, including tags, attachments,
  metadata history, pairs and custody memberships.
- **Custody links.** When present, `custody_legs_detached` counts legs losing
  their live transaction reference. The leg and historical anchor survive.
  The validator flags the anchor as retracted. Review the affected custody
  components after re-importing because the link is not restored automatically.
  Incomplete pairs disappear from live transfer lists. Use the original
  pair ID with `transfers unpair` to remove a review even after rolling back
  both sides. If other pairs in the same component have also lost a required
  transaction, review the whole component before superseding it.
- **Checkpoint evidence.** `checkpoint_attachments_detached` counts balance
  checkpoints that survive but lose a reference to a deleted attachment.
  Changing the affected links invalidates the plan even at the same count.
- **File coverage.** When present, `reimport_ranges_cleared` counts other
  runs whose date range or row count is cleared. These extra counts appear
  in the preview and receipt only when positive.
- **Wasabi coins.** Rolling back a Wasabi run also removes the coins Wasabi
  listed for that wallet, counted in `wasabi_coins_cleared`. The next read or
  import lists them again.
- **A row inserted by run A and later enriched by run B is removed when A is
  rolled back.** It would not exist without A.
- Deleting transactions invalidates the journals so reports cannot use stale numbers.

The run also stores the confirmed `column_map`, so a recurring export from the
same platform can be re-imported with the same plan.

Each created row keeps its position among the run's created rows
(`import_batch_transactions.source_position`, 1-based, in file order except for [matched subsecond fills](#matching-the-columns-of-any-table)). Journal
processing uses it to order rows that share a timestamp, such as exchange fills
in one second ([same-time order](tax.md#same-time-order)). Rows a run only
enriched keep the position of the run that created them; rows imported before
positions were recorded, and rows from sync or records-based imports, have
none and order by their content.

Deleting the whole connection (`wallets delete --cascade`, or the desktop
connection's delete action) remains the blunt option when the wallet itself was
a mistake.

## Re-importing a newer export

Choose the original wallet and the same reader for a later version of an
account statement. Leave the old rows in the file. The importer adds only
new occurrences and can fill missing details on matched transactions.
`updated_records` lists those changes and `updated` gives a nonzero count.

In an encrypted book, a complete export replaces earlier saved copies for
the same wallet, reader and column mapping. For example, importing the whole
year after January leaves one file under **Source**. Importing January again
keeps the full year. A file still needed by another wallet stays in the book.
The files on disk and the name and hash recorded for each run stay unchanged.
Smart Import's **Undo** restores the previous evidence with the transactions.

Kassiber checks the accepted transaction links and the contents of the
exports. CSV headers, account details and every occurrence of each row must
match, including unused fields. Rows can move. Both Bisq files must match.
For Bitfinex archives, every earlier report must be present. For Excel,
Kassiber checks cells in place across all sheets and preserves separate
copies when it cannot account for changes to other workbook data.
Corrections, partial overlaps and separate periods keep their own files.
If the comparison is uncertain or exceeds its limits, both copies stay.

For exchange syncs, exchange exports, Ledger Live, CoinTracking, Blockpit
and generic CSV and JSON files, a repeated quote alone leaves the transaction and
journal inputs unchanged. A change of pricing source, new evidence or a
corrected price can still be an update. Mapped ledgers, River, commercial
reconciliation and reviewed documents have separate refresh rules.

A provider ID is checked alongside direction, asset and amount. For rows
without a provider ID, Kassiber compares the original records from earlier
runs in that wallet. The importer can recognize the same precise instant
with a different UTC offset and the same quantity with extra decimal zeros
or in scientific notation, even if the rows move. For example, `0.00000010`
and `1e-7` describe the same amount. A date alone does not establish an
exact time.
A payment hash can distinguish otherwise equal payments and attach a
later price to the right one. In generic CSV and JSON files without a
transaction ID, a valid Lightning payment hash can also identify the payment
after a time correction. The wallet, asset, direction, amount and fee must
agree. The original timestamp stays in the book and the result reports the
difference in `corrections_ignored`. A changed amount or fee needs the
correction decision below. Repeated copies with the same payment hash count
once. Conflicting copies in one file require review.

Two identical payments without a reference within a file keep
two positions. A later export showing three adds one, even if it writes
`0.10` as `0.1000`. Readers that reject ambiguous rows within a single file
still require that ambiguity to be resolved.

In generic CSV and JSON files, an extra column and decimal padding can
appear together. When an ID and the original quantities still match, the
importer keeps the original fingerprint. A later price, confirmation or
privacy marker needs a clear recipient when multiple payments look alike.
A manual valuation in the book is kept
when the statement repeats its original price. A change to whether a fee
was included can be reported in `corrections_ignored`. Check the original
statement before changing the fee convention.

A generic file can supply its own `raw_json`. The amount written there is
only a hint. For older BTC payments the stored fingerprint must confirm
the original quantities before Kassiber treats a reformatted amount as a
repeat. Two inputs that merely round to the same number of millisatoshis
can be different payments. The search for missing positions after a
rollback is bounded. An inconclusive search at the limit stops the import
for review.

The importer checks all legs of a tax-platform swap including a separate
fee. Moving a referenced swap to another date or changing the venue or
price on an otherwise identical ID-less tax purchase can conflict with the
original evidence. Check the source account and review the earlier run before
replacing it. A conflict never silently changes the purchase price.

Ledger Live and Phoenix exports state a send's amount as the wallet debit,
fee included; earlier builds stored that amount with the fee on top, so every
such send counted its fee twice. Opening the book repairs every send whose
stored export row proves it ([database compatibility](database-compatibility.md#fee-inclusive-ledger-live-and-phoenix-sends))
and holds the rest (`fee_reading_needs_reimport`, which blocks reports).
Re-importing the export repairs a held send too: a matched send with the same
amount and fee that this importer stored (an import run of the format, or its
own stored export row for rows from before runs were recorded; a hash-less
Ledger Live row also under its older positional id) becomes fee-inclusive
(`amount_includes_fee`), is counted in `updated` and invalidates the
journals, so the next `journals process` books the send's principal as the
amount less the fee. Amount, fee and id stay as stored. A row another format
stored, or one an authored custody review anchors (its review committed the
old quantity), keeps its value and is reported in `corrections_ignored`
(`field` `amount_includes_fee`); revert the review first to repair it.

Two kinds of rows match nothing but look like a stored row. Kassiber does not
guess which one the export means, so the import **refuses**, writes nothing,
and names the count and the cause (`import_changed_rows`, with up to 20
example rows in `details.rows`):

- **Re-identified rows**: the same date, direction, asset, amount and fee as
  a row an earlier run of the same file format stored in this wallet, under
  another id. For example, a new export might add or drop CoinTracking's
  `Tx-ID`, Coinfinity's `Order ID` or River's reference. An ID-less row
  whose generated ID changed needs review when the complete original record
  cannot establish a repeat. Only prior runs recorded as import batches
  count. This comparison does not cover API syncs or pre-batch imports.
  Without a stable reference a change to the actual instant can be
  indistinguishable from another transaction.
- **Corrected rows**: the id, direction and asset of a stored row with
  another amount or fee, from a file or an API sync: "1 row has the id of a
  stored row with another amount or fee; first 'bitvavo:dep-btc': amount
  0.005 in the book, 0.006 in the file". Earlier builds stored such a row as
  a second transaction.

A stored row answers for at most one row of the export, and a stored row the
export matches exactly is not available to another; rows inserted by the same
import never count. So a second payment under a shared transaction id, or a
new fill of an order whose earlier fills all match, imports as before.

Run the import again with the choice:

- `--changed-rows skip`: the stored rows stay as they are and only the other
  rows are imported. The skipped copies are not stored; the answer is
  remembered for that stored row and that exact incoming row (wallet
  `changed_rows_kept`, see [database compatibility](database-compatibility.md#remembered-re-import-answers)),
  so the same export or the next API sync does not ask again and reports the
  kept values in `corrections_ignored`. A new source price, payment hash,
  kind, account or fee convention requires a fresh decision even if the
  amounts stayed the same. If the run added rows, rolling it back also
  retires its answers. A run that added no rows still records coverage,
  but has nothing to roll back. Its answers remain in effect.
- Choose `--changed-rows import` only for separate transactions. This
  answers the open differences and preserves earlier decisions to skip
  other rows. If no differences are awaiting a decision, an explicit CLI
  `--changed-rows import` can override remembered skips for this input.

Every identical copy of a row in the export gets the same answer.

For a corrected file, review the [earlier run](#import-runs-and-rolling-one-back)
before rolling it back and importing the replacement. An API sync leaves
no file run to roll back. Check the original transaction and the exchange
statement before deciding. Importing as new keeps both amounts.
`wallets sync` of a file wallet and the assistant's import have no choice to
pass and keep refusing; import the file with the choice instead. The result
of an import that met such rows has `changed_rows` (`action`, `reidentified`,
`corrected`).

The Add connection dialog and the exchange's Sync now card show the
counts and up to three examples with the date, asset, and exact amounts
or fees in the book and in the import. Privacy mode hides these examples.
Both **Keep the book's rows** (`skip`) and **Import them as new transactions**
(`import`) import the other new rows. The decision covers all the unresolved
differences counted for this wallet, including any beyond the examples.
Changing the source or target
drops the question. If the file or provider now reports different amounts,
the answer is discarded and the current differences need review, even when
their count stayed the same. A refused exchange sync also shows a short
"Sync paused" note pointing to the card. Its import summary and sync toasts name
the new rows, the rows already in the book, the updated rows and, in one line,
the values the book kept.

Values a matched row keeps where the import never overwrites them are
reported, not dropped silently: `corrections_ignored` lists each
(`transaction_id`, `external_id`, `field`, `stored`, `file`) for a fee an
exchange price lets differ, a moved date or another kind under the same id,
and the amount and fee of each corrected row the user chose to skip. Both
keys appear only when there is something to report.

## Exchange wallets and transfer markers

The automatic links between an exchange's deposits and withdrawals and the
owner's own wallets ([custody resolution](custody-resolution.md#exchange-movements-without-a-txid))
read the wallet's kind and a few facts the importer copies from the export.

### Provider wallet kind

An exchange API sync (`wallets sync-<exchange>`) stores its rows only in a
wallet of the exchange's kind. A platform file import (`import-21bitcoin`,
`import-strike`, `import-traderepublic`, `import-bitpanda`, `import-bitvavo`, `import-bitstamp`,
`import-bitfinex`,
`import-bitcoinde`, `import-river`, `import-binance-history`, and the
full-mode `import-bull`, `import-coinfinity`, `import-pocket`, `import-relai` and
`import-binance-supplemental`) never stores its rows in another platform's
wallet: a wallet of another custodial platform's kind, or a generic `custom`
wallet bound to another platform (`exchange_platform_binding`, see
[custody resolution](custody-resolution.md#platform-bindings)), is refused.
A wallet of no platform, such as an unbound `custom` import wallet, takes
the rows as it always did; the exchange-transfer links read them as that
platform's only once the owner binds the wallet to it. `import-bisq` needs a
dedicated `bisq` wallet for its escrow ledger. Both checks apply to a
`--wallet` and to a wallet that merely carries the provider's label
(`Kraken`, `21bitcoin`, ...) when no `--wallet` is given:

```text
21bitcoin rows import into a 21bitcoin wallet; '21bitcoin' is a kraken wallet
Kraken rows import into a kraken wallet; 'Import source' is a custom wallet
```

The error code is `wallet_kind_mismatch` (details `wallet`, `wallet_kind`,
`wallet_platform` — the platform the wallet belongs to, or null —
`required_kind`); the desktop shows its own copy for it. A file import checks
the kind once it has read the file's rows, so a file the importer cannot read
refuses with its own error first; an API sync checks before any request. A refused sync
records no outcome on the wallet it was refused for, which keeps its own
last sync result.

Name a wallet of the right kind, create one
(`wallets create --label <label> --kind <kind>`), or rename the other wallet
(`wallets update --wallet <wallet> --label <new label>`) so the import creates
the provider's wallet. Kassiber never changes a wallet's kind and never invents
a second wallet on its own (cross-wallet redirection only routes into an
existing eligible wallet that already holds the same account's provider-ID rows).

Rows in a generic wallet (a `custom` wallet labelled `Kraken`, say) book as
a generic import's and never link automatically until the owner binds that
wallet to its platform (`wallets update --wallet <wallet> --config
'{"exchange_platform_binding":"kraken"}'`, see
[custody resolution](custody-resolution.md#platform-bindings)). Books that
hold API-synced rows in a wallet of another kind keep them as they are. To
move rows into the provider's wallet instead, roll the file import back
(`imports rollback --batch <id> --confirm --plan-digest <plan_digest>`, see
[import runs](#import-runs-and-rolling-one-back)) or, for API-synced rows,
delete that wallet (`wallets delete --wallet <wallet> --cascade`), then import
or sync again into the provider's wallet. Notes, tags and attachments on the
removed rows go with them; export them first if they matter.

### Transfer markers

File imports add these keys to the stored raw object of a row in a wallet
whose rows the exchange-transfer links read as a platform's: a wallet of a
custodial platform or broker kind, or a generic `custom` wallet bound to one
(`exchange_platform_binding`), decided by custody's own platform registry.
Rows of other wallets get none. They state what the export says; the
custody rules decide what follows.

A row stored before its wallet took markers (imported into a generic wallet
the owner bound afterwards, or by a build before 2026-12-03, when a bound
wallet's rows got none) has no markers. Importing the same file again adds
the ones it lacks, `_kassiber_time_precision` included and together with a
destination address the row learns at the same time, unless a custody
review anchors the row; the changed row then rebuilds its links. There is no
one-time invalidation for it: until that re-import the stored rows are
unchanged, so a rebuild would book them the same way.

| Key | Set by | Meaning |
| --- | --- | --- |
| `_kassiber_time_precision: "day"` | every file import whose date has no clock (generic CSV, JSON and ledger rows imported into an exchange's wallet, a JSON integer date such as `20250115` included, River ISO dates), 21bitcoin rows without a time, Trade Republic rows at midnight sharp | The row's `occurred_at` is midnight UTC of a day the source names without a time. A clockless row whose `raw_json` is not an object cannot carry the marker and is refused. A re-import that keeps the stored `occurred_at` (reported in `corrections_ignored`) keeps the stored row's marker state, so the marker always describes the stored time. Custody's amount-and-time window covers the whole day. |
| `_kassiber_address` | Strike `Destination`, River `Destination` (withdrawals only), Bitcoin.de `BTC-Adresse` (payouts only, CSV) | The Bitcoin address the platform paid, as given. Kept only when it is an address of the book's network (mainnet when the book has no network binding), checked under the import's write lock. |
| `normalized_network: "lightning"` | Strike and River rows whose destination (or River deposit source) is a Lightning address, LNURL or invoice and that no other mark names off chain | The movement stayed off chain. |
| `normalized_network: "internal"` | Strike withdrawals to anything other than a Bitcoin address or a Lightning destination (a Strike username), without a txid | A transfer inside Strike. |

A deposit's address is not stored: the address a platform shows for a
deposit is usually its own deposit address, not the sender's.

Times without a zone are read as follows; a zone-less clock stays as given
and is not marked:

| Source | Zone of a time without an offset |
| --- | --- |
| Generic CSV, JSON and ledger | UTC |
| River | UTC (the export names no zone) |
| 21bitcoin | UTC (the export names no zone) |
| Relai, Trade Republic | UTC; their times name it (`Z`) |
| Strike | UTC (`Date & Time (UTC)`; month first in the Activity export) |
| CoinTracking, Blockpit | UTC (`Date (UTC)`) |
| Bitcoin.de CSV | Europe/Berlin; a time the clock change skips or repeats is refused |
| Bitvavo CSV | Europe/Amsterdam or UTC as the export states |
| Bisq | explicit `--timezone`, otherwise the matching trades’ zone or the system zone |

Rows imported before these markers do not gain them from a plain
re-import: a re-import rewrites a stored row's raw object only when it
updates the row for another reason (a better price, a learned txid), and
then with the new markers. Bitcoin.de payouts stored by the API sync keep
the API's evidence, which names no address, also when the CSV is imported
later. Roll the import back and import the file again to give existing rows
the markers.

## Onboarding an unsupported exchange with the assistant

For an exchange, broker, or platform with no predefined importer, the assistant
can work out the column plan from the file and hand it to the deterministic
importer. Attach the export to a chat and say what it is:

```bash
kassiber chat --file export.csv --file-context "2024 export from exchange XYZ, custodial account"
```

Repeat `--file` to attach several files (up to eight); the nth
`--file-context` describes the nth file, and the assistant names them
`file-1`, `file-2`, ... when it calls a tool.

In the desktop Assistant, use **+**, drop the file on the assistant or
paste it. With only tables attached you can press **Send** without typing.

For a table-only check, an `ai.chat` client must set both `tools_enabled`
and `analyze_tables` to `true`. Tools are disabled by default.
Kassiber checks the new tables locally and asks the selected model
to explain the result. This turn can only run `ui.wallets.analyze_file`. It can test a
`column_map` or a `type_map`. It cannot import rows. Check the original row
numbers in `row_issues`, counting the header and blank rows. At most 25
issues are listed per table. `issues_truncated` indicates more issues.
The preview sample size is separate from the number of rows checked.
When issues exist, `rows_parsed_without_fee_question` and
`rows_needing_fee_answer` count all parsed rows in the table, even when
the issue list is cut short. The plan still needs to check the destination
and any existing entries. A bare table check withholds sample cells and
filenames in every mode.

**Request the import when ready.** `ui.wallets.import_attachment.plan` runs
the Rust generic-ledger importer in a savepoint and rolls it back. It reports
the target wallet, the rows to import and the rows already present, the date
range, per-asset totals in msat, rows of the wallet already in that date range,
transaction ids also present in other wallets, the wallet's
[scan bounds](#wallet-completeness-and-scan-bounds) after the import, warnings
and blockers. For an explicit map, check `unused_column_numbers` in the
analysis and the ready plan. These are one-based column positions.

In chat the daemon keeps the arguments, plan digest, file SHA-256 and book
input version. The model receives `apply_with` containing a single-use
`plan_ref`. It can pass only that reference to
`ui.wallets.import_attachment.apply` in a later round of this answer.
Direct calls still require the original request and all three binding
values. The importer rechecks them before committing. The receipt includes
the target wallet's actual `wallet_transaction_count`.

Approval shows the plan Kassiber recomputed locally. Auto and Full access
can approve a simple additive import automatically. Auto asks for review
for an explicit map, selected sheet or row range, fee convention,
transfers-only choice, treatment of non-entry rows or repricing of existing
rows. Full access skips these prompts. Review the selected columns, units, omitted positions and totals
against the file. A successful dry run cannot establish what a column means.

The target is an existing wallet whose
[completeness class](#wallet-completeness-and-scan-bounds) is `exchange-export`,
`file-import` or `manual`, or a new `custom` wallet the apply creates. Chain,
node and API wallets are refused (`target_not_file_wallet`): their history comes
from their own source. The assistant never creates descriptor, xpub, address,
Silent Payments, node or API connections; `ui.wallets.request_input` returns a
typed handoff that the desktop shows as a button opening its own setup dialog.

A plan is blocked, and the apply refuses it, when the columns are not
recognized, a row would be rejected, the selected header is a preamble, the amount
unit is unstated and implausible as BTC (`amount_units_unconfirmed`; the unit
is set in the desktop or CLI import), no Type or direction column exists and
the user has not confirmed the file is transfers only
(`transfers_only_confirmed`), sends carry a fee and the user has not said
whether their amounts include it (`fee_convention_unconfirmed`, answered with
`amount_includes_fee`, which the plan, its digest and the approval show), the
explicit column map leaves out the file's fee column (`fee_column_unmapped`),
an amount could lose its unit (`asset_column_unmapped`), non-entry rows
need a decision (`non_entry_rows_undecided`),
or no row is new (an import with no new row leaves no run to roll back). An
apply checks the book's input version again under the write reservation. Re-pricing rows the wallet already holds is
reported as `updates_existing_rows_not_rolled_back`. Errors are
`attachment_changed`, `import_plan_stale` and `import_plan_blocked`.

Each applied import is an ordinary import run. The assistant can list runs
(`ui.imports.list`), plan a rollback (`ui.imports.rollback.plan`) and, with
consent, apply it (`ui.imports.rollback`, bound to the rollback plan's digest
and the input version). If a rollback would delete reviewed work
(`rollback_removes_reviewed_work`), detach custody links
(`rollback_detaches_custody_legs`), detach checkpoint evidence
(`rollback_detaches_checkpoint_attachments`) or delete a last saved copy
(`rollback_removes_import_originals`), the assistant cannot apply it.
Review the plan in the connection's Import-runs panel.
Resolving the resulting quarantine, filling
pricing gaps, and spotting holes in the history are the assistant's existing
tools (`ui.journals.quarantine`, `ui.rates.coverage`, `ui.report.blockers`,
`ui.custody.gaps.list`); this path only gets the records in.

**What the provider sees** depends on [sharing](ai.md#sharing-in-desktop-chat)
and [agent access](ai.md#agent-access). The normalizer reads dates, assets
and amounts from the original file. Chat cannot supply asset hints. Review
each proposed `type_map` as it can change the tax treatment of a row.

- **Full sharing with full agent access** can send filenames, column names,
  dates, amounts and example rows to the provider.
- **Private** sends counts, row numbers, issue codes, omitted positions and
  other limited summaries. For unfamiliar columns, a model-requested check
  can ask to share just the proposed names. The preview excludes the file
  name and samples. Declining keeps the names local. Private still sends
  your messages and can ask separately about other details.
- **Restricted agent access** limits the available data even when a client
  requests Full. The analysis withholds cell values, file name and raw error
  text. A restricted import plan withholds dates and amounts.
  Import history and rollback previews omit numeric edits and the type and
  status maps keyed by cell text.

An apparent title or a header containing a likely amount, date, hash, IBAN
or email prevents the column-only preview. Even plain words may identify
someone. Check the whole list before sharing it.

The file reaches the daemon as an opaque staging grant minted by the native file
picker, never as a path: the assistant cannot point a tool at another file, and
no analysis, import or rollback tool takes a file argument. Results never carry
the local path. Importing reads only the local file and makes no network
request. Grants are scoped to the workspace/profile that
staged them and expire on the daemon's staging TTL; a new chat drops the grant.

CSV/TSV/XLSX go through the generic ledger importer as above. A PDF or photo is
reported as routing to the loopback-only OCR path instead, since extracting
those genuinely requires a model to read values — which is why that path is
hard-local and quarantines by confidence.

`analyze-file` is also the CLI-only path: an external coding agent that already
has the file can run `kassiber wallets analyze-file` and
`import-ledger --column-map` directly, with no AI provider configured in
Kassiber at all.

## Privacy-hop evidence

Privacy-aware importers may mark a transaction with the typed
`privacy_boundary` field. Supported values are `coinjoin`, `payjoin`,
`payment_in_coinjoin`, and `sweep`. Generic imports also accept source spellings
such as `privacy_hop`, `privacyHop`, `privacyBoundary`, and
`islikelycoinjoin=true`; the import boundary normalizes those spellings into the
stored `privacy_boundary` column so tax and source-funds logic do not depend on
ad hoc `raw_json` parsing.

Kassiber treats this marker as evidence of an opaque privacy boundary, not as
proof of exact upstream ownership, round membership, participant mapping, or fee
allocation. Journal normalization therefore emits `privacy_hop_unresolved` until
explicit user-owned provenance, reviewed links, or protocol-specific same-owner
recovery evidence resolves the boundary. Source-of-funds reports surface the
same marker as a warning instead of walking through unrelated participant inputs
or suggesting automatic same-transaction-id self-transfer links across it.

## Samourai Wallet and Whirlpool

`wallets import-samourai` is a local watch-only importer for historical
Samourai Wallet activity. Kassiber accepts explicit public descriptors and
account xpub-family keys for the relevant Samourai/Whirlpool accounts, then
persists the redacted wallet configuration needed for ordinary descriptor sync.
It does not accept encrypted backups, recovery words, BIP39 passphrases, private
keys, or other secret-bearing wallet material. It does not connect to a
Whirlpool coordinator, does not run an active mixing client, does not create or
broadcast transactions, and does not expose descriptors, xpubs, PayNym secrets,
backend URLs/tokens, or raw source-set files through daemon results, AI tools,
diagnostics, docs, or tests.

Source findings that shape the import:

- Drongo's `StandardAccount` defines Whirlpool accounts as native segwit
  account roots: Badbank `2147483644'`, Premix `2147483645'`, and Postmix
  `2147483646'`; Postmix uses a minimum lookahead twice the normal default.
- Samourai's Whirlpool docs define Deposit, Premix, and Postmix as segregated
  address spaces in the same wallet. Deposit contains
  unmixed bech32 UTXOs; Premix contains UTXOs prepared by Tx0 and pending their
  first cycle; Postmix contains UTXOs that completed at least one cycle and may
  remix for free.
- Whirlpool pool docs describe Tx0 as splitting Deposit inputs into equal-sized
  Premix outputs, a flat coordinator-fee output, and toxic change. Toxic change
  belongs in Badbank / Do Not Spend review, not in the Postmix privacy set.
- Historical Sparrow Whirlpool UI treated Postmix UTXOs without stored mix data
  as at least one mix and showed exact stored mix counts when available. Kassiber
  mirrors that distinction with `minimum_mix_count=1` and separate confidence
  metadata instead of claiming exact sat lineage.
- BIP47 / PayNym roots (`m/47'/coin_type'/identity'`) are not ordinary unilateral
  receive descriptors. Kassiber records the recognized recovery root as a
  privacy limitation and only scans BIP47-derived activity when the user supplies
  explicit descriptors or already-imported transactions that prove the addresses.

Samourai source roots are interpreted as follows. Mainnet uses coin type `0'`;
testnet3, testnet4, signet, and regtest use coin type `1'`. The descriptor sync branches
remain normal receive/change branches (`/0/*` and `/1/*`) under each account
root.

| Section | Mainnet root | Scripts |
|---|---:|---|
| Deposit | `m/44'/0'/0'`, `m/49'/0'/0'`, `m/84'/0'/0'` | P2PKH, P2SH-P2WPKH, P2WPKH |
| Deposit PayNym | `m/47'/0'/0'` | Recognized, not scanned without explicit descriptors |
| Badbank / Toxic Change | `m/84'/0'/2147483644'` | P2WPKH |
| Premix | `m/84'/0'/2147483645'` | P2WPKH |
| Postmix | `m/84'/0'/2147483646'` | P2WPKH |
| Ricochet | `m/44'/0'/2147483647'`, `m/49'/0'/2147483647'`, `m/84'/0'/2147483647'` | P2PKH, P2SH-P2WPKH, P2WPKH |

The importer creates one logical Samourai group and child wallet sources for the
scannable sections. Child sources carry safe `samourai` metadata in their
wallet config and in UTXO provenance: section, script type, root path, pool role,
privacy boundary, minimum mix count, exact mix-count confidence when known, and
safe warning state. Descriptor and xpub material remain behind the existing
wallet redaction boundary and can only be revealed through the explicit
`wallets reveal-descriptor` owner command.
That command returns structured fields (`wallet_material`, `descriptor`,
`change_descriptor`, and any related local-only material). For
checksum-sensitive imports into another wallet, copy only the raw descriptor
material: the descriptor string itself, or the receive descriptor followed by
the change descriptor on the next line when both branches are stored. Do not
paste the `field:` label, table output, or JSON envelope. Kassiber preserves the
stored descriptor text for reveal. Descriptor checksums are ignored only while
parsing/deriving addresses internally.
Use `kassiber wallets reveal-descriptor --material-only --wallet <name>` for a
pasteable CLI payload with no labels or envelope.
The desktop Add Connection flow asks for the four primary public account inputs
directly: Deposit, Badbank / Toxic Change, Premix, and Postmix descriptors or
account xpub-family keys. Internally those fields are converted into the same
source-set structure accepted by the CLI and daemon.
Explicit descriptor source-set imports validate a plan covering both Samourai
branches for each scanned section: branch `0` receive and branch `1` change.
Provide a separate `change_descriptor` or a descriptor expression that expands
to both branches. The importer also accepts ranged receive-only descriptors,
as the Python reference did, when the shared parser synthesizes a
change branch; that synthesized branch is not added to the stored source
configuration. Fixed single-branch sources are rejected. This reference quirk
is pinned by the [Rust Samourai checkpoint](rust-shell.md#samourai-core-and-cli-ingestion-r5-continuation)
and its offline reproduction.

Accounting behavior is intentionally conservative:

- Tx0, premix, first mix, and remix rows across the same Samourai group are
  internal same-asset privacy movement. They are not modeled as taxable disposals
  merely because public CoinJoin transactions contain unrelated participant
  inputs and outputs.
- Coordinator and miner fees remain visible on the imported/synced transaction
  rows and, when priced, through fee-only privacy events. Multi-output Tx0 rows
  are not collapsed into a fake one-to-one transfer because premix and toxic
  change are separate local destinations.
- Safe Whirlpool provenance (`pool_denomination_sat`, `target_mix_count`,
  `mix_count`, confidence, and round txids) may be carried in wallet metadata or
  UTXO `raw_json`. Kassiber drops participant graph fields and does not infer
  exact fee allocation across unrelated CoinJoin participants.
- External spends from Deposit, Postmix, Ricochet, or Badbank remain normal
  reportable rows. Toxic-change spends keep Badbank warning metadata.
- Postmix rows with no stored Whirlpool metadata are represented as "at least
  one mix" with low confidence, not as an exact round count.
- Missing prices, malformed same-asset movement, unsupported paths, or ambiguous
  privacy transitions quarantine/report blockers with actionable hints instead
  of zero-basis treatment.
- Source-of-funds reports may use `coinjoin` / `payjoin` reviewed links as
  privacy boundaries. They must not traverse, disclose, or use unrelated
  participant inputs as proof of funds.

Example CLI flows:

```bash
kassiber wallets import-samourai \
  --label "Samourai Watch-Only" \
  --source-set-file /path/to/samourai-public-sources.json \
  --backend mempool \
  --gap-limit 80
```

After import, run wallet sync, review any warnings or source-funds privacy
boundaries, sync/rebuild rates when pricing is missing, then run
`journals process` before trusting reports.

## BTCPay

Import directly into an existing wallet:

```bash
kassiber wallets import-btcpay \
  --wallet btcpay \
  --file /path/to/btcpay-transactions.csv \
  --input-format csv
```

Behavior:

- transaction rows become Kassiber transactions
- imported rows keep conservative transport kinds (`deposit` / `withdrawal`) and do not become `income` automatically
- `Comment` becomes the transaction note if the note is empty
- `Labels` become Kassiber tags

For a live BTCPay connection, follow the setup guide in
[BTCPay Server](backends.md#btcpay-server-greenfield-api): create a read-only
(or wallet-history) key with `btcpay key-url`, inspect it with `btcpay
inspect`, and apply the per-store plan with `btcpay setup`. The desktop Add
Connection flow runs the same plan. The older single-store commands remain:

```bash
kassiber wallets create \
  --label btcpay-shop \
  --kind custom \
  --backend btcpay-prod \
  --store-id <store-id>

kassiber wallets sync-btcpay \
  --wallet btcpay-shop \
  --backend btcpay-prod \
  --store-id <store-id>
```

`--token-stdin` keeps the Greenfield API key out of shell history and the
process listing. Use `--token-fd <FD>` instead when stdin is already in use.
The argv form `--token <value>` still works for legacy scripts but warns.

The API-backed wallet path reuses the same BTCPay normalization and metadata
rules as the file import, but only imports confirmed rows from the remote wallet
history and records their confirmation timestamp for later rate lookup. Wallet
syncs refresh the store's invoice and payout provenance first, so a send that
completed payouts explain books its miner fee separately. A BTCPay payment
ledger (`btcpay setup --route STORE:BTC-LN=payment_ledger`) books Lightning and
bitcoin plugin payments from the same provenance instead of wallet history; see
[payment ledgers](backends.md#payment-ledgers). A Bark store (`BTC-ARK`,
plugin 0.10 or later) imports its whole Bark wallet through the same path with
Bark's own booking rules (`btcpay setup`, or `wallets create --kind custom
--backend <name> --store-id <store> --payment-method-id BTC-ARK --network
<network>`: no Bark field names the network, so the command needs it): receive fees and refresh/board fees become fee rows,
send fees are split out, and a `BTC-ARK` ledger switches to it on the next sync
without booking a payment twice; see [Bark wallets](backends.md#bark-wallets-btc-ark).

BTCPay's wallet history states only the net amount that left the wallet. A
send no payout explains keeps its fee inside the amount (fee 0). When
another wallet of the book names a send's transaction (an own wallet's
receipt, an exchange deposit) and the observed graph does not prove it as a
move (`btcpay_txid_exact`), journals hold it as `btcpay_send_unproven` rather than
book a disposal ([BTCPay on-chain wallet history](custody-resolution.md#btcpay-on-chain-wallet-history)).
The sync stamps the rows it writes with a provenance marker a file import
cannot carry; the first sync with a build that stamps reads the wallet's
whole history once so earlier rows take it too (its outcome reports
`provenance_reread: true`).

Merchant provenance is a separate path so invoice/payment facts do not duplicate
wallet balances:

```bash
kassiber btcpay provenance sync --all
kassiber btcpay provenance sync \
  --backend btcpay-prod \
  --store-id <store-id>

kassiber btcpay provenance list --record-type payout
kassiber btcpay provenance suggest
kassiber btcpay provenance links --state suggested
kassiber btcpay provenance review \
  --link <link-id> \
  --state reviewed \
  --commercial-kind income
```

`btcpay provenance sync` stores stable invoice/payment ids, raw BTCPay payload
snapshots, transaction ids/payment hashes when present, and exact fiat facts
from the invoice/payment record. It also normalizes safe invoice metadata for
the desktop transaction detail view: payment-request ids and titles, order ids,
order URLs, and origin hints such as BTCPay POS, Crowdfund, plugin apps,
WooCommerce/Shopify orders, and external orders. Refunds and payouts are stored
as `payout` records with their payout proof txid or Lightning payment hash; they
are suggested only against outbound transactions and review as `refund`,
`expense`, `transfer`, or `none` with `btcpay_payout` pricing. Raw BTCPay
invoice JSON remains backend provenance and is not exposed to the desktop
detail panel. `suggest` creates deterministic review items from
txid/payment-hash matches, payment-ledger rows, and document/invoice
references. Review applies the commercial kind (`income` records a
[`customer_payment`](tax.md#customer-payments-and-refunds)) and can
apply reviewed pricing. Several payouts proven by one send are reviewed
together and priced at their combined value.

#### BTCPay receipt pricing

A successful live wallet sync can import a settled BTC payment's explicit
rate in the book currency (`btcpay_payment_rate`). The receipt must be
confirmed and match uniquely by its payment key or observed on-chain
transaction ID and exact quantity. This includes payments into Bark,
payment ledgers and mapped on-chain wallets. Split payments use each
payment's BTC amount times its quote. The full invoice total cannot price
multiple receipts. A computed rate from a total alone, a file import or a
suggested link does not qualify. Unpriced receipts keep the usual market
rate fallback, including when a quote exceeds the supported valuation
range. Explicit review reports that validation error. Transaction details
show the applied price source separately from the payment quote. A payment
removed from its settled invoice remains visible as evidence and loses
its current quote. Verified quotes use the active language and are hidden
when amounts are hidden.

A [Numo](backends.md#cashu-ecash) sale of items names its rate in the basket
Numo attaches to the invoice (`posData.bitcoinPrice`, in the basket's
currency), because the invoice itself is in sats (owner, 2026-12-23). That
rate counts as the payment's quote and is stored with it as `rateSource`
`numo_basket`; a tip is priced at it too. It is used only when the invoice is
in sats, names no order, and asks for at least the basket's sats. The store's
API key writes the basket: BTCPay's public Point of Sale and pay button do
not pass one on. Receipts already in the book keep their price: a sync skips
invoice pages that did not change.

User-entered prices and applied commercial reviews take precedence.
Wallet sync checks for competing claims across stores before applying a
quote. It updates corrected quotes and removes automatic prices that no
longer qualify, including on excluded receipts. During an active custody
review, sync can keep a valid automatic price or retire a stale one but
cannot apply a new price to that receipt. If a mapped store is
unavailable, Kassiber checks its existing prices against the other stores'
claims. A failed store refresh can retain a valid price from cached evidence
but cannot set a new one. A successful incremental refresh can use
previously verified payments on unchanged pages.

A store-only refresh checks existing automatic prices when it saves
invoices. If a quote changes, disappears or conflicts with another store's
payment, Kassiber clears the affected automatic price and marks the journals
for rebuilding in the same database transaction. Sync the receiving wallet
to apply an eligible replacement quote, then process the journals.

Rejecting a payment link removes the corresponding automatic price.
Detaching a store mapping rechecks its prices against the remaining routes,
even if another API key refreshed the invoice. Reopening a review restores
an earlier automatic quote only if the wallet mapping, payment evidence
and valuation still agree.

Invoice pricing leaves the receipt's classification unchanged. Review it
to establish income. A verified [Bark sweep](backends.md#bark-wallets-btc-ark)
carries the original basis through the transfer. Its spot rate is separate
from the price of the original acquisition.

External evidence uses the same managed attachment store as transaction
attachments:

```bash
kassiber documents create \
  --type invoice \
  --label "Invoice 2026-001" \
  --external-ref inv-1 \
  --fiat-currency EUR \
  --fiat-value 500.00

kassiber documents attach \
  --document <document-id> \
  --file /path/to/invoice.pdf
```

Reviewed rows can be exported for accountants without exposing unrelated wallet
history:

```bash
kassiber reports commercial-subledger
kassiber reports export-commercial-subledger-csv --file commercial-subledger.csv
```

To wire BTCPay as enrichment-only metadata on a wallet whose balance is already tracked through descriptor or file sync, use `wallets attach-btcpay`:

```bash
kassiber wallets attach-btcpay \
  --wallet settlement-wallet \
  --backend btcpay-prod \
  --store-id <store-id> \
  --payment-method-id BTC-CHAIN
```

The next `wallets sync` keeps the descriptor/file source as the authoritative balance, then walks the stored BTCPay route and applies comments/labels to matching transactions. Repeated `attach-btcpay` invocations dedupe identical routes and append new (store, payment method) pairs.

A Lightning method (`--payment-method-id BTC-LN` or `BTC-LNURL`) takes an LND, Core Lightning, NWC or Phoenix wallet instead: the store's Lightning settles there. Kassiber records the link in the wallet's `btcpay_lightning` config, keeps the store's invoices as records (a later provenance sync suggests links to the wallet's payments where exactly one transaction matches, for review), and lists the wallet under the store. It refuses while a payment ledger books the same store's Lightning, which would count those payments twice.

Current BTCPay modeling:

- use one Kassiber wallet per real underlying wallet / store-backed balance source
- multiple BTCPay stores are fine when they point at different underlying wallets
- if multiple stores point at the same underlying wallet balance, keep them on one Kassiber wallet or holdings will be duplicated
- if the real settlement wallets are already configured, map BTCPay payment methods onto those wallets instead of creating duplicate BTCPay-backed wallets
- the API-backed path is still confirmed-only and is not full invoice/payment provenance yet

You can also create a wallet whose source file is a BTCPay export:

```bash
kassiber wallets create \
  --label btcpay \
  --kind address \
  --address bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq \
  --source-file /path/to/btcpay-transactions.csv \
  --source-format btcpay_csv
```

## Wasabi Wallet

Kassiber accepts a sanitized Wasabi JSON bundle as watch-only accounting
evidence. The bundle can contain `gethistory`,
`listcoins`/`listunspentcoins`, `getwalletinfo`, `listkeys`,
`listpaymentsincoinjoin`, and optional `wallet_json` metadata. Kassiber does
not control the wallet, does not persist raw `wallet.json`, and does not expose
seeds, encrypted secrets, chain code, xpub/extpub/public keys, full key paths,
backend URLs, or raw wallet blobs through UI, AI, diagnostics, or public report
surfaces.

The desktop's **Connect to Wasabi** reads the Wasabi running on the same
computer. Opening the dialog does nothing. **Find Wasabi** opens `Config.json`
and `network` in Wasabi's data folder (`~/.walletwasabi/client`, on Windows
`%APPDATA%\WalletWasabi\Client`), takes the RPC address and login from there,
and asks for `getstatus` and `listwallets`. Pressing a wallet name asks for
that wallet's `gethistory` and `listcoins`, and for no other wallet. Kassiber
shows the number of transactions, the period and the CoinJoins before anything
is imported.

- Only plain HTTP addresses on this computer are used, and only mainnet.
- The login is used for the requests of that press. It is neither saved nor
  shown nor part of any reply.
- Wallet files are not opened, and `listkeys` and `loadwallet` are not called:
  the user opens the wallet in Wasabi.
- The public keys of the wallet's accounts are read only when the user ticks
  **Also take over this wallet's public keys**, and only after the history is
  in. The daemon then asks for `getwalletinfo`, takes the SegWit and Taproot
  account keys from it and stores them as sources of that wallet
  ([several keys in one wallet](chain-observers.md#several-keys-in-one-wallet)).
  They never reach the app, a log or a reply. A failure leaves the history as
  it is. Nothing is synced by this; a later refresh shows the wallet's
  addresses to the server set in Kassiber, and the dialog says so.
- Kassiber does not switch Wasabi's RPC server on. When it is off, the dialog
  shows the setting and the user changes it.
- Kassiber recognises a wallet that is already in the book, and asks nothing.
  Transactions are stored per wallet, so a second wallet with the same history
  would count its coins twice. A transaction agrees when its ID, direction and
  amount do; the other side of a payment between two own wallets does not. It
  is the same wallet when both list one coin, or when at least two
  transactions agree, one of them a spend, and they are half of the shorter
  history. Receipts alone prove nothing: a payout can pay two wallets. One
  filled from files gets what is missing. One with keys gets labels and CoinJoin
  marks; if it lacks a key, the import says so. One that watches single
  addresses or has another live source needs no import, and the dialog says so. Otherwise a new wallet is made.
- The coin list is left out when Wasabi did not return it or is still loading
  blocks, so the stored coins stay as they are.
- The import records a run. Undoing it from the connection's Imports panel
  removes the transactions it added and the wallet's Wasabi coins. Labels and
  tags on transactions that were already there stay.

The daemon requests are described under
[Wasabi on this computer](daemon.md#wasabi-on-this-computer).

Under **Manual**, the flow asks for the real Wasabi RPC outputs instead:
paste `gethistory` JSON, optionally paste `listcoins` / `listunspentcoins` and
`getwalletinfo`, and use the advanced additional-sections box for `listkeys`,
`listpaymentsincoinjoin`, or `wallet_json`. The UI converts those pasted
responses into the same sanitized bundle shape internally. A prebuilt local
bundle file is still accepted for advanced/import-script workflows.
A file may also contain a bare history list or a successful RPC `result`
with nonempty Wasabi history rows (`tx`, `datetime`, `amount`). For an empty
history use `{"gethistory":[]}`. Smart Import plans a file with native history
rows, into the wallet that already has its transactions if there is one.
Native Wallet.json backups and RPC errors are refused. A failed optional
`getwalletinfo` alongside usable history sets `wasabi_wallet_info_unavailable`
in the result. A bundle needs at least one recognized section. Omit
unavailable sections. Each list must contain only objects, and `wallet_json`
must be an object. A missing coin list leaves the inventory unchanged.
A `null` list, malformed entry or conflicting aliases for a coin list
abort the import. An explicit empty list such as `{"listcoins":[]}`
reports no remaining coins. Wasabi coin lists require Bitcoin mainnet.
For ownership checks the stored coins matching the refresh time must also
match the number of distinct outputs in that import, including spent inputs.
If overlapping imports leave that set ambiguous, reimport the complete coin
list and rebuild the journals.

An addressless duplicate cannot erase a previously supplied address.
Conflicting addresses or spending transactions abort the import, as do
different amounts when any record for that output has an address. For
display-only duplicates with no addresses, the last amount wins.
A change to a file wallet's coins can also make another wallet's
ownership ambiguous. In that case Kassiber marks the book's journals stale
even when the file wallet has no watch keys and the import adds no transactions.

Wasabi RPC is off by default. Its default endpoint is `127.0.0.1:37128`.
[Wasabi 2.8.2 and later](https://github.com/WalletWasabi/WalletWasabi/blob/v2.8.2/WalletWasabi/Rpc/JsonRpcServer.cs)
require Basic Auth with `JsonRpcUser` and `JsonRpcPassword`. Older versions
may allow anonymous access. Keep credentials out of pasted data and shell
history. Kassiber makes no RPC request when importing these exports.

Import directly:

```bash
kassiber wallets import-wasabi \
  --wallet wasabi \
  --file /path/to/wasabi-sanitized-bundle.json
```

Behavior:

- `gethistory` rows become wallet transactions using Wasabi's signed net wallet
  effect, timestamp/block height, label, txid, and `islikelycoinjoin` evidence
- Wasabi 2.8 `datetime` accepts a JSON integer in Unix seconds or ISO text.
  When `datetime` is missing, zero or false, a valid `date` or `time` can
  supply the event date. The fallback supplies no confirmation time.
  For example, `1576568069` becomes `2019-12-17T07:34:29Z`. The time also
  supplies `confirmed_at` for a positive block height, excluding the mempool
  and unknown height markers (`Mempool`, `Unknown`, 2147483646 and 2147483647).
  A pending Wasabi snapshot cannot replace a mined Wasabi transaction's
  height or CoinJoin status. When a matching confirmed CSV row first gains
  Wasabi CoinJoin evidence, it keeps its confirmation and receives the
  CoinJoin tags and review flag. Choosing to keep the stored fee or amount
  also keeps a positive CoinJoin hint for that transaction ID. Skipping a
  correction preserves notes, existing review flags and the stored confirmation
  time. If the stored row was already confirmed, the Wasabi tag from a
  confirmed match prevents an older pending export from reopening it.
  Without a stored confirmation time, a pending CoinJoin hint can still
  trigger review. Completed reviews stay completed. Fractional block heights
  are rejected in both history and coin lists. Each pasted RPC response may
  start with a BOM.
- JSON numeric amounts must be integer tokens in satoshis. Decimal or exponent
  tokens, including `1.0` and `1e0`, are refused rather than guessed to be BTC or sats. Legacy
  decimal strings explicitly retain BTC units, while integer strings are sats.
- In a wallet that syncs from its own backend (`descriptor`, `xpub`,
  `address`, `samourai`, `silent-payment`), a bundle adds labels, tags and
  missing transactions. That wallet keeps its own coins and balance source.
- `listcoins` / `listunspentcoins` refresh the durable Coins/UTXO inventory,
  including amount, confirmations, address label, safe receive/change branch
  and index, anonymity score, spent-by txid, CoinJoin exclusion, key state, and
  sanitized anonymity history when present
- `getwalletinfo`, `listkeys`, and `wallet_json` only enrich safe wallet
  metadata such as anonymity-score target, AutoCoinJoin/RedCoinIsolation,
  watch-only/hardware flags, gap limit, account-path hints, and key-state
  counts
- CoinJoin and PayJoin evidence is treated as a reviewed privacy boundary:
  Kassiber preserves tx-level flags and coin-level anonymity evidence, but does
  not fabricate round ids, participant mappings, upstream ownership, or exact
  foreign-input fees
- Journal/report readiness marks ambiguous CoinJoin, payment-in-CoinJoin,
  PayJoin, or sweep evidence as `privacy_hop_unresolved` until the user adds
  explicit user-owned provenance

A bundle alone cannot prove which inputs and outputs you own. With
`listcoins` (including spent coins and their `spentBy` fields), Kassiber can
[check the wallet's own legs offline](custody-resolution.md#wasabi-wallet-legs).
Add the wallet's public keys to the same wallet
([several keys](chain-observers.md#several-keys-in-one-wallet)). Wasabi has two,
SegWit and Taproot:

```bash
kassiber wallets add-key --wallet wasabi --script-type p2wpkh --descriptor-file segwit-xpub.txt
kassiber wallets add-key --wallet wasabi --script-type p2tr --descriptor-file taproot-xpub.txt
kassiber journals process
```

For a separate chain observation, configure and sync the wallet's backend.

```bash
kassiber wallets update --wallet wasabi --backend my-server
kassiber wallets sync --wallet wasabi
```

You can also create a wallet whose source file is a Wasabi bundle:

```bash
kassiber wallets create \
  --label wasabi \
  --kind wasabi \
  --source-file /path/to/wasabi-sanitized-bundle.json \
  --source-format wasabi_bundle

kassiber wallets sync --wallet wasabi
```

## Phoenix

Import directly:

```bash
kassiber wallets import-phoenix \
  --wallet phoenix \
  --file /path/to/phoenix-export.csv
```

Behavior:

- signed `amount_msat` drives direction
- `mining_fee_sat * 1000 + service_fee_msat` becomes the Kassiber fee
- a payment out keeps Phoenix's amount, what left the wallet with its fees,
  and is stored fee-inclusive (`amount_includes_fee`): its principal is the
  amount less those fees. That covers `lightning_sent` (routing fee),
  `swap_out` and `channel_close` (mining fee), `legacy_swap_out` (swap-out
  fee) and `fee_bumping` and `liquidity_purchase` (fees only, principal
  zero). A payment out whose fees exceed its amount, a negative fee field,
  and a fee bump or liquidity purchase whose amount is not exactly its fees
  are refused
- a payment in (`lightning_received`, `swap_in`, `legacy_swap_in`,
  `legacy_pay_to_open`) is what arrived after its fees; the fees are kept as
  the row's fee but never leave the wallet a second time
- `fee_credit_msat` stays in `raw_json` only: fee credit Phoenix received is
  part of the received amount, and credit a liquidity purchase spends is part
  of that purchase's fees
- Phoenix does not export the routing fee of a `legacy_swap_out` or the
  service fee of a splice-out that also bought liquidity; when present, they
  stay in the principal
- `amount_fiat` becomes `fiat_value`
- `fiat_rate` is derived from value divided by amount
- `description` becomes the note if the note is empty
- Phoenix payment `type` becomes a Kassiber tag
- a Lightning payment's 64-character `payment_hash` is kept; a payment to or
  from a platform row naming the same hash (a Strike or River Lightning
  withdrawal or deposit) links as an own-account transfer when the
  principals match exactly ([exchange Lightning payments](custody-resolution.md#exchange-lightning-payments))

You can also create a wallet whose source file is a Phoenix export:

```bash
kassiber wallets create \
  --label phoenix \
  --kind phoenix \
  --source-file /path/to/phoenix-export.csv \
  --source-format phoenix_csv
```

## coinos v3

```bash
kassiber wallets create --label "coinos Spending" --kind coinosv3
kassiber wallets import-coinosv3 \
  --wallet "coinos Spending" \
  --file /path/to/coinos-history-2026-01-15.csv
```

The self-custodial coinos v3 app exports one history for its two balances.
Only **Spending** (Ark) rows are booked, into a `coinosv3` wallet (another
kind is refused); **Savings** rows are counted in `coinosv3_skipped` and the
result's `next_step` asks for the Savings zpub as a descriptor wallet. In
short:

- every Spending type maps to a plain movement (`receive`, `send`, `deposit`
  for a board, `withdrawal` for an offboard or exit, `fee` for a renewal);
  an unknown label, type, rail or status, a non-integer amount, or Amount,
  Fee and Net that do not add up refuses the file, naming the row
- `pending` rows are skipped; a coin the app lists as spent elsewhere
  ("details not synced") is stored excluded and tagged `coinosv3-review`
  for review, never a guessed disposal; so is a newer export's Lightning
  receipt that may be an earlier export's Ark receive told again
  (`coinosv3_possible_duplicates`), never merged
- ids are `coinosv3:<type>:<reference>` (a renewal adds its date, fee and
  number, as one round can hold several paid renewals), so a newer export
  adds only new rows
- an invoice or on-chain `To` of another network than the book's refuses
  the file, naming the row
- board, offboard and exit keep their on-chain txid (`raw_json.txid`);
  Lightning rows keep a typed `payment_hash` that links to a platform's
  Lightning row naming the same hash
- the invoice, the fiat column, the note and every `To` that is not an
  on-chain address are dropped

Details: [coinos v3](coinosv3.md).

## River

Kassiber supports River's Bitcoin Activity and Account Activity CSV exports.
Use Account Activity when available because it carries both BTC and cash legs.

Import directly:

```bash
kassiber wallets import-river \
  --wallet river \
  --file /path/to/river-account-activity.csv
```

Behavior:

- BTC rows become Kassiber transactions; fiat-only cash rows are skipped
- buys and sells preserve the paired cash leg as exact `exchange_execution`
  pricing from provider `River`
- rows without a paired cash leg use River's exported Bitcoin price as an
  `fmv_provider` sample when present
- USD/EUR/etc. fees on buys are included in cost basis; fiat fees on sells
  reduce proceeds
- BTC fees become Kassiber BTC fees
- an Account Activity withdrawal keeps `Transaction ID` as its txid; `Sent
  Amount` is the amount sent on chain and `Fee Amount` River's charge, so in a
  `river` wallet it books as an
  [automatic own-account transfer](custody-resolution.md#exchange-withdrawals-that-name-their-txid)
  when it is exactly an owned wallet's observed output
- a `Payment Hash` is kept as the row's `payment_hash`; a Lightning
  withdrawal or deposit links to the owner's Lightning wallet row naming the
  same hash ([exchange Lightning payments](custody-resolution.md#exchange-lightning-payments))
- `Transaction Type` / `Tag` becomes the transaction kind and a `river:*` tag
- `Method`, `Source`, and `Destination` are preserved in the description/note
- a Bitcoin Activity row without `Tag` or `Transaction Type` and with a
  single BTC leg is a `withdrawal` when it sends BTC to a Bitcoin address of
  the book's network (mainnet in a book without a network binding) in
  `Destination`, a `deposit` when it receives BTC from one in `Source`; any
  other untagged row, one with both BTC legs included, stays
  `river_activity`, which never links automatically
- a withdrawal's Bitcoin `Destination` is kept as `_kassiber_address`, a
  Lightning address, LNURL or invoice as `normalized_network: "lightning"`,
  and a date without a time as known only to the day
  ([transfer markers](#transfer-markers)); River names no time zone, so a
  time without an offset is read as UTC
- machine output includes inserted/updated transaction summaries so desktop
  imports can show what changed
- rows without a `Transaction ID` are identified by their date, direction,
  amount and fee and their occurrence among identical rows, so identical
  reference-less rows stay separate rows (earlier builds merged them; a
  re-import adds only the merged copies)

You can also create a wallet whose source file is a River export:

```bash
kassiber wallets create \
  --label river \
  --kind river \
  --source-file /path/to/river-account-activity.csv \
  --source-format river_csv

kassiber wallets sync --wallet river
```

## Bull Bitcoin

Kassiber supports Bull Bitcoin order CSV exports as exchange evidence. Bull
accounts are often shared across multiple books for the same organization, so
the import is book-wide and mode-driven: completed Bitcoin on-chain, Lightning,
or Liquid orders with a transaction id are normalized, then reconciled against
existing transactions in the active profile. Canceled/expired orders or rows
without a transaction id are skipped.

Import directly:

```bash
kassiber wallets import-bull \
  --file /path/to/bull-orders.csv
```

The default `--mode relevant` enriches only rows that uniquely match existing
transactions anywhere in the active profile. It is the safest mode when the same
Bull export contains operations, fundraising, and other organization activity.

`--mode full` imports every completed Bull order into the selected wallet, or
into a default `Bull Bitcoin` wallet when no wallet is supplied. Full mode keeps
the imported Bull rows excluded from accounting by default and adds
reconciliation tags:

- `bullbitcoin-matched` means the Bull row matched one existing wallet
  transaction in this book
- `bullbitcoin-wallet-gap` means no matching wallet transaction was found in
  this book; the row may be a missing wallet sync or may belong to another book
- `bullbitcoin-ambiguous` means more than one wallet transaction matched and
  the row needs review

```bash
kassiber wallets import-bull \
  --mode full \
  --file /path/to/bull-orders.csv
```

Behavior:

- Bitcoin/Liquid/Lightning -> fiat rows become outbound `sell` transactions
- fiat -> Bitcoin/Liquid/Lightning rows become inbound `buy` transactions
- Kassiber reads only BTC from Bull Bitcoin: an order in another crypto asset
  (for example USDT) is left out and counted in the result's `assets.unread`
  when the wallet's asset scope is `bitcoin`, and refused by the coin's name
  when it is `crypto`; BTC paid with or for another crypto asset refuses the
  import naming the CSV line, because it has no fiat price to keep
- formatted amounts may include an `LBTC` suffix without losing decimal precision
- payout/payin fiat amounts are stored as exact `exchange_execution` pricing
  from provider `Bull Bitcoin`
- relevant imports are match-existing-only and never create standalone
  transactions; full imports create excluded evidence rows
- when exactly one transaction in the active profile has the same transaction
  id, asset, amount, and direction, Kassiber enriches that row and preserves
  the wallet-derived network fee
- in relevant mode, duplicate or ambiguous matches are skipped instead of
  guessed; in full mode, ambiguous rows are imported as excluded evidence and
  tagged for review

You can also attach a Bull Bitcoin export to an existing wallet that already
receives the matching transactions from another source (for example Esplora,
Electrum, Phoenix, or a descriptor sync). Bull exports are
match-existing-only: this attachment does not create standalone transaction
rows, and matching is still profile-wide.

```bash
kassiber wallets update --wallet treasury \
  --config '{"source_file":"/path/to/bull-orders.csv","source_format":"bullbitcoin_csv"}'

kassiber wallets sync --wallet treasury
```

## Bull Bitcoin Wallet CSV

Bull's mobile wallet can export a unified wallet-history CSV containing Bitcoin
on-chain, Liquid, Lightning, payjoin, and swap rows. Kassiber supports this as
`source_format="bullbitcoin_wallet_csv"`. This is wallet activity, not exchange
order evidence, and it does not contain fiat execution prices.

Use this importer when the Bull wallet export is the source of wallet history.
Create one Kassiber wallet per Bull network from the same CSV so BTC, Liquid,
and Lightning rows stay separate. This lets the swap matcher see BTC/LBTC swap
legs as different wallets instead of two rows inside one mixed wallet. The
Lightning wallet only holds Lightning rows for review until an observed
Bitcoin or Liquid wallet proves where they were paid from or to (see below):

```bash
kassiber wallets create \
  --label "Bull Bitcoin Wallet - Bitcoin" \
  --kind bullbitcoin \
  --source-file /path/to/bull_transactions.csv \
  --source-format bullbitcoin_wallet_csv \
  --config '{"bullbitcoin_wallet_network":"bitcoin"}'

kassiber wallets create \
  --label "Bull Bitcoin Wallet - Liquid" \
  --kind bullbitcoin \
  --source-file /path/to/bull_transactions.csv \
  --source-format bullbitcoin_wallet_csv \
  --config '{"bullbitcoin_wallet_network":"liquid"}'

kassiber wallets sync --wallet "Bull Bitcoin Wallet - Bitcoin"
kassiber wallets sync --wallet "Bull Bitcoin Wallet - Liquid"
```

Behavior:

- `bullbitcoin_wallet_network=bitcoin` imports Bitcoin on-chain/payjoin and
  Bitcoin-side chain-swap rows as `BTC`; `bullbitcoin_wallet_network=liquid`
  imports Liquid and Liquid-side chain-swap rows as `LBTC`
- every row matches an existing transaction of the wallet by txid, direction
  and asset whatever its amounts, so re-importing the same transactions (from
  the same or another app version) never inserts a second row. A transaction
  the wallet observed on-chain keeps its own amount, fee and confirmation; the
  Bull row adds only metadata (kind and description where empty, payment
  hash, payjoin privacy boundary)
- Lightning rows are Boltz swaps paid from or received into the Bull Bitcoin
  or Liquid wallet. Their `txid` is that wallet's on-chain lockup or claim,
  and the export does not say which wallet it was (`send_network` and
  `receive_network` are only filled for chain swaps). A Bitcoin or Liquid
  wallet takes a Lightning row only as a match against a transaction it
  already holds under that txid, normally an observed descriptor/xpub
  transaction, which proves the network; the observed L-BTC/BTC movement
  keeps its amounts and pairs with any Lightning wallet of the book through
  the usual payment-hash swap matching. Otherwise the Bitcoin/Liquid import
  leaves it out and counts it under `lightning_not_observed_in_wallet`. A
  `bullbitcoin_wallet_network=lightning` wallet (or one without a network)
  holds unproven Lightning rows **excluded from accounting** and tagged
  `bullbitcoin-wallet-review` and `bullbitcoin-wallet-lightning-network-unproven`,
  unless another wallet of the book already holds the txid
  (`lightning_booked_in_other_wallet`)
- the `payment_hash` comes only from a valid exported preimage (SHA-256; Bull
  exports preimages on `lightning_send` rows only). The on-chain txid is never
  used as a payment hash, so `lightning_receive` rows carry none. Exact
  matching still requires compatible provenance, unique cardinality, and
  whole-row amount coverage
- payjoin rows: v6.11–v6.12 export the wallet's net amount, v6.13+ the
  negotiated amount, and a file rarely shows which. Matched to an observed
  transaction, the observation's amounts win. Without one, the row is
  imported **excluded from accounting** and tagged `bullbitcoin-wallet-review`
  and `bullbitcoin-wallet-payjoin-amount-unverified` rather than booked with a
  guessed number. Re-importing the txid with a smaller amount replaces the
  stored one: the wallet net is never above the negotiated amount
- `direction=self` rows (a send between the wallet's own addresses) book their
  miner fee as a fee-only outflow (`outbound`, amount 0, kind `fee`), as a
  chain observer books a send-to-self; one without a fee is skipped
  (`self_without_fee`)
- pending rows the app exported without a date are skipped and counted
  (`undated_pending`); they import from a later export once confirmed. An
  undated row with any other status still refuses the file
- amounts and fees are exact integer sats. Bull never exports a negative
  count, so a row stating one (`-150`, the v6.13+ guarded `'-150`, or
  accounting-style `(150)`; `-0` is zero) is held for review rather than
  refusing the file or being booked as its absolute value: the rest of the
  file imports, and the row is stored **excluded from accounting** with its
  magnitude and stated `direction`, tagged `bullbitcoin-wallet-review` and
  `bullbitcoin-wallet-negative-amount`. Its raw metadata keeps the original
  cells and lists the negative ones under `negative_columns`. Such a row never
  changes a transaction the book already holds, not even its metadata:
  wherever it could only match (enrichment routes, a Lightning row on a
  Bitcoin or Liquid wallet, or a txid the wallet already holds) it is left
  out and counted under `negative_amount`. A Lightning row with a negative
  count is held under this tag rather than
  `bullbitcoin-wallet-lightning-network-unproven`. Other refusals (header,
  unsupported network, book network, non-numeric or non-integer counts)
  still refuse the file
- chain-swap metadata such as `swap_id`, `send_network`, `receive_network`,
  `send_txid`, and `receive_txid` is preserved in redacted raw metadata and
  feeds `provider_swap_id` review for cooperative Taproot/key-path flows where
  chain data alone is not identifying. Route-only exports remain `strong`;
  `exact` additionally requires canonical route txids and explicit integer-msat
  principal amounts that cover both complete imported rows
  (JSON integers or ASCII decimal digit strings; non-ASCII digits and
  superscripts are ignored as amount evidence, as described in
  [transfer matching](tax.md))
- `preimage` is not stored in raw metadata; the importer records that it was
  redacted
- `status=failed` / `status=expired` / `status=refunded` rows are skipped
  because they are not standalone taxable wallet movements. Bull's CSV
  currently collapses a refunded chain swap to a single canonical swap row and
  does not export the refund txid as its own leg, so Bull CSV alone cannot
  prove or book the refund round trip. Use descriptor chain sync (for
  script-path HTLC refund evidence) or provider/SDK metadata that carries both
  the lockup and refund legs before pairing it as `swap-refund`
- the import result reports skipped rows as `bullbitcoin_wallet_skipped`
  (`{reason: count}`), rows held for review as `bullbitcoin_wallet_review`
  (negative-count rows included), and plain-English `warnings`; wallet
  refreshes report enrichment skips per route

Resolve a held row by attaching the export to the observing descriptor/xpub
wallet (`attach-bullbitcoin-wallet`, below), whose sync proves the network and
the amounts, or — after checking the amount against the wallet — by including
it with `kassiber metadata include`. Leave the other copy excluded if the same
transaction is also booked elsewhere. A negative-count row has no observation
that settles it: include it only after checking that its stored magnitude and
direction are what the transaction really moved; otherwise leave it excluded.

The export omits by design (upstream, not fixable from the CSV) wallet
transactions that the app matched to a Bull exchange order, such as buy-order
payouts into the wallet or sell-order funding sends. Import the Bull order
history (`import-bull`, above) or sync the wallet's descriptor to cover them.

App versions. Every release from v6.11.0 to v6.15.0 writes the same header in
three formatter generations:

| Generation | App versions | Differences Kassiber handles |
| --- | --- | --- |
| A | v6.11.x | the first export |
| B | v6.12.x | adds `refunded` (skipped); Lightning swap dates are completion time |
| C | v6.13.0–v6.15.0 | adds `aborted` (a payjoin that landed as a plain payment; imported); a chain swap's outgoing fee is the real on-chain fee instead of the provider's lockup fee; cells starting with `=`, `+`, `-`, `@`, tab or CR get a leading `'` (stripped before parsing); payjoin amounts are the negotiated amount |

Only the `'` formula guard and the `aborted` status identify a generation-C
file (raw metadata then records `export_generation: "v6.13+"`). Nothing
distinguishes A from B, or a C file without those markers, so Kassiber never
guesses a version: a re-imported chain swap's outgoing fee is replaced only
from a provable generation-C file and never on an observed transaction, and a
payjoin keeps the smaller (net) amount whichever file came first.

If BTC and Liquid descriptors are already the book's source of wallet history,
do not also import the same Bull wallet CSV rows into separate active wallets,
or the on-chain/Liquid transactions will be duplicated. Attach the unified Bull
export to those existing wallets instead:

```bash
kassiber wallets attach-bullbitcoin-wallet \
  --wallet "Bitcoin descriptor" \
  --file /path/to/bull_transactions.csv \
  --network bitcoin

kassiber wallets attach-bullbitcoin-wallet \
  --wallet "Liquid descriptor" \
  --file /path/to/bull_transactions.csv \
  --network liquid

kassiber wallets sync --wallet "Bitcoin descriptor"
kassiber wallets sync --wallet "Liquid descriptor"
```

The next wallet refresh keeps the descriptor/file source authoritative and uses
Bull rows matched by txid only to backfill safe metadata such as an empty kind,
the payjoin privacy boundary, and Lightning payment hashes; observed amounts,
fees and confirmations always win. Lightning rows join the refresh of the
wallet whose observed lockup/claim txid they name. Unmatched Bull rows are left
uninserted in this mode.

If the CSV was imported first and descriptors are added later, map the Bull CSV
onto the descriptor wallets with `attach-bullbitcoin-wallet`, refresh the
descriptor wallets, then retire or delete the earlier Bull CSV source wallets
before relying on portfolio totals. Kassiber does not automatically migrate
transactions from the CSV source wallets into descriptor wallets.

## Fiat fees in trade comparisons

The [trade comparison](daemon.md#transfer-pairs-and-exchange-economics)
reads saved execution details locally. For a purchase of EUR 100 with a
EUR 1 charge it can show EUR 100 before fees, a EUR 1 fee and EUR 101 paid.
For a sale at the same price the seller receives EUR 99. A difference from
the market price alone never establishes a fee.

The comparison checks the saved cash amount against the exact imported
value in the same currency. It can split fees on Coinfinity, Pocket Bitcoin,
River, 21bitcoin, Strike, CoinTracking and Blockpit exports, Binance
Transaction History and autoinvest CSVs, and Kraken API records.
21bitcoin sale proceeds already include the deduction. Strike can report
either amount. A Strike price or cost basis without a cash amount leaves
the payment unknown. For a Kraken order-book purchase, the quoted cost
alone establishes only the amount before fees. A separate fiat ledger leg
can establish the charge and payment.

Missing or conflicting evidence leaves the split unavailable. This includes
wallet entries that retained only the chain record after a broker supplied
pricing. A fee in another asset stays separate. This read leaves the
imported values, journal entries and tax calculations unchanged.

## Coinfinity

Kassiber supports Coinfinity order CSV exports as exchange evidence. Coinfinity
orders often settle directly on-chain, so the import mirrors the Bull Bitcoin
flow: rows are matched book-wide against existing wallet transactions by
transaction id, asset, amount, and direction. Relevant mode enriches the real
wallet row; full mode imports excluded provider evidence and flags gaps.

Import directly:

```bash
kassiber wallets import-coinfinity \
  --file /path/to/coinfinity-orders.csv
```

The default `--mode relevant` enriches only rows that uniquely match existing
transactions anywhere in the active profile.

`--mode full` imports every normalized Coinfinity order into the selected
wallet, or into a default `Coinfinity` wallet when no wallet is supplied. Full
mode keeps the imported provider rows excluded from accounting by default and
adds reconciliation tags:

- `coinfinity-matched` means the Coinfinity row matched one existing wallet
  transaction in this book
- `coinfinity-wallet-gap` means no matching wallet transaction was found in
  this book; the row may be a missing wallet sync or may belong to another book
- `coinfinity-ambiguous` means more than one wallet transaction matched and
  the row needs review

```bash
kassiber wallets import-coinfinity \
  --mode full \
  --file /path/to/coinfinity-orders.csv
```

Behavior:

- Coinfinity `sell` rows are user BTC buys, because Coinfinity sold BTC to the
  user; Kassiber records them as inbound `buy` transactions
- Coinfinity `buy` rows are user BTC sells, because Coinfinity bought BTC from
  the user; Kassiber records them as outbound `sell` transactions
- `Amount EUR` plus `Total Fee EUR` is used as the exact buy cost basis
- `Amount EUR` minus `Total Fee EUR` is used as the exact sell proceeds
- `Mining Fee Crypto` is stored as the BTC fee on outbound sell rows when
  present
- relevant imports are match-existing-only and never create standalone
  transactions; full imports create excluded evidence rows
- another crypto asset's orders follow the wallet's `asset_scope` (see
  [Binance supplemental CSV](#binance-api-and-supplemental-csv)), and a row
  whose `Type` is neither `buy` nor `sell` is refused, naming the row

## 21bitcoin

Kassiber supports 21bitcoin transaction CSV exports as a custodial platform
ledger. BTC trade rows are active custodial balance activity, not L1 wallet
transactions. Fiat-only cash deposit rows are skipped because Kassiber remains
the BTC-side subledger. The provider row id is stored as the pricing external
reference. Every BTC-side row uses the stable provider-scoped transaction id
`21bitcoin:<id>`. Current exports do not provide an on-chain txid or address,
so Kassiber never treats a broker reference as physical chain identity.

Import directly:

```bash
kassiber wallets import-21bitcoin \
  --file /path/to/21bitcoin-transactions.csv
```

The import loads every normalized BTC-side row into the selected custodial
wallet, or into a default `21bitcoin` wallet when no wallet is supplied.
Imported rows are included in accounting. Buy/sell rows carry the exact
execution value from the CSV. BTC deposits and withdrawals intentionally do
not invent a fiat price. The export names no txid, so in a `21bitcoin` wallet
a deposit or withdrawal is linked by
[amount and time](custody-resolution.md#exchange-movements-without-a-txid):
exactly one fitting movement of an owned wallet books it as an automatic
own-account transfer; several fitting movements hold the row and each
candidate (`exchange_transfer_ambiguous`) until the owner pairs the right one;
with none, the row keeps its own treatment (a withdrawal books as a presumed
disposal). A row dated without a time is marked as known only to the day
(`_kassiber_time_precision`, [transfer markers](#transfer-markers)). Once
rows are paired, the tax engine carries the original basis between the
custodial and self-custody wallets. If only part of the 21bitcoin balance is
withdrawn, the engine consumes only the withdrawn lots according to the book's
accounting method and leaves the remaining custodial balance with its original
basis.

Behavior:

- fiat -> BTC trade rows become inbound custodial `buy` transactions
- BTC -> fiat trade rows become outbound `sell` transactions
- BTC L1 withdrawal rows become outbound `withdrawal` transactions with BTC
  fees
- BTC deposit rows become inbound custodial `deposit` transactions
- EUR fees on buy trades are included in the exact acquisition value
- EUR sell proceeds are already net of the separately exported fee and are not
  reduced a second time
- fiat proceeds and costs are stored as exact `exchange_execution` pricing from
  provider `21bitcoin`
- custody movements retain no fiat execution price; without a txid they link
  only through a unique amount-and-time match; several matches hold the row
  until the owner pairs one, and without a match a withdrawal books as a
  presumed disposal unless the owner pairs it

Reimports clear legacy 21bitcoin reconciliation tags and reactivate the
corresponding excluded rows. Reactivation invalidates journals once even when
the row has no execution price or other import update, so reports require
processing the current inputs. Clearing a legacy tag on an already-active row
does not by itself invalidate journals. A failed invalidation rolls back the
reactivation with the import.

## Pocket Bitcoin

Kassiber supports Pocket Bitcoin account CSV exports as exchange evidence. The
Pocket export records fiat deposits, exchange executions, and BTC withdrawals
as separate rows. Kassiber imports the exchange rows, pairs the matching BTC
withdrawal row when present, and preserves the execution price as exact
`exchange_execution` pricing.

Import directly:

```bash
kassiber wallets import-pocket \
  --file /path/to/pocket-account.csv
```

The default `--mode relevant` mirrors the Bull Bitcoin flow: it enriches only
rows that uniquely match an existing transaction in the active profile. Pocket
does not export the blockchain txid in this CSV, so matching uses the net BTC
withdrawal amount, direction, asset, and nearby timestamp instead of a txid.

`--mode full` imports every exchange row into the selected wallet, or into a
default `Pocket Bitcoin` wallet when no wallet is supplied. Full mode keeps the
imported Pocket rows excluded from accounting by default and adds
reconciliation tags:

- `pocketbitcoin-matched` means the Pocket row matched one existing wallet
  transaction in this book
- `pocketbitcoin-wallet-gap` means no matching wallet transaction was found in
  this book
- `pocketbitcoin-ambiguous` means more than one wallet transaction matched and
  the row needs review

```bash
kassiber wallets import-pocket \
  --mode full \
  --file /path/to/pocket-account.csv
```

Behavior:

- fiat -> Bitcoin rows become inbound `buy` transactions
- Bitcoin -> fiat rows become outbound `sell` transactions when present
- fiat exchange fees are included in buy cost basis and reduce sell proceeds
- paired BTC withdrawal fees are stored on the imported Pocket evidence row
- relevant imports are match-existing-only and never create standalone
  transactions; full imports create excluded evidence rows

You can also attach a Pocket export to an existing wallet:

```bash
kassiber wallets update --wallet treasury \
  --config '{"source_file":"/path/to/pocket-account.csv","source_format":"pocketbitcoin_csv"}'

kassiber wallets sync --wallet treasury
```

## Relai

Relai holds no coins. A purchase goes to the user's own wallet and a sale is
paid from it. The order history therefore prices payments the book already has:

```bash
kassiber wallets import-relai --file /path/to/relai-orders.csv
```

Sync the wallet Relai pays to first. `--mode relevant` (the default) gives a
transaction its price if it is the only one with the same amount and direction
within 48 hours of the order. The rest is counted in `skipped_unmatched` and
`skipped_ambiguous`. `--mode full` stores every order in a `Relai` wallet,
excluded from accounting, with `relai-matched`, `relai-wallet-gap` and
`relai-ambiguous` tags, as for [Pocket Bitcoin](#pocket-bitcoin).

- The fee is added to the cost of a purchase and taken from the proceeds of a
  sale. The total is stored without a unit rate, because journals price from a
  stored rate first and `BTC Price` leaves the fee out.
- Payments the user makes from the wallet are not in the export. The wallet
  itself shows them.
- Another order type, a fee in another currency than the order, a missing
  `Operation ID` or a number that is not a plain decimal stops the import and
  names the row.

## Trade Republic

Trade Republic exports one file for cash, securities and crypto. Kassiber reads
the `symbol` of each `CRYPTO` row as the asset of a custodial ledger entry.
Cash and securities, including Bitcoin ETPs, stay out. Smart Import and Add
connection keep readable crypto assets in a new wallet. An existing wallet
uses its `asset_scope` and reports skipped crypto rows by ticker.

```bash
kassiber wallets import-traderepublic --file /path/to/transactions.csv
```

| Row | Booked as |
| --- | --- |
| `TRADING` `BUY`, savings plans included | `buy`; the fee is part of the cost |
| `TRADING` `SELL` | `sell`; the fee lowers the proceeds |
| `DELIVERY` `FREE_DELIVERY` | `withdrawal` without a price |
| `DELIVERY` `FREE_RECEIPT` | `deposit` without a price |

- The export names no txid. Transfers link to an own wallet by
  [amount and time](custody-resolution.md#exchange-movements-without-a-txid).
- The total with the fee is stored without a unit rate, as for Relai.
- `amount` does not contain the fee. A trade whose `amount` is not `shares`
  times `price` to the cent (plus half a cent per unit for Bitcoin only),
  is refused, because a changed layout would shift the cost basis. So is a
  price, amount or fee with the wrong sign.
- A tax withheld on a sale stays in the row's raw data. It does not lower the
  proceeds, and Kassiber does not book it as tax paid.
- Older rows carry the day at midnight sharp and are marked as known
  [only to the day](#transfer-markers).
- Any other type of admitted crypto row, and admitted rows of two accounts in one file
  (a child's account belongs to another taxpayer), stop the import.
- Files with commas and with semicolons both work.

## Strike

Kassiber supports Strike CSV exports as a custodial platform ledger for BTC
activity. Strike can be used as both an exchange and an everyday wallet, so
Kassiber imports the BTC-side platform ledger into the selected custodial
wallet, or into a default `Strike` wallet when no wallet is supplied. Fiat-only
platform funding and reversal rows are skipped because they are not Bitcoin
subledger activity.

```bash
kassiber wallets import-strike \
  --file /path/to/strike-export.csv
```

Strike's API cannot replace the export: it lists no outgoing payments and no
currency exchanges (each is readable only by an id already known), and its
receives cover only receive requests created through the API.

Behavior:

- the Activity export (`Date & Time (UTC)` as `M/D/YYYY H:MM`, seconds
  optional) and the older `Mon DD YYYY HH:MM:SS` layout are both read; a
  file with a byte-order mark is read like one without; a file whose first
  date field passes 12 was written day first and is refused, because rows
  whose day is 12 or less could not be told apart. Slash dates are read
  month first as Strike writes them, so a file whose every date has both
  fields 12 or less (`4/6/2026` is 6 April) is read month first, not refused
- positive `Amount BTC` rows become inbound transactions
- negative `Amount BTC` rows become outbound transactions
- `Amount BTC` is the whole balance change: an outbound row with a `Fee BTC`
  is stored fee-inclusive (`amount_includes_fee`), its principal the amount
  less the fee, and a fee larger than the amount is refused. Strike's
  numbers show it: an executed target order credits the amount less the fee
  at its price, and a cancelled one gives back exactly the amount
- `Sale` and `Sell` rows are sales, `Buy` and `Purchase` rows buys; a sale
  whose bitcoin arrives, or a buy whose bitcoin leaves, is refused. A sale's
  fiat value is the proceeds Strike credited after its fiat fee (its `Amount`
  and `Fee` add up to the bitcoin at `BTC Price`); a buy's is its `Amount`
  plus the fee. When `BTC Price` shows that the `Amount` column already
  states the other side of the fee (a sale before it, a buy with it), the
  fee is taken off, or not added, accordingly. A fee of a few cents can fit
  both readings within the cent rounding of Strike's figures: the reading
  nearer the price is taken, and equally near ones are refused. A sale with
  both a `Fee BTC` and a fiat fee is refused, because the export does not
  show whether they are one fee or two, and so is a sale whose fiat fee is
  not a number
- a target (limit) sale spans two rows under one `Reference`: `Initiated
  target order` reserves the bitcoin with the fee in it, then `Executed
  target order` credits the fiat or `Cancelled/expired target order` returns
  the bitcoin. Each row's stage comes from its `Description`, never from its
  amounts: a sale row that names no target order is an instant sale (one
  priced only by `BTC Price` books at that price), and a row that names a
  cancellation or expiry never completes a sale. An executed pair is one
  sale at the execution's time and price, sold for the fiat it credited,
  with both rows in its `raw_json` (`_strike_execution`); a cancelled pair
  and an open order (only the reservation, the bitcoin still the owner's)
  book nothing, though their fees are checked like a booked row's. An
  execution without the row that reserved its bitcoin, a stage Kassiber
  does not know, and any other set of sale rows under one reference, is
  refused: export the complete history
- importing the export again repairs what an earlier build stored from it,
  also for rows stored before import runs were recorded, unless a custody
  review anchors the row: a send or sale stored with its `Fee BTC` on top
  becomes fee-inclusive, and an executed target order stored as its
  reservation (at the initiation, kind `sale`) moves to the execution's
  date, kind `sell`, price and fiat. What an earlier build booked for a
  cancelled order (a sale and a receive) or an open one (a sale) stays
  until it is excluded by hand
- buy and sell rows preserve exact exchange execution pricing when the export
  includes `BTC Price` or fiat amount columns
- Lightning rows (a Lightning type or invoice `Destination`, or a payment to a
  Lightning address or LNURL that names a `Transaction Hash`) use a
  provider-scoped id (`strike:<Reference>`) and preserve the exported
  64-character hash as `payment_hash` when present; that hash is never read
  as an on-chain transaction id
- a Lightning withdrawal or deposit links to the owner's Lightning wallet
  row naming the same hash for exactly its principal, Strike's fee apart
  ([exchange Lightning payments](custody-resolution.md#exchange-lightning-payments))
- on-chain rows use `Transaction Hash` as the transaction id when Strike
  provides one
- a withdrawal whose principal (`Amount BTC` less `Fee BTC`) is exactly an
  owned wallet's observed output in that transaction books as an
  [automatic own-account transfer](custody-resolution.md#exchange-withdrawals-that-name-their-txid)
- `BTC Price` is used as the exact CSV rate when present; fiat amount columns
  and buy-row cost basis can fill pricing when Strike does not export a price
  (a rate derived from fiat is per bitcoin of principal)
- fiat-only deposit and reversal rows are ignored by the importer
- a withdrawal's Bitcoin `Destination` is kept as `_kassiber_address`; a row
  without a `Transaction Hash` whose `Destination` is a Lightning address,
  LNURL or invoice is marked `normalized_network: "lightning"`, and a send to
  anything else (a Strike username) `"internal"`, so neither links to an
  on-chain receipt by amount and time ([transfer markers](#transfer-markers))

## Bisq

Kassiber reads Bisq 1 trades as an escrow ledger: each completed BTC/fiat
trade becomes `bisq:<trade id>:deposit|trade|payout` rows in a `bisq` wallet
that net to zero, with only the trade row priced (exact contract volume and
price). Sync the watch-only Bisq wallet first (xpubs under Account > Wallet
info), then import both exports together.

```bash
kassiber wallets import-bisq \
  --file /path/to/tradeHistory.csv \
  --transactions /path/to/transactions.csv
```

Kassiber reuses the time zone recorded for matching trades. With no prior
match it uses the system zone. Pass `--timezone Europe/Vienna` if the export
was made in a different zone. Conflicting clocks and skipped or repeated
local times require review.

Escrow rows are dated by the deposit and payout transactions and paired with
the wallet rows whose txids Bisq names (`bisq_pairs_created`); the deposit's
miner fees book as a reviewed network fee. Mediated, arbitrated and
inconsistent trades are held (`bisq_review_required`) and quarantine their
transactions as `bisq_trade_review_required`; altcoin markets, inexact rows and
exports that contradict stored legs refuse the import by trade id. A file
wallet can import on sync with `source_file`, `source_format` `bisq_csv`,
`source_companion_file` and optional `source_timezone`. The
[Bisq spec](../exchanges/bisq.md) has the rules, holds and refusals.

## Ledger Live

Kassiber supports Ledger Live operation-history CSV as wallet movement only.
Ledger's own export warns that countervalues are informational, so Kassiber
imports BTC/LBTC `IN` and `OUT` rows without exact fiat pricing. Account xpub
columns are redacted from stored `raw_json`. A Bitcoin `OUT` row's `Operation
Amount` is the wallet debit (owned inputs less change), so it already
contains the miner fee `Operation Fees` repeats: the row is stored
fee-inclusive (`amount_includes_fee`), its principal the amount less the fee,
and a fee larger than the amount is refused. An `IN` row has no fee of its
own.

An operation can pay equal amounts to several accounts. Keep the
`Account Name` column and the original rows for all of them. The book keeps
one movement per named account under the original operation hash. It can
recognize a later export containing only one of those accounts. A missing
name in a group with several possible accounts stops the import for review.

```bash
kassiber wallets import-ledger-live \
  --workspace W --profile P --wallet "Ledger Live" \
  --file /path/to/ledger-live.csv
```

You can also store `source_format="ledgerlive_csv"` on a wallet and use
`wallets sync`. Other assets follow the wallet's `asset_scope` (see
[Binance supplemental CSV](#binance-api-and-supplemental-csv)): counted in
the `bitcoin` scope, deposits and withdrawals of that asset in the `crypto`
scope. A send of another asset with a fee is refused, naming the row: the
export does not say which asset pays it (a token's fee is paid in its
chain's coin). Unsupported Ledger operation types fail with `AppError`
instead of being guessed.

Such file-only history (Ledger Live, Wasabi `gethistory`, BTCPay wallet
exports, Bull wallet CSV, generic CSV/JSON/ledger) has no observer
provenance. Since 2026-12-01 a row of it that names a valid txid (Ledger
Live's operation hash) can still be the counterpart of an exchange
withdrawal or deposit, by the txid both name or by exact amount and time;
a row without a txid never is ([recorded
counterparts](custody-resolution.md#recorded-counterparts)). Syncing the
wallet's descriptor gives it observed rows, which take precedence.

## DALI/RP2-Inspired Exchange Imports

Kassiber ports the useful BTC-focused DALI/RP2 row taxonomy natively instead of
depending on DALI at runtime. Exchange/order evidence stays separate from later
self-custody wallet sync evidence.

In the desktop, **Add connection → Exchanges** sets up Kraken, Coinbase,
Binance, Bitpanda, Bitvavo, Bitstamp, Bitfinex and Bitcoin.de. Coinos has
a separate entry under **Merchant**. The desktop and CLI use the same
backend, wallet and [exchange client](rust-exchange-sync.md). The connection
test samples a few reads. The full import may take several minutes.
Temporary errors [retry the affected page](rust-exchange-sync.md#retrying-a-page).
If the first sync fails after saving, retry from the existing connection
with **Sync now**. See [desktop setup](exchange-desktop.md).

The shell examples below read two separate inputs, the key from file
descriptor 3 and the secret from standard input. Use owner-only files or
equivalent streams from a password manager. Neither value belongs in the
command line. Unexpected HTTP responses expose the status only.

### Kraken Spot Ledger CSV

Drop the Spot **Ledgers** CSV in Smart Import. Include every currency for
the period. Kassiber reads the UTC clock, groups trades by `refid` and uses
the ledger `txid` as the same record ID as the API. Only a separate funding
lookup in an API sync can identify an on-chain transaction. The CSV works
offline without credentials. A missing trade leg, duplicate ledger ID or
inconsistent fee currency stops the file for review. The optional USD
estimate columns never set an execution value. When a deposit or withdrawal
and its exact reversal appear together, both stay in the history and out
of accounting. An earlier import of the original learns the reversal too,
unless a custody review anchors that row.

A cash purchase costs the amount paid plus its cash fee. A sale earns the
amount received less its cash fee. If the trade used another currency,
the original execution stays in the source evidence. The book needs a price
in its own currency. [Public Kraken prices](price-history.md) can supply
a historical market price, which is distinct from converting the original
execution at the exchange rate. Offline, missing prices remain open.

### Kraken API

Use a dedicated [Kraken API key](../exchanges/kraken.md#reading-the-history)
with the query permissions for closed orders and trades, ledger entries
and funds. Store the key in `token` and the complete base64 API secret in
`auth_header` (or `password`).

```bash
kassiber backends create kraken-main \
  --kind kraken --url https://api.kraken.com \
  --token-fd 3 --auth-header-stdin 3<kraken-key.txt <kraken-secret.txt

kassiber wallets sync-kraken \
  --workspace W --profile P --backend kraken-main
```

The importer follows `cursor.next` on Kraken's private `TradesHistory` and
`Ledgers`. If a cursor page supplies a positive total, the final row count
must agree. A contradiction stops the import before writing any rows.
A JSON throttle inside HTTP 200 retries with a fresh nonce and
signature. Exhaustion returns `rate_limited` with scrubbed
`details.kraken_errors`. The importer books
BTC/LBTC deposits and withdrawals as wallet movement, and imports fiat-quoted
BTC/LBTC trades as exact `exchange_execution` pricing (`pricing_method =
"kraken_api"`). BTC trades without matching trade history or without a fiat
quote fail safe. When the ledger includes the cash leg, its currency must
match the quote. The cash fee increases purchase cost or reduces proceeds,
as in the CSV. Kraken's quoted fee alone cannot prove which asset paid it.
Without a cash leg, a trade row without `price` uses cost / volume.
One without a cost stays unpriced, and `journals
process` holds it as `missing_spot_price`.

**Other crypto assets** follow the wallet's `asset_scope`
([plan 24](../plan/24-crypto-assets.md)) as a filter over the same events
([exchange contract](exchange-contract.md)): every sync reads the same two
histories and groups the ledger into events (the rows of one `refid`
together, every other row alone). An event that moves BTC or LBTC is mapped
the same way in every scope; in the default `bitcoin` scope an event without
Bitcoin is left out and counted per ticker in `assets.skipped`, with the
`next_step` command that turns the scope on (`kassiber wallets update --wallet
Kraken --config '{"asset_scope": "crypto"}'`), and in the `crypto` scope it is
mapped too. `skipped` counts fiat-only entries, other-asset entries and
internal moves.

**Changed 2026-11-18:** a `bitcoin`-scope Kraken wallet now books BTC Buy
Crypto (`spend`/`receive`) and BTC staking and earn rewards (`XBT.M`,
`XBT.S`, ...) as the `crypto` scope always did; it used to refuse the former
and leave the latter out. A BTC trade against another crypto asset is still
refused there with the command that sets the `crypto` scope, and a fee row in
a third asset (`KFEE`) is left out and counted, as before. The mapping:

| Ledger rows | Imported as |
| --- | --- |
| `deposit`, `withdrawal` | wallet movement, unpriced, fee in the row's asset |
| `trade` rows sharing a `refid`, one crypto leg | buy or sell priced from the cash leg when present, otherwise from `TradesHistory`; a crypto leg whose pair is not fiat-quoted is refused |
| `trade` rows sharing a `refid`, two crypto legs (one out, one in) | `crypto` scope: two `swap` rows with `swap_ref` `kraken:<refid>`, paired by the import; unpriced, each with its own fee. `bitcoin` scope: a BTC leg against another crypto asset is refused |
| `spend` + `receive` (Buy Crypto) sharing a `refid` | a buy valued at the fiat spent plus its cash fee, or a sell valued at the fiat received net of its fee; two crypto legs are a swap |
| a trade row with no amount and a fee in a third asset (`KFEE` fee credits) | `crypto` scope: its own outbound `fee` row in that asset; `bitcoin` scope: left out and counted, unless the fee is in BTC. The scope filters a trade by the assets it trades, never by such a fee row: another asset's trade with a BTC fee row books only that BTC `fee` row in the `bitcoin` scope, the same row the `crypto` scope books next to the trade |
| `staking`, `earn` or `transfer` with subtype `reward` | `income`, unpriced until reviewed |
| `transfer` (`spottostaking`, `stakingfromspot`, `stakingtospot`, `spotfromstaking`, `useraccounttransfer`), `earn` or `transfer` (`allocation`, `deallocation`, `autoallocation`, `migration`) | skipped: moves between the user's own Kraken balances or accounts, counted in `skipped.internal_moves`; one that charges a fee is refused. See [transfers](#kraken-transfers) for a missing or differing side |
| any other `transfer` (no subtype, `spottofutures`, `spotfromfutures`, a subtype Kassiber does not know) | stored as `unclassified_movement`, not booked, and held for the owner; see [transfers](#kraken-transfers) |
| fiat rows outside a trade | skipped: fiat is not a holding |
| `aclass` `tokenized_asset` (xStocks) | never imported, counted in `assets.excluded`; paid for with crypto, the trade is refused |

The ledger grouped by `refid` is the base because it is Kraken's complete
account history: every balance change, including staking, earn, Buy Crypto
and fee credits, has a ledger row, while `TradesHistory` only covers order
book trades. `TradesHistory` verifies the pair, so a BTC trade
gets the same row in both scopes and turning the scope on re-imports nothing
that was already stored. A BTC row of a type the table does not map is refused
with the reference's own message (`Kraken BTC ledger row ... has unsupported
type ...`).

<a id="kraken-transfers"></a>
**Transfers (2026-12-22).** Kraken uses `transfer` for airdrops, forks, OTC
deals and moves to or from its Futures wallet, often without a subtype. The
sign does not tell them apart: booking a Futures round trip as a withdrawal
and a deposit would invent a sale at market value. Such a row is stored with
its amount and the kind `unclassified_movement`, and the rest of the history
syncs. `journals process` holds it as `exchange_movement_unclassified`, which
blocks reports until the owner

- records what it was (`metadata records kind set`, or "Recorded as" in the
  desktop),
- links it to its other side, for a move between their own accounts (a
  Futures round trip can be linked to itself), or
- excludes it.

A later sync keeps that answer. No custody rule links the row by amount and
time before it is classified. A row that moves nothing and costs nothing is
counted as an internal move.

Own moves leave the holdings alone, so they are skipped. When a `refid`
shows both sides and they differ (Kraken redeems `ETH2` one for one for
`ETH`, so these count as one balance), both rows are stored unclassified
instead. When the ledger shows one side only, or for a
`useraccounttransfer` to another of the user's accounts, whose ledger the
sync does not read, `assets.next_step` names the net amount per asset. The
first such row marks the project database so
[older builds refuse it](database-compatibility.md#unclassified-exchange-movements).

**On-chain txids (2026-11-30).** Kraken's ledger does not name the
transaction a deposit or withdrawal moved in. When the ledger has a BTC
deposit or withdrawal with a `refid`, the sync then reads Kraken's funding
status for BTC: `WithdrawStatus` and `DepositStatus`, each paged by cursor
(`asset=XBT&cursor=true`, then the cursor Kraken names, sent alone), both
read-only (the key's "Query ledger entries" and "Query funds" permissions;
the desktop setup guide names both). The desktop's setup preview never
reads them; only the sync does.
An entry gives its row the txid,
stored lowercased in `raw_json.txid`, only when it is the one entry with the
row's `refid`, its direction is the row's (the endpoint that listed it:
`WithdrawStatus` for a `withdrawal` row with a negative amount,
`DepositStatus` for a `deposit` row with a positive one; never the
entry's sign), its method is on-chain `Bitcoin` (never `Bitcoin
Lightning`), and it settled (`Success` or `Settled`, no return, hold or
sweep). The entry's amount and fee are not compared: with the txid, custody
links the row to the owner's wallet that received or sent it only when the
row's own amount is exactly what the chain shows, and holds the pair for
review (`recorded_transfer_authority_conflict`, which blocks reports)
otherwise, rather than booking a sale and a new purchase
([exchange withdrawals](custody-resolution.md#exchange-withdrawals-that-name-their-txid)).
A row whose `refid` the status of its direction lists as a Lightning entry
(method `Bitcoin Lightning` or network `Lightning`, whatever its status)
gets no txid and is marked `raw_json.normalized_network = "lightning"`
(2026-12-01), so custody never pairs it with an on-chain receipt of the same
amount and time.
Each direction is read on its own: a key without the permission, a status
Kassiber cannot read (a cursor that repeats or is no string included), or
one longer than the [row cap](rust-exchange-sync.md) never fails the sync,
and leaves only that direction's rows without a txid (the other direction's
answer is still used); the Lightning entries a direction read before it
failed still mark their rows; every row still
imports and `assets.next_step` names the direction. Such a row, and one
older than Kraken lists, can still link to the owner's wallet [by amount
and time](custody-resolution.md#exchange-movements-without-a-txid), and
nothing then tells it apart from a Lightning payment. A later sync gives an
already stored row the txid or Lightning marker it has since learned,
changing nothing else, and keeps one it already has. A row a custody review already anchors
(an authored-active component) keeps its stored evidence instead: the txid
would re-key its canonical event, so the review's evidence commitment would
no longer match and the reviewed transfer would fall back to a draft that
blocks reports.

**Reversed funding (2026-12-01).** A failed or returned withdrawal (or
deposit) appears in the ledger as the original row and a second row of the
same type, subtype, asset and `refid` with the opposite amount and the
opposite fee, as rotki reads Kraken's ledger. Both rows of such an exact pair
are read and checked like any movement (asset, exact units, time: one that
fails refuses the sync), then stored excluded from accounting, each naming
the other in `raw_json._kassiber_reversed_by` and tagged
`exchange-funding-reversed`; `next_step` names both ledger ids. The marker
is reserved to the native Kraken API and Spot Ledger readers. Every input
loses any supplied marker before the reader stamps a verified pair. A row an
earlier sync stored and booked before Kraken reversed it learns the marker
on the next sync and is excluded and tagged the same way, which invalidates
the book's journals; one a custody review already anchors keeps its
evidence and stays booked, and the note names it. A pair that does not
cancel exactly (another fee, a third row with the `refid`) books as
before.

Kraken's asset codes are mapped exactly: the legacy codes `XXBT`/`XBT`
(BTC), `XXDG`/`XDG` (DOGE), `XETH`, `XETC`, `XLTC`, `XXLM`, `XXMR`, `XXRP`,
`XZEC`, `XREP`, `XMLN`, `XICN`, `XNMC`, `XXVN`, `XDAO`, and the fiat codes
`ZEUR`, `ZUSD`, `ZGBP`, `ZCAD`, `ZJPY`, `ZAUD`, `ZCHF`; any other code is its
own ticker (`ZEUS` stays `ZEUS`). The balance suffixes `.S`, `.M`, `.F`,
`.B`, `.P` and `.HOLD` name the same asset (`DOT.S` is DOT), and the bonded
codes `ATOM21`, `DOT28`, `FLOW14`, `KAVA21`, `KSM07`, `SCRT21` and `SOL03`
drop their bonding days. `ETH2` stays its own asset. A suffixed code whose
last two characters are digits but is not in that list (bonding days or part
of the ticker?), any other suffix, an asset class other than `currency` or
`tokenized_asset`, a ledger type or subtype not listed above, a trade with
more than two crypto legs, a swap that also moves fiat, a separate fee row
in a traded asset, a reward that is not a positive credit, and an amount
finer than 11 decimals are refused, naming the ledger row, and nothing is
imported.

### Coinbase API

Create a [CDP Secret API Key](../exchanges/coinbase.md#api-key) with
ECDSA (ES256) and View only. Store its full name
(`organizations/<org>/apiKeys/<id>`) in `token` and its private PEM in
`auth_header`. The client signs a short-lived JWT locally on each attempt.

```bash
kassiber backends create coinbase-main \
  --kind coinbase --url https://api.coinbase.com \
  --token-fd 3 --auth-header-stdin 3<coinbase-key-name.txt <coinbase-private.pem

kassiber wallets sync-coinbase \
  --workspace W --profile P --backend coinbase-main
```

Only completed trades, fills and rewards contribute amounts or fees.
Other known states count in `skipped.unsettled_orders`. A partially
settled conversion refuses the sync until both legs agree.
If an order or reward is now cancelled, expired or failed, a sync that
finds its amount or fee still active stops with the local transaction IDs.
Review those rows before excluding them and retrying.
Completed `buy`, `sell`, `trade` and `advanced_trade_fill` rows import as
exact execution evidence when Coinbase supplies a usable fiat native amount;
the unit rate is that amount over the BTC amount, positive for buys and sells.
BTC sends, receives and exchange transfers import as wallet movement without
exact execution pricing, once Coinbase states them `completed` (others are
counted in `skipped.unsettled_movements`), keyed `coinbase:<id>`, with a
send's `network.transaction_fee` booked apart from what was sent.
Unsupported row types raise validation errors rather than guessing.
A row's `network` is an object (`name`, `hash`, `status`, and fee fields),
not a network declaration: on a BTC row one naming `bitcoin` is mainnet
evidence for the book-network check (a testnet book refuses it) and for
custody, which reads its chain transaction from `network.hash`; any other
object declares nothing and stays unscoped
([Coinbase custody scope](../exchanges/coinbase.md#custody-scope)).
Movements without a status, or with a null one, are left out like pending
ones.

Other crypto assets follow the wallet's `asset_scope`
([plan 24](../plan/24-crypto-assets.md)) as a filter
([exchange contract](exchange-contract.md)): every sync reads every crypto
account named by `/v2/accounts` (fiat accounts never are). In the default
`bitcoin` scope BTC rows are imported and every other crypto asset's rows are
counted in the result's `assets.skipped`. With `asset_scope` `crypto`,
trades against fiat import as priced buys and sells, crypto-to-crypto converts
and crypto-quoted Advanced Trade fills as two paired `swap` legs (by
`trade.id`, or by `order_id`), rewards as income, and a trade fee in a third
crypto asset as its own `fee` row. [Coinbase](../exchanges/coinbase.md) lists
the mapping and refusals.

### Bitpanda API

Store a read-only Bitpanda API key with `transaction` and `trading` in
`token`. No secret is needed. The key check, preview and sync read
`/v1/api-keys/current` to confirm both grants and reject write or unknown
scopes.

```bash
kassiber backends create bitpanda-main --kind bitpanda \
  --url https://api.public.bitpanda.com --token-stdin

kassiber wallets sync-bitpanda --workspace W --profile P --backend bitpanda-main
```

The importer reads `/v1/operations`, assets and currencies. Only
`BOOKED_BALANCE_CHANGED` legs count. A missing asset UUID can trigger
a lookup by ID for delisted holdings. BTC buys and sells (including savings plans) import
with the cash leg as exact `exchange_execution` pricing (`pricing_method =
"bitpanda_api"`), BTC deposits, withdrawals and rewards. With the wallet's
`asset_scope` set to `crypto` ([plan 24](../plan/24-crypto-assets.md)) it
imports the same for every other crypto asset, crypto swaps as two paired
`swap` rows, and fees in a third asset (BEST) as `fee` rows. Fiat-only
operations, other crypto in the default `bitcoin` scope, and metals, stocks
and ETFs in any scope are skipped and counted by ticker in the result's
`assets`; index trades, reversals, ambiguous fees and unknown types fail
safe. The result's `provider_balance` compares Bitpanda's own BTC
balance, read from the fetched history, with the wallet's book balance.
[Bitpanda](bitpanda.md) records the API, the full mapping, the balance check
and every refusal.

### Bitpanda CSV

```bash
kassiber wallets import-bitpanda --workspace W --profile P --file bitpanda-trades.csv
```

Imports the unchanged transaction history export. Buys, sells and both legs
of a Bitpanda Swap keep their exact cash amount, and a withdrawal's fee is
added to its amount. Deposits, withdrawals, rewards and transfers keep
usable market values from the CSV in the book currency. Reimporting the
file can fill missing prices. A plain `transfer` is held until the user
records what it was, even if priced. Use the CSV or the API sync for one
account, never both.
[Bitpanda](bitpanda.md#csv-export) records the layout, mapping and refusals.

### Bitvavo API and CSV

Rust backend only. The read-only API sync (`wallets sync-bitvavo`, a
View-only key in a `bitvavo` backend) and the transaction-history CSV
(`wallets import-bitvavo`, active custodial ledger in `full` mode) land in
one `bitvavo` wallet with one id per transaction, `bitvavo:<transaction id>`,
so importing both in either order keeps one record each; the CSV covers
history from before the key existed. Both follow the wallet's
`asset_scope`: in `bitcoin` scope, transactions without BTC are skipped and
counted by ticker in `assets`, and a BTC trade against another crypto asset
or a Convert with BTC is refused naming the scope command; in `crypto` scope
every crypto asset is kept, crypto-quoted trades and Converts as paired
`swap` legs. Buys and sells for fiat get exact `exchange_execution` pricing;
deposits, withdrawals, staking and affiliate rewards import unpriced;
fiat-only transactions are skipped. A withdrawal and its
`withdrawal_cancelled` credit book nothing (a kept fee books alone), and
transfers between Bitvavo accounts or from LiteBit import marked off chain
(`normalized_network` `internal`). Margin, loan and any type Kassiber does
not map refuse the whole import by name. The sync reports the BTC spot
balance as `reported_balance`; when the history has a BTC deposit or
withdrawal it then reads the BTC deposit and withdrawal histories, in the
same consented sync, for the chain txid (and payout address) of each
uniquely correlated row. A payout's address travels as `_kassiber_address`
from either source.
[Bitvavo](bitvavo.md) records the key setup, API, CSV layout, mapping and
every refusal.

### Bitstamp API and CSV

Rust backend only. The read-only API sync (`wallets sync-bitstamp`, a key
with only Account balance and User transactions in a `bitstamp` backend)
and the RFC 4180 transaction CSV (`wallets import-bitstamp`, active
custodial ledger in `full` mode) land in one `bitstamp` wallet with one id
per transaction, `bitstamp:<id>`, so importing both in either order keeps one
record each. Both follow the wallet's `asset_scope`: in `bitcoin` scope rows
without BTC are skipped and counted by ticker in `assets`, and a BTC trade
against another crypto asset is refused naming the scope command; in
`crypto` scope every crypto asset is kept, trades between two of them as
paired `swap` legs and a CSV fee in a third asset as a fee-only row. Buys
and sells for fiat get exact `exchange_execution` pricing; deposits,
withdrawals, transfers between Bitstamp accounts and referral rewards import
unpriced. Staking, conversions, derivatives and any undocumented type of a
kept asset refuse the whole import by name. The sync reports the account's
BTC balance as `reported_balance`. When the history has a BTC deposit or
withdrawal, the sync also reads Bitstamp's crypto transactions
(`/api/v2/crypto-transactions/`) and gives a row the chain txid
(`raw_json.txid`) and a withdrawal its destination
(`raw_json._kassiber_address`) when exactly one settled Bitcoin entry fits
it and fits no other row (2026-12-01); a key Bitstamp refuses them leaves
every row as before with a note ([Bitstamp](bitstamp.md#crypto-transactions)).
[Bitstamp](bitstamp.md) records the key setup, API, CSV layout, mapping and
every refusal.

### Bitfinex API and Reports CSV

Rust backend only. The read-only API sync (`wallets sync-bitfinex`, a key
with only read permissions in a `bitfinex` backend; a key that can write is
refused) and the Bitfinex Reports exports (`wallets import-bitfinex`, the
Reports zip or one CSV, active custodial ledger in `full` mode) share one
mapping and the ids `bitfinex:trade:<id>` and `bitfinex:movement:<id>`, so
both in one wallet keep one record each. BTC spot trades against USD, EUR,
GBP or JPY get exact `exchange_execution` pricing; completed BTC deposits
and withdrawals import unpriced with the on-chain txid in `raw_json`, margin
funding payments as `lending_interest`; transfers between the exchange and
funding wallets are skipped when both legs pair. Every other BTC ledger
entry must pair one-to-one with its trade, fee or movement; margin,
derivatives, other funding entries, BTC against another coin, unknown ledger
entries and anything ambiguous refuse the whole import by name. Kassiber
reads only BTC from Bitfinex: in `bitcoin` scope both name the other assets
they left out in `assets.unread` and `assets.next_step`; a wallet whose
`asset_scope` is `crypto` is refused (the sync before any request, the import at the first
row in another crypto asset). A
withdrawal without ledger entries requested before the ledger's first entry
keeps its movement fee, tagged `bitfinex-fee-unchecked`. Export with
the `YYYY-MM-DD` date format in UTC, all three exports in one zip.
[Bitfinex](bitfinex.md) records the key setup, API, CSV, mapping and every
refusal.

### Bitcoin.de API and CSV

Rust backend only. The read-only API sync (`wallets sync-bitcoinde`, a key
granted only showPermissions, showAccountLedger and showMyTrades in a
`bitcoinde` backend; a key that can write is refused) and the BTC account
statement CSV (`wallets import-bitcoinde`, `full` mode) share one mapping and
land in one `bitcoinde` wallet. BTC/EUR trades get exact `exchange_execution`
pricing at the euros that changed hands; deposits, payouts with their network
fee and affiliate, kickback and welcome credits import unpriced. Bookings
without a trade id are named by their second and running balance, which must
chain from zero in one order; imports are append-only, and a stored trade's
price never changes. Kassiber reads only BTC from Bitcoin.de: in `bitcoin`
scope the CSV skips another coin's statement or row and names it in
`assets.unread` and `assets.next_step`; a wallet whose `asset_scope` is `crypto` is refused (the
sync before any request, the CSV naming the coin). Unmapped types and
anything Kassiber cannot book exactly refuse the whole import by name. [Bitcoin.de](bitcoinde.md) records the key setup,
API, CSV layout, mapping and every refusal.

### Coinos API

Rust backend only. `wallets sync-coinos` reads the custodial coinos.io
account with its read-only token (a `coinos` backend, the token in `token`;
Kassiber decodes the token locally and refuses the main token, which can
spend, before any request) into one `coinos` wallet. Every payment is a BTC
`deposit` or `withdrawal` with no price: Lightning and BOLT12, Liquid,
internal, fund, ecash and balance-correction payments carry their rail in
`raw_json.normalized_network` and never link to an on-chain row by amount and
time; on-chain payments keep their txid and link by it. A receipt stores its
amount plus tip, a send its amount with the routing or network fee plus
Coinos's fee. Unconfirmed payments are counted in
`skipped.unconfirmed_payments` and read by a later sync; an unknown type or
an inexact amount refuses the sync by payment. Preimages, invoices, raw
transactions, memos and the counterparty are never stored, and there is no
provider balance. The same sync stores the account's invoices (amounts,
tip, status, fiat price derived from the rate, POS items, plain-text memo
and the payments that paid them) as source-neutral merchant evidence that
never changes a row (an invoice it cannot read is skipped with a warning,
never stopping the payments); `wallets merchant-evidence` lists them
([merchant invoices](coinos.md#merchant-invoices)). [Coinos](coinos.md)
records the token, requests, mapping and refusals.

### Binance API and Supplemental CSV

Use a key with **Enable Reading** only. Store the key in `token` and
the secret in `auth_header` (or `password`). The key test and each sync
check the current restrictions before any history read.

```bash
kassiber backends create binance-main \
  --kind binance --url https://api.binance.com \
  --token-fd 3 --auth-header-stdin 3<binance-key.txt <binance-secret.txt

kassiber wallets sync-binance \
  --workspace W --profile P --backend binance-main
```

The API sync reads only BTC, in either asset scope: BTC card buys, BTC
deposits, withdrawals and income/dividend rows, and BTC Convert orders against
fiat. All reads are signed `GET`s, bounded by the shared page, row and
one-hour limits:

| Read | Window and paging | Imported as |
| --- | --- | --- |
| `/sapi/v1/account/apiRestrictions` (first) | one request | confirms read access and refuses extra enabled permissions |
| `/sapi/v1/fiat/payments` (`transactionType=0`) | July 2017 to now, pages of `rows=500` with distinct IDs until the stable `total` is reached | completed BTC card buys, priced at the fiat paid; another coin's buy is counted in `assets.unread` |
| `/sapi/v1/capital/deposit/hisrec?coin=BTC` | 89-day windows (Binance allows less than 90) from July 2017, each paged by `offset` with `limit=1000` | settled BTC deposits (status 1, or 6: credited) |
| `/sapi/v1/capital/withdraw/history?coin=BTC` | as deposits, one read a little over six seconds apart (18,000 of the endpoint's 180,000 UID weight a minute) | completed BTC withdrawals (status 6), fee in BTC |
| `/sapi/v1/asset/assetDividend?asset=BTC` | 179-day windows, `limit=500`; Binance has no cursor, so a window that comes back full, or whose `total` is more than it returned, is read again as two halves, down to one minute | `income` (or `mining` when Binance says so), unpriced |
| `/sapi/v1/convert/tradeFlow` | 29-day windows, `limit=1000`, halved while `moreData` is true; one read a little over a second apart (3,000 of the account's 180,000 weight a minute) | `SUCCESS` orders between BTC and fiat: a buy or sell priced at the fiat side (Convert's price includes its fee); an order without BTC is counted in `assets.unread` |
| `/api/v3/account` (last) | one request | the spot account's BTC, `free` plus `locked`, for `provider_balance` and `reported_balance` (`scope: "spot_free_plus_locked"`) |

A sync therefore takes about six minutes, mostly pacing the withdrawal and
Convert reads; a faster scan would run into HTTP 429 part way through. A window that is still full at one minute fails closed
(`protocol_error`) rather than drop rows, and so does an answer without its
paging field (`total` for card buys and dividends, `moreData` for Convert).
Deposit and withdrawal statuses are read per direction from Binance's tables:
a pending, rejected or unconfirmed deposit (0, 2, 7, 8) and a withdrawal that
was not completed (0 to 5, or 7 for pending top-up) are left out, and a status
Binance does not document refuses the sync, naming the transfer. The Python
reference's words keep their reading where they name a settled transfer
(`success`, `completed`, and `credited` for a deposit), and so does a row
without a status. A deposit is dated by its `insertTime` in milliseconds and a
withdrawal by its `applyTime`, which Binance sends as `YYYY-MM-DD HH:MM:SS` UTC
text (a number of milliseconds is read too); any other text refuses the sync.
A Convert between BTC and another
coin is refused in either scope, naming the order: the API never books the
other coin, so the BTC leg alone would be a fiat-priced sale or purchase of a
swap. Import the Transaction History CSV into a `crypto`-scope wallet instead.

**Spot trades are not read.** Binance serves spot trade history only per
market (`/api/v3/myTrades?symbol=BTCEUR`) and has no read that lists the
markets an account traded; delisted markets disappear from its market list,
so no read could prove the trades complete. Every sync says so in
`assets.next_step` and names the Transaction History CSV export, Binance's
complete ledger. The `provider_balance` check compares the spot balance with
the book after the sync, so trades the API did not read show as a
`mismatch`; the spot balance leaves out Funding and Earn wallets.

Other coins are never imported from the API: a card buy or Convert order
without BTC is counted per coin in `assets.unread`. The deposit and withdrawal
reads name BTC, so other coins' transfers are not requested.

Binance deposit and withdraw history rows name the coin's transfer rail in
`network` (exact case; Binance sends it on every deposit and withdrawal). On
a BTC row in a Binance wallet:

- `"BTC"`, and `"SEGWITBTC"` (Binance's former native-segwit rail), is
  Bitcoin on chain; a withdrawal names its destination as
  `raw_json._kassiber_address` when Binance's `address` is a mainnet
  address;
- `"LIGHTNING"` is bitcoin off chain: the row imports marked
  `"normalized_network": "lightning"`, never links to an on-chain receipt,
  and its `address` and `addressTag` (the invoice, with its payment secret)
  are not stored (2026-12-01; [Lightning discard policy](lightning-opsec.md));
- a row naming no rail (an older payload) imports under its `txId` as
  earlier builds stored it, but nothing says it moved on chain: it gets no
  `raw_json.txid`, and custody gives it no chain identity, whatever its
  stored id type says;
- any other rail (a token network such as `BSC` or `ETH`, where BTC is a
  token of that chain) is not bitcoin: the row is left out and counted in
  `assets.other_network` and `assets.next_step` (the BTC still left or
  entered the account, so record it yourself and compare
  `provider_balance`; the desktop says so on the wallet), and the other rows
  import (2026-12-01; earlier builds refused the whole sync). Only the count
  is reported, never Binance's network text.

Every bitcoin rail counts as mainnet evidence, since Binance runs on mainnet
only: such a row imports into a mainnet or unbound book and is refused in a
test, testnet4, signet or regtest book; a wallet update and a book network plan read
stored rows the same way ([book networks](book-networks.md)). The stored raw
row keeps Binance's own value. For custody (2026-11-30), an on-chain row with
a 64-hex `txId` is Bitcoin on chain in that transaction, so a withdrawal or
deposit that is exactly the owned outputs links to the owner's wallet
([exchange withdrawals](custody-resolution.md#exchange-withdrawals-that-name-their-txid));
a transfer between Binance accounts (`transferType` 1, whose `txId` reads
"Off-chain transfer ...") never does. Every row on a bitcoin rail books on
mainnet, so an on-chain row without a txid is no longer held for its
network: it [links by amount and time](custody-resolution.md#exchange-movements-without-a-txid)
or books as a presumed disposal or acquisition.

A deposit or withdrawal is stored under Binance's own movement `id`, as
rotki reads it, and an on-chain one also names its txid as `raw_json.txid`
(2026-12-01): two movements Binance paid out (or credited) in one
transaction are two rows. Without an `id`, a row is stored under its
`txId`; a txid-shaped one of a Lightning row is stored as `binance:<txId>`,
so a Lightning payment hash is never stored as a txid. Earlier builds stored a movement under its
`txId`, so two equal movements of one transaction became one row. Inside the
sync's write, a fetched movement keeps the identity of a row stored that way
(same txid, direction and asset) whose raw row names the same movement `id`,
or, stored without one, the same `amount`, when exactly one such row could
be it; two such rows refuse the sync, naming the transaction, rather than
guess, and a stored row answers for one movement only. The row learns
`raw_json.txid` unless a custody review anchors it; the other movement of
the transaction, which the book never held, is stored under its own id.
After "Reset book data" only such a row's pending reset reservation remains
(no raw row): a fetched movement of the same txid, direction and asset whose
amount is exactly the reservation's takes the txid back, so the re-sync
reclaims the old transaction id and the note, metadata and decisions kept
with it bind again; two such reservations refuse the sync like two stored
rows (2026-12-03, as Coinbase's re-sync does). A reservation keeps no
movement `id`, so when two fetched movements of that txid, direction and
asset have its amount, neither takes it back: both keep Binance's own ids
and the reservation stays pending, rather than the response order deciding
which movement inherits the old note and decisions.

### Binance Transaction History CSV

Binance's Transaction History export (Orders → Transaction History → Export,
all statements; Binance limits one file to a year) is the account's complete
ledger: one row per balance change of every Binance wallet, spot trades
included. Import each file unchanged into a Binance wallet without a backend:

```bash
kassiber wallets create --workspace W --profile P --label "Binance" --kind binance \
  --config '{"source_format": "binance_history_csv"}'
kassiber wallets import-binance-history --workspace W --profile P \
  --wallet Binance --file /path/to/binance-transaction-history.csv
```

Keep the required columns `User_ID,UTC_Time,Account,Operation,Coin,Change,Remark`
in that order, with `UTC_Time` a `YYYY-MM-DD HH:MM:SS` UTC time. Keep one Binance user
per wallet. The importer checks `User_ID` within the export and against
earlier Binance Transaction History rows linked to their import runs
that still have a readable `User_ID`. Check the account yourself for
older imports missing that link or ID. It goes through the
[exchange contract](exchange-contract.md): every asset is read, and the
wallet's `asset_scope` filters events before their operation is read, so an
operation Kassiber does not map in another coin never stops a `bitcoin`
wallet; it is counted in `assets.skipped`.

| Operations | Imported as |
| --- | --- |
| `Buy`, `Sell`, `Transaction Buy/Spend/Revenue/Sold/Related`, `Binance Convert`, `Large OTC trading`, `Small Assets Exchange BNB`, with `Fee`/`Transaction Fee` rows | one trade per second and account (several fills of one side of one pair summed): against fiat a buy valued at the fiat spent plus a fiat fee, or a sale valued at the fiat received net of it; between two coins two `swap` legs sharing a `swap_ref`; a fee in the received coin is netted from what arrived; a fee in a third coin is its own fee-only row where the scope keeps that coin and counted in `assets.skipped` where not. The scope filters a trade by the coins it trades, never by its fee: a BTC trade that pays its fee in BNB imports in the `bitcoin` scope with the BNB counted, and another coin's trade that pays its fee in BTC books only that BTC fee-only row there, the same row the `crypto` scope books next to the trade |
| `Deposit`, `Withdraw` | wallet movements (a withdrawal's change is what left the account); a BTC row's `Remark` marks it, below |
| Simple Earn, savings, staking, Launchpool, airdrop, distribution, referral and cashback credits | `income` (`Super BNB Mining`, `Pool Distribution`: `mining`), unpriced |
| moves between Binance wallets and into or out of Earn, savings and staking | skipped when each debit has a credit of the same user, coin, second and amount in the export (the coin stays the user's); a side without its match refuses by name |
| `Fiat Deposit`, `Fiat Withdraw` | skipped: fiat is not a holding |

A second whose trade rows are not one pair (one coin out and one in), a
second that buys and sells the same coin (the export does not say which rows
belong together, so they are never netted), a margin, futures, isolated or
options account or operation, a P2P trade (paid outside Binance), an
operation not listed, a row whose BTC change is finer than a millisatoshi (or
another coin's finer than its stored units), checked row by row before rows
are summed, and a row that moves the other way than its operation are
refused, naming the row. The export has no ids: each record's identity is
the row's own time, account, operation, coin and change (`binance:csv:...`,
a trade by its pair), numbered for identical rows, so importing the same file
or an overlapping one again adds nothing. Because those identities cannot be
matched to the API's, an export is refused in a wallet that syncs the Binance
API or holds rows of another Binance source (an API sync, also one run with
an explicit `--backend` that left the wallet's configuration empty, or a
supplemental CSV), and an API sync in a wallet that holds the export's rows.
The check reads the wallet's stored rows inside the import's write.
A wallet configured for `binance_history_csv` also refuses an API key or
sync while empty. For a single Binance account use the complete export
on its own. Importing overlapping API history in another wallet would
duplicate activity.

The export has no rail, fee or address column, only a free `Remark`. A BTC
`Deposit` or `Withdraw` takes the shared row markers custody reads from its
remark (2026-12-01):

- a withdrawal remarked "Withdraw fee is included" (Binance's wording, any
  case; rotki's and BittyTax's fixtures use it) debited the gross amount
  with no fee row: `"_kassiber_fee_included": true`, the amount stored as
  the gross debit and the fee as 0, for custody to take the fee from the
  receipt it matches;
- a remark naming Lightning (`"normalized_network": "lightning"`), a move
  inside Binance ("Internal transfer", "Off-chain transfer", "Binance Pay":
  `"internal"`), or a token standard (BEP20 or BSC: `"bsc"`, BEP2: `"bnb"`,
  ERC20: `"eth"`) moved no bitcoin on chain and never links to an on-chain
  receipt.

A row with a plain remark stays unmarked and is read as an on-chain
movement: the statement cannot tell a Lightning, token or internal payment
whose remark names none of these from one on chain, so such a row can
still link to an unrelated on-chain receipt of exactly its amount and time.
Binance's funding export (with `Network` and `TXID`) is not read yet.
Importing the export again marks the rows an earlier build stored without
the markers, unless a custody review anchors them.

Supplemental Binance CSV import currently supports:

- autoinvest BTC rows funded by fiat (`binance_supplemental_csv`) as exact
  execution evidence
- BTC dividend/mining-style rows as income without exact fiat pricing

In a wallet import these three formats (Coinfinity, Ledger Live, Binance
supplemental CSV) follow the wallet's `asset_scope`
([plan 24](../plan/24-crypto-assets.md)): the default `bitcoin` scope counts
each row of another crypto asset in the result's `assets.skipped` and names
the command that keeps them; the `crypto` scope imports it as that asset.
A row whose asset is not a crypto asset (a fiat code, a Bitcoin unit such as
`SATS`) is refused, and every refusal names its row.

Earlier builds left some rows out of a `bitcoin`-scope import without a word;
they now stop the import in either scope, naming the row: a Coinfinity row
whose `Type` is neither `buy` nor `sell`, a Binance dividend row paid in a
fiat code (`EUR` cashback), and a Binance autoinvest row whose base symbol and
amount suffix name different assets (`ETH` and `SOL`).

In the `crypto` scope a Ledger Live row of another asset with no amount but a
fee (a token send's gas, a failed transaction, a contract call) is refused,
because the export does not say what it moved or which asset paid; a BTC row
like it is still skipped.

ID-less autoinvest and dividend rows use their economic tuple plus the count
of identical occurrences within the file. Prepending newer rows to a cumulative
export therefore preserves the earlier rows' identities while keeping genuine
identical repeats. Coinfinity, Pocket Bitcoin and Ledger Live use the same
rule for their ID-less fallback rows; explicit provider and chain ids retain
their identity. Mutable notes and labels do not participate in these keys.
Old positional IDs are recognized from their stored raw rows without rewriting
them, including excluded/reviewed evidence. Existing excess copies across import
batches block reports as `synthetic_import_duplicate_review_required` until the
user reviews the exports and either excludes the duplicate rows or confirms
through the review workflow that every row is a distinct trade. The same hold
applies when a newer import's row takes the place of a copy the user excluded
(confirming distinct trades then counts that excluded trade again through the
new row), and when identical rows that all predate import batches were stored in
different seconds. Only rows stored in the same second count as one pre-batch
export, so one old import that crossed a second boundary is also held; that known
false hold costs one confirmation and never merges rows. Imports are ordered by
a stored insertion sequence, not their one-second timestamp. See
[identity compatibility](database-compatibility.md#id-less-csv-identity-compatibility).

```bash
kassiber wallets import-binance-supplemental \
  --workspace W --profile P \
  --file /path/to/binance-supplemental.csv
```

Crypto-funded Binance autoinvest rows (funded by USDT, FDUSD or another
coin) are swaps and fail validation, naming the row; record both legs in a
`crypto`-scope wallet with the generic CSV/JSON import and a shared
`swap_ref`, since the generic ledger refuses another asset's cash leg. DALI's Pionex, Nexo,
BlockFi, and Trezor-family plugins are deferred for Kassiber: they are
obsolete, altcoin-heavy, or add less value than descriptor/wallet sync plus the
generic ledger for BTC-side edge cases.

## BIP329

Kassiber stores imported BIP329 records once per active profile, deduplicated by
record type and reference. Re-importing the same reference updates the stored
label metadata instead of creating a second wallet-scoped copy. The importer
accepts `tx`, `addr`, `pubkey`, `input`, `output`, `xpub`, and `spscan`
records, preserves unknown JSONL fields, and adds a small
`kassiber.wallet_match` extension so exact/ambiguous/unmatched ownership
decisions can round-trip.

Preview before applying:

```bash
kassiber metadata bip329 preview --file /path/to/labels.jsonl
```

The preview reports exact matches, ambiguous matches, unmatched records,
duplicates, conflicts with existing BIP329 rows, and transaction-tag effects.
Import remains profile-wide and stores every valid BIP329 record, but only exact
transaction matches are projected into Kassiber tags by default. Ambiguous
transaction labels are preserved for export/review and skipped unless the CLI
caller explicitly opts in:

```bash
kassiber metadata bip329 import --file /path/to/labels.jsonl
kassiber metadata bip329 import --file /path/to/labels.jsonl --apply-ambiguous
kassiber metadata bip329 list
```

Exports can replay stored BIP329 rows, synthesize wallet-readable transaction
labels from Kassiber metadata, or combine both. Profile-wide export includes all
stored rows. Wallet-scoped export includes only rows Kassiber can tie to the
chosen wallet with deterministic ownership; ambiguous and unmatched stored rows
are excluded rather than guessed.

```bash
kassiber metadata bip329 export --mode stored --file /path/to/export.jsonl
kassiber metadata bip329 export --mode synthesized --wallet coldcard --file /path/to/coldcard-labels.jsonl
kassiber metadata bip329 export --mode all --file /path/to/book-labels.jsonl
```

Synthesized labels are human-readable wallet context first. Kassiber may include
standard optional BIP329 fields such as `time`, `value`, `fee`, and `rate` when
they come from local transaction metadata, plus a namespaced `kassiber` object
for Kassiber-aware round trips. Third-party wallets can ignore unknown fields
and still ingest the JSONL as normal BIP329 labels. BIP329 files are sensitive:
they can expose txids, addresses, xpub/silent-payment scan material, labels, and
intent.

## Metadata and attachments after import

The canonical interface for per-transaction bookkeeping is `metadata records`:

```bash
kassiber metadata records list --wallet coldcard --has-note --limit 50
kassiber metadata records get --transaction <TRANSACTION_ID>
kassiber metadata records note set --transaction <ID> --note "Cold storage move"
kassiber metadata records tag add --transaction <ID> --tag tax-lot
kassiber metadata records excluded set --transaction <ID>
kassiber metadata records history list --transaction <ID>
kassiber metadata records history activity --source ai_tool
```

Metadata edits from the CLI, desktop, and approved AI tools write append-only
history in the same local database transaction as the actual change. No-op
saves do not create history rows, and `metadata records history revert` records
an undo as a new forward edit rather than modifying the old event.

For raw transaction ranking, sort in Kassiber before applying `--limit`:

```bash
# largest inbound and outbound rows
kassiber --machine transactions list --direction inbound --sort amount --order desc --limit 10
kassiber --machine transactions list --direction outbound --sort amount --order desc --limit 10
# smallest outbound rows
kassiber --machine transactions list --direction outbound --sort amount --order asc --limit 10
```

Machine output includes `has_more` and `next_cursor` when the matching row set
continues beyond the current page.

Attachments can be added after import:

```bash
kassiber attachments add --transaction <ID> --file /path/to/receipt.pdf
kassiber attachments add --transaction <ID> --url https://example.com/receipt
kassiber attachments rename <ATTACHMENT_ID> --label "Accountant approval"
```

File attachments are copied into Kassiber's managed attachment store. URL
attachments are stored literally and are not fetched. Kassiber shows a display
label derived from the URL, which you can edit without changing the URL target.

## Workbooks as evidence

Run `kassiber --machine wallets identify --workbook records.xlsx` against
the selected book. This is a local read. It accepts XLSX, XLSM and delimited
text. The older `--csv` option reads text only. Use `--scan-to-index` to
control offline derivation. Network verification cannot be combined with
`--workbook`. For another page pass the `workbook_summary.next_offset` as
`--workbook-offset`. The match, key and link result lists may overlap across pages when one
reaches its size limit first. Deduplicate by identifier or key reference.

For Excel files that declare the workbook type by extension, Kassiber
locates the workbook through the package's internal Office document
relationship. The manifest describes sheets, hidden state, ranges,
suggested tables and unread features. The chat inspector can also show
bounded row windows with stored values, formulas, cached results, comments
and link references.
Continue with `next_start_row` when a window is truncated. If a single
row spans pages, also pass `next_evidence_offset` as `evidence_offset`
to continue that row's links and comments.
Links covering multiple cells retain their full range. To save one as a
reference, select a single cell whose row identifies the book transaction.
An extended public key with a derivation suffix requires a complete output
descriptor before Kassiber can plan a wallet for that branch.
The workbook reader withholds Liquid descriptors and SLIP77 blinding keys
before looking for transaction IDs. It does not propose a wallet from a
key nested inside a Liquid descriptor.
Formulas and macros never run. No links are opened. Only recognized
explorer hosts supply identifiers through named routes and query parameters.
Private link targets and the cells used to assemble them stay local.
The inspector marks hyperlink formulas without showing their operands.
It follows relative and absolute cell references in shared Excel formulas
and can hide direct cell references in an unresolved concatenation. If a
link target reads another formula's result or its source cells cannot be
identified safely, the reader refuses the workbook before sharing data. For
links assembled from private cell values, use the workbook tools. Raw chat
ledger previews and copies are disabled for these files. The matcher compares
transaction identifiers, addresses and Lightning payment hashes to local
records and includes related quarantine and custody information. A date
and amount can suggest a candidate. A key deriving an address in the file
does not establish that the user owns it. Wallet plans show the destination
account and check for duplicate branches and fixed addresses. The offline
address search is bounded. An address outside the scan can remain undetected.
A match does not clear a hold, assign cost basis or establish payment of
an invoice.

For a real ledger below a title or on a later sheet, chat can pass `sheet`,
`columns_row` and `last_row` (one-based) to analysis and import. Inspect
`non_entry_rows_guess` before choosing `non_entry_rows` (`skip` or `import`).
Subtotals, opening balances, EA summaries and balance sheets require review.
Recognized dates and transaction identifiers suppress balance and subtotal
guesses. When a date column is mapped or inferred, only that column is
checked for compact dates such as `20250102`. This heuristic can miss
unfamiliar formats. Check the proposed
skips against the source rows and review dated balances before importing.
A plan binds the selection, file hash, book inputs and simulated effects.
Use the normal import batch rollback for an applied ledger import.
