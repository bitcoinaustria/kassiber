# Database compatibility fixture matrix

The product registers the [upgrade restore point](privacy-and-security.md#upgrade-restore-points)
service at startup. The migrating open checks project and database identity,
unlocks if encrypted and uses the existing pending-work check (layout,
required audits and data cleanup) and in-memory rehearsal. A pending
migration requires a local point in the original encryption mode. The check
includes the default-only repair of `source_funds_links` and the data checks
of the opening gate, so converting only rows also needs a point. A version
change alone needs no copy or version marker. The database copy must reopen
and pass integrity checks before migration. The migrated database must pass
schema, project binding and integrity checks before normal rotation. The file
`upgrade-checkpoints/.unverified` marks a migration that has not passed them.
Later opens repeat the integrity check while it exists. Recovery
metadata records the pre-migration schema fingerprint. No new table is required.

Journal calculation version 11 enforces the maximum cached rate age.
Previously stamped journals require a rebuild, even if a version 10 writer
processed the book after upgrade. The one-time `cached-rate-age-v1` check
clears processing markers and requires version 11 for processed books with
potentially expired, future or undated active cache prices. It uses each
book’s limit, with a default of 1,440 minutes.
SQLite checks the timestamp boundaries conservatively. Journal processing
checks the precise instants. The settings keys `tax.rate_age.profile.<id>`,
`tax.history.profile.<id>` and `tax.variants.profile.<id>` require no new
columns. The age limit follows a same-country copy and network partition.
Policy history and saved comparison revisions stay with the original book.
A reset that keeps decisions preserves them. A full data wipe deletes
them, while the active settings survive.

Remembered column matchings use the settings key
`import.table_match.profile.<id>`, with no new table or column. Older builds
ignore it. It moves with a separated book. A full data wipe and deleting the
book remove it.

The settings key `import.holds.profile.<id>` keeps, for each row an import held
for review, the transactions it may repeat. It follows the same rules. An older
build ignores it, so including a held row there does not set the other one
aside.

The one-time
`wasabi-owned-legs-v1` audit marks processed books with active Wasabi
history on descriptor or xpub wallets stale for a rebuild. The check uses
the existing coin inventory and adds no columns.

If you may need to return to an earlier Rust build, back up the database
before opening it with this version. Opening an affected database or
processing a qualifying book can commit the Wasabi audit. Earlier builds
that do not recognize it then refuse the entire database, including other
books in it. Use a build that recognizes the audit to keep later edits.
Restoring the pre-upgrade backup loses changes made after that backup.

This matrix defines the database-upgrade stop state for the custody-lineage
overhaul. “Tested” means an automated test opens the fixture with current code
and asserts the resulting behavior, not merely that schema creation succeeds.

| Compatibility concern | Before PR #432 (`5d232097`) | Before PR #435 (`16b7bdc1`) | Current schema | Deliberate compatibility rule |
| --- | --- | --- | --- | --- |
| Database integrity and current schema open | Tested: exact historical database, `PRAGMA integrity_check`; the upgrading connection reads `journal_custody_projection_relations` and a reopen changes no schema object | Tested: independent exact historical database, same single-open checks | Tested by fresh/current migration acceptance | Opening must be idempotent and must not reinterpret authored economics. The first open leaves a complete schema; it must not rely on a second open to repair it. |
| Manual transfer pairs | Tested: row, source, policy and amount survive | Tested: same | Tested end-to-end in `test_custody_migration_acceptance.py` | Explicit reviewed pairs survive. Graphless same-txid rows do not acquire equivalent authority automatically. |
| Conflicting custody components | Tested: both authored-active revisions survive and both remain ineffective | Tested: same | Tested with concurrent active revisions in `test_custody_migration_acceptance.py` | Conflicts fail closed; migration never picks a winner or silently supersedes a revision. |
| Samourai/Whirlpool missing-wallet gap | Tested: 10 BTC outbound and 9.9 BTC return remain a review candidate | Tested: same | Tested by the flagship full/missing Whirlpool variants | A likely bridge may block provisional tax output, but only explicit review carries basis. |
| Missing descriptors | Tested: Samourai metadata and transactions survive; no descriptor or policy epoch is invented | Tested: same | Tested by Samourai import and observer-boundary suites | Kassiber can identify incomplete observation and custody gaps. It cannot attest that every wallet was imported. Resync/re-import is required for authority. |
| Saved/filed reports | Tested: legacy journal rows survive and filed snapshots remain empty | Tested: same | Tested: saved/filed snapshots, impacts and immutable post-rebuild resolutions | Old journal/export activity is not retroactively called “filed.” Only an explicit filed assertion has that meaning. |
| Removed device-sync records | Tested: `sync_*` tables are dropped once with a `device-sync-removal-v1` audit of event and open-conflict counts; authored rows keep their values and uncommitted legacy active components remain ineffective | Tested: same | Tested: fresh books create no `sync_*` objects and the removal step only probes `sqlite_master` once applied | Device sync was removed (plan 19). Authored rows are never deleted; unused `transaction_edit_events.sync_*` columns stay in older books and are omitted from partitions. Missing modern evidence commitments are not reconstructed from mutable current rows. |
| Journals built before the pre-arbitration custody holds | Not applicable | Not applicable | Tested in `test_wages_semantic_migration.py` | `custody-fail-closed-holds-v1` marks every processed book stale once, so the next (automatic) rebuild applies the unscoped, fan-out, pending and replaced-spend holds. Retained journals and evidence are unchanged until then. |
| Journals that read a price as another currency | Not applicable | Not applicable | Tested in `test_price_currency_mismatch.py` | `price-currency-mismatch-hold-v1` invalidates, once, every processed book with an active priced transaction whose currency is not the book's, and requires calculation semantics version 10 of it, so the next rebuild holds those rows as `price_currency_mismatch` ([quarantines](tax.md#quarantines)). Other books keep their journals; the version 10 upgrade still required a rebuild of earlier stamped journals. |
| Austrian disposal regimes | Not applicable | Not applicable | Store semantics migration tests | Opening an Austrian book records the wallet-disposal migration. Processed Austrian profiles with retained disposals or fees require reprocessing through an input-version increment. The audit and invalidation commit together. |
| Journals built through RP2 | Not applicable | Not applicable | Tested in `test_wages_semantic_migration.py` | `kassiber-tax-engine-v1` marks every processed book stale once, so the next (automatic) rebuild uses Kassiber's own [tax engine](tax-engine.md) at one fixed decimal precision. Retained journals, evidence, and filed snapshots are unchanged until then. |
| Pair components authored before observed-fee separation | Not applicable | Not applicable | Tested against an exact `c0a015de` book: the frozen Python migration in `crates/transfers/tests/legacy_migrations.rs` (plaintext and SQLCipher, interrupted invalidation and repeat opens) | `custody-legacy-pair-fee-review-v1` audits counts and marks affected journals stale once. A source below the complete observed debit with a `reviewed_residual:network_fee` allocation fails validation with `legacy_pair_fee_allocation_review_required`. The immutable component stays visible for revision; migration does not reinterpret its fee or suspense. Audit and invalidation roll back together. |
| Binance BTC rows on the `BTC` rail booked as a disposal and a new buy, or held | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` and `crates/journals/tests/exchange_split_payout.rs` | `binance-onchain-scope-v1` invalidates, once, every processed book with an active Binance BTC row on the `BTC` rail, so the next rebuild books its [exact txid moves](custody-resolution.md#exchange-withdrawals-that-name-their-txid) and holds the rest; no audit row in other books and no semantics bump ([exact exchange withdrawals](#exact-exchange-withdrawals)). |
| Binance BTC rows on the `SEGWITBTC` or `LIGHTNING` rail held, or rows naming no rail given a chain identity | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` | `binance-bitcoin-rails-v1` invalidates, once and under its own name (so a book `binance-onchain-scope-v1` already rebuilt rebuilds again), every processed book with such an active Binance BTC row; no audit row in other books and no semantics bump ([exact exchange withdrawals](#exact-exchange-withdrawals)). |
| Coinbase BTC rows held for their `network` object | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` and `crates/journals/tests/exchange_amount_time.rs` | `coinbase-network-scope-v1` invalidates, once, every processed book with an active Coinbase BTC row keeping Coinbase's `network` object or naming a Coinbase user, account or email, or an active Coinbase movement stored unsettled or with a stated network fee, so the next rebuild scopes it to mainnet, keeps moves inside Coinbase off chain and holds a known-wrong movement for repair; no audit row in other books and no semantics bump ([Coinbase network objects](#coinbase-network-objects)). |
| Platform rows without a txid booked as a disposal and a new buy | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` and `crates/journals/tests/exchange_amount_time.rs` | `exchange-amount-time-v1` invalidates, once, every processed book with an active platform BTC movement row without a txid beside an observed BTC row of another wallet, so the next rebuild applies the [amount-and-time links](custody-resolution.md#exchange-movements-without-a-txid); no audit row in other books and no semantics bump ([exchange movements without a txid](#exchange-movements-without-a-txid)). |
| Exchange links before the hardening (txid rows of platforms outside the txid list held, notes deciding the rail, no named-address veto) | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` and `crates/journals/tests/exchange_amount_time.rs` | `exchange-link-hardening-v1` invalidates, once, every processed book with an active platform BTC row beside an observed BTC row of another wallet, also one `exchange-amount-time-v1` already rebuilt; no audit row in other books and no semantics bump ([exchange link hardening](#exchange-link-hardening)). |
| Platform rows beside a file-imported own-wallet row or a second platform account booked as a disposal and a new buy | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` and by opening a processed book in `crates/journals/tests/exchange_recorded_counterpart.rs` | `exchange-recorded-counterpart-v1` invalidates, once, every processed book with an active platform BTC movement row beside another wallet's active BTC row that no backend observed, so the next rebuild applies the [recorded counterparts](custody-resolution.md#recorded-counterparts); no audit row in other books and no semantics bump ([recorded exchange counterparts](#recorded-exchange-counterparts)). |
| BTCPay Bark on-chain rows held under the exchange rules' exact cases (own-wallet funding, split sends, platform and file-imported counterparts) | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` and `crates/journals/tests/bark_parity.rs` | `bark-custody-parity-v1` invalidates, once, every processed book with an active Bark on-chain principal row, so the next rebuild applies the [Bark links](custody-resolution.md#exchange-withdrawals-that-name-their-txid); no audit row in other books and no semantics bump ([BTCPay Bark on-chain settlements](#btcpay-bark-on-chain-settlements)). |
| Gap bridges and pairs whose owner-attested network fee replaced the source row's own miner fee | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` and `crates/custody/tests/projection_cases.rs` | `reviewed-residual-network-fee-v1` invalidates, once, every processed book with an active component whose `reviewed_residual:network_fee` leg comes from a source row that records a miner fee, so the next rebuild books both fees; no audit row in other books and no semantics bump ([attested network fees beside the miner fee](#attested-network-fees-beside-the-miner-fee)). |
| Rows whose journals took another price than their stored total: sends whose amount includes the fee, and exchange trades with a market rate beside the total | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` and `crates/kassiber/tests/fee_reading_parity.rs` | `stored-total-prices-v1` invalidates, once, every processed book with such an active row, so the next rebuild takes the price the total sets; no audit row in other books and no semantics bump ([prices set by a stored total](#prices-set-by-a-stored-total)). |
| Platform Lightning payouts or deposits booked as a disposal and a new acquisition beside the owner's Lightning wallet row naming the same payment hash | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` and `crates/journals/tests/exchange_lightning.rs` | `exchange-lightning-hash-v1` invalidates, once, every processed book with an active platform BTC row naming a 64-character payment hash that an active row of another wallet names too, so the next rebuild applies the [exchange Lightning links](custody-resolution.md#exchange-lightning-payments); no audit row in other books and no semantics bump ([exchange Lightning payments](#exchange-lightning-payments)). |
| Payments between two of the owner's own Lightning wallets (Bark, BTCPay Lightning ledger, LND, Core Lightning, Phoenix, NWC) booked as a disposal and a new acquisition, and BTCPay ledger or Bark hashes trusted from the wallet's configuration alone | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` and `crates/journals/tests/exchange_lightning.rs` | `own-lightning-hash-v1` invalidates, once, every processed book with active BTC rows of two wallets naming one 64-character payment hash, so the next rebuild applies the [own-wallet payment-hash links](custody-resolution.md#exchange-lightning-payments) and the row-bound BTCPay provenance; no audit row in other books and no semantics bump ([own Lightning payments](#own-lightning-payments)). |
| Journals built with a random same-time lot order | Not applicable | Not applicable | Tested in `test_lot_order_determinism.py` | `same-time-source-order-v1` requires calculation semantics version 8 of every processed book, once, so the next (automatic) rebuild orders same-time rows by the [source order](tax.md#same-time-order). Input markers, retained journals and filed snapshots are unchanged until then. |
| Ancient REAL BTC to INTEGER msat rebuild | Tested with a focused legacy transaction/holdings fixture | Same migration path | Not applicable to a fresh current database | Amounts convert exactly and all later transaction metadata columns survive the rebuild. |
| Credentials repeated in stored error text | Not applicable | Not applicable | Tested in `test_credential_echo.py` and `test_rust_store_migrations.py` | `stored-error-credentials-v1` withholds, once, every credential the book holds from the freshness, BTCPay store-sync, Lightning-sync and AI provider-check error columns; JSON columns are rewritten compactly. Python and the Rust store's migrating open produce the same bytes and audit. A credential no longer in the book cannot be recognized ([credential echoes](credential-echo.md)). |
| Removed general-ledger storage (`gl_*`) | Not applicable | Not applicable | Tested in `test_legacy_ledger.py` and, on a book the last ledger revision wrote, `crates/kassiber/tests/black_box/legacy_ledger.rs` | New databases get no `gl_*` objects. If every leftover table is empty, opening drops the ledger's `external_documents` triggers and then its tables; otherwise tables and triggers stay intact, the read-only probe writes nothing, and book deletion, reset, and partition fail with `legacy_ledger_present` until an explicit `kassiber maintenance purge-legacy-ledger --confirm`. |
| Kept reset decisions (`book_reset_transactions`, `book_reset_parked_rows`) | Not applicable | Not applicable | Tested in `test_book_reset_keeps_decisions.py` | Created empty by the base schema on every open; no audit or input-version bump. Only "Reset book data" writes them and only an import, the wipe, or a wallet/book delete removes rows. A book without rows builds exactly as before. See [book reset](book-reset.md). |
| A book's own tax calendar (`settings` key `tax.calendar.profile.<id>`) | Not applicable | Not applicable | Tested in `crates/setup/tests/book_settings.rs` and `crates/custody` (`a_books_own_calendar_reaches_the_engine_only_when_chosen`) | No schema object: a JSON value `{"tax_year_start": "MM-DD", "timezone": "Area/City"}` beside the book's other per-book settings, written only by a book settings change and only with what differs from the country's calendar. A book without the key, every existing one included, keeps its country's calendar, its engine requests and its stored rows. A setting the country no longer allows (or that cannot be read) fails closed where the calendar is computed with (journal processing and every report reader), while the book's settings and `profiles get` still open and report it as `calendar_invalid`; a `default` reset of `tax_year_start` and `timezone` through `profiles configure` / `ui.profiles.update` repairs it (marking the journals stale), and a region switch or any other `profiles set` change drops it. A network partition export copies the key with the book; deleting a book set removes its books' keys. See [book settings](tax.md#book-settings). |
| Tax-year readers of books whose year does not start on 1 January (every existing United Kingdom book) | Not applicable | Not applicable | Tested in `crates/reports` (`readers_cut_a_books_own_tax_year_and_keep_every_other_cut`, `snapshots_cover_the_books_own_tax_year`) and `crates/workspace` (`realized_tax_year_to_date_reads_instants_in_any_offset`) | No schema object and no migration: stored journals and snapshots keep their bytes, but what a UK book's year labels mean changes. Its readers cut the 6 April year the engine's `journal_tax_summary.year` already used, instead of the calendar year in London: tax summary, review figures and tax-year list, capital-gains CSV, year handoff (`tax_year` "2024" is 2024-04-06 to 2025-04-05), cross-check, export ranges, desktop gains view, Overview realized figure, and the period of a saved or filed report's summaries. A snapshot saved before keeps its calendar-year summaries, so an impact check of it compares those with its tax year's figures and reports the difference (`review_required` when filed); a new export records the tax-year figures. Calendar-year books are unchanged. See [tax years](tax.md#tax-years). |
| Bank statement evidence (`bank_statement_imports`, `bank_statement_lines`, `bank_statement_line_decisions`) | Not applicable | Not applicable | Tested in `crates/store/src/optional.rs` and `crates/transactions/tests/bank_statements.rs` | Opt-in, not in the base schema: the first statement import creates the tables and indexes of `crates/store/fixtures/optional-schema.json` inside its own write transaction, so a book that never imports a statement keeps the manifest layout byte for byte and no upgrade touches it. Once one exists the whole set is expected exactly; a partial or drifted set fails the structural gate. The set was never released before its current form, so books written by intermediate development builds of this feature are not migrated. No audit or input-version bump. Only a statement import, its rollback, and accept/reject decisions write them; no journal, balance or report total reads them. Decisions name purchases by id without a foreign key, so after "Reset book data" a re-observed purchase that gets its old id back binds again; a decision naming a missing purchase is inert. See [bank statements](bank-statements.md). |
| Booked bank payments (`transactions.pricing_method` `p2p_payment`, `p2p_trade` in review receipts) | Not applicable | Not applicable | Tested in `crates/kassiber/tests/black_box/bank_payments.rs` | No schema object and no migration. A booking is an ordinary kind and price edit; its reference `Bank payment <day> <amount> <currency>[ line <id>]` names the payment. Older builds keep the type and price and show them as typed by the owner. They do not know that the payment is used. |
| Bisq trade holds (`provider_trade_holds`, opt-in) | Not applicable | Not applicable | Tested in `crates/store/src/optional.rs` and the wallet import tests | Created only by the first Bisq import that holds a trade, inside its write transaction; books without a hold keep exactly the manifest's layout. No audit, input-version bump, or semantics bump: writing a hold invalidates the book's journals. Older Rust builds refuse a book with the table; the released Python app (v0.22.78) opens it and ignores the holds, like every correction since its release (see [opt-in schema groups](#opt-in-schema-groups)). |
| Merchant evidence (`merchant_evidence_records`, `merchant_evidence_links`, opt-in) | Not applicable | Not applicable | Tested in `crates/store/src/optional.rs`, `crates/wallets/src/file_import/exchange_api/tests/coinos_invoices.rs` and `crates/setup/tests/networks.rs` | Created only by the first Coinos sync that reads an invoice, inside its write transaction; books without one keep exactly the manifest's layout. No audit, input-version or semantics bump and no journal invalidation: the records are evidence no journal, custody decision or report reads, and they name rows by external id, not transaction id. Kept by "Reset book data" like BTCPay provenance and deleted by "Wipe everything" ([book reset](book-reset.md)); deleting the wallet or the book deletes them through the foreign keys; a network partition refuses a book that has them. Older Rust builds refuse a book with the tables; the released Python app (v0.22.78) opens it and ignores them (see [opt-in schema groups](#opt-in-schema-groups)). |
| BTCPay wallet coins (`btcpay_coin_reads`, `btcpay_coins`, opt-in) | Not applicable | Not applicable | Tested in `crates/store/src/optional.rs`, `crates/setup/src/projects/separate.rs` and `crates/kassiber/tests/btcpay_coins.rs` | Created by the first sync of a BTCPay store's on-chain wallet, inside its write transaction; other books keep exactly the manifest's layout. No audit, input-version or semantics bump and no journal invalidation: the rows are shown and never read as evidence ([coins](backends.md#coins-of-a-btcpay-wallet)). Each sync replaces them. Both resets keep them; deleting the wallet or the book deletes them; moving a book takes them along; a network partition leaves them out, and the next sync brings them again. Older Rust builds refuse a book with the tables; the released Python app (v0.22.78) opens it and ignores them (see [opt-in schema groups](#opt-in-schema-groups)). |
| Shared Bitcoin transactions in previously processed books | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` | `shared-transactions-v1` invalidates affected journals once so the next rebuild checks shared transactions across all wallets. The profile must have an active observed BTC row with a shared boundary or an observed outbound zero amount and zero fee with `implicit_wallet_delta` attribution. Processing records the marker for matching books. Other profiles receive no audit row or input-version change. The calculation semantics version stays the same. |
| One wallet that is in a previously processed book twice | Not applicable | Not applicable | Tested in `crates/store/src/semantics.rs` | `same-wallet-history-v1` invalidates once the processed books in which a wallet filled from a file holds a movement that another on-chain wallet holds too, so the next rebuild [counts it once](chain-observers.md#one-wallet-that-arrived-twice). Processing records the marker for matching books. The calculation semantics version stays the same. |
| Shared-transaction answers (`shared_transaction_answers`, opt-in) | Not applicable | Not applicable | Tested in `crates/store/src/optional.rs` and `crates/journals/tests/shared_transactions.rs` | The first [answer](custody-resolution.md#shared-transactions-across-the-whole-book) creates the table in the same write transaction. Each answer or undo appends a revision and invalidates the book's journals. Only active answers enter the custody snapshot. “Reset book data” keeps answers for resync. “Wipe everything” deletes them. A network partition refuses a book with any answer history. Older Rust builds refuse the table. The released Python app (v0.22.78) opens it and ignores the answers (see [opt-in schema groups](#opt-in-schema-groups)). |
| Testnet4 book bindings (`book_network_bindings` environment CHECK) | Not applicable | Not applicable | Tested in `crates/store/src/network_bindings.rs` and `crates/setup/tests/networks.rs` | Rebuilt only by the first `networks bind --environment testnet4` (or a partition into testnet4), inside its write transaction; every other book keeps exactly the manifest's table. No audit, input-version or semantics bump. Older Rust builds refuse a book with the wider table (see [testnet4 network bindings](#testnet4-network-bindings)). |
| Balance checkpoints (`balance_checkpoints`, `idx_balance_checkpoints_wallet`) | Not applicable | Not applicable | Tested by `kassiber-store` creation and open tests and `crates/wallets/src/checkpoints/tests.rs` | Created empty by the base schema on every open, after the reset tables; no audit, no input-version bump, no journal invalidation. Rows are diagnostics only and never journal, custody or tax input, so a book without rows builds exactly as before. Amounts are integer msat (`CHECK(typeof(amount_msat) = 'integer' AND amount_msat >= 0)`). Deleting the wallet or the book deletes its rows through the foreign keys; nothing else removes them except an explicit `checkpoints remove`. A build without the table refuses a book that has it (`requires_python_migration`), as for any newer layout. See [balance checkpoints](balance-checkpoints.md). |
| Import-run coverage metadata (`import_batches.first_row_at`, `last_row_at`, `rows_read`, `file_sha256`, `file_size`) | Not applicable | Not applicable | Tested by the store suite (fresh and upgraded books open under the structural gate), `crates/wallets/src/coverage/tests.rs`, and the upgraded frozen dumps (`crates/journals/tests/data`, `crates/transfers/tests/data/legacy_migrations`) | Added as nullable columns by the ordered pass (after the transaction page index); no backfill, audit, or input-version bump. Every successful file import records a run, also one that added no rows (no members, so nothing to roll back). Only the file's size is stored, never its time, inode or device, so stored bytes stay deterministic. Frozen dumps gain the NULL columns the way the removed `upgrade_schema_dumps.py` added columns. Older runs keep NULLs and [source coverage](desktop.md#sources-live-sync-and-file-snapshots) uses only the rows those runs created. An older binary sees unknown columns and is refused by its structural gate until upgraded. Exchange sync outcomes and coverage statements live in `wallets.config_json` (`exchange_sync`, `coverage_attestation`) and change no schema. A rollback clears the ranges of memberless runs of the same file and `profiles reset` clears every run's range, so coverage never outlives the rows it rests on. |
| Exchange sync error classes (`wallets.config_json.exchange_sync.error`) | Not applicable | Not applicable | `crates/store/src/exchange_sync_errors.rs` (a seeded pre-class book, in WAL or DELETE mode, holds no provider text in its database, WAL or journal bytes once `open_migrating` returns, with the book still open; a reader holding a snapshot leaves the cleanup pending until a later open) | Builds before classes stored the envelope error (code, message, hint). The ordered pass, after the import-run columns, rewrites such a record to `{"class": …}` from its code, with `PRAGMA secure_delete` on for that write and restored after, then runs `PRAGMA wal_checkpoint(TRUNCATE)` (three tries with a 250 ms busy wait). The same write sets `settings.exchange_sync_errors_cleanup`; a completed truncate deletes it, and while it stays, each migrating open retries the truncate (`exchange_sync_errors::cleanup_pending`). The book stays usable meanwhile. No audit row or input-version bump. A book without such records or the marker is only read, so fresh books and frozen dumps are unchanged. |
| Esplora checkpoint hash order (`freshness_source_states.checkpoint_json.esplora_scripthash_order`) | Key absent | Key absent | Tested by the legacy Esplora discovery and acquisition checkpoint tests | On the next authorized sync, a missing or unrecognized marker forces fresh script statistics and histories. Legacy memberships cannot establish a retraction. Successful sync writes the current marker and forward-order keys. |
| Wallet concurrency (`backends.config_json.parallel_wallets`) | Key absent | Key absent | No dedicated test | Existing backends use the per-host default. Only an explicit override stores the key. Earlier builds ignore it and preserve it when patching other backend settings. |

The optional `loan_repayments` table is created atomically with the first BTC
mark containing interest. Existing principal and collateral marks keep their
original treatment. Each row belongs to a specific mark revision. Reset parks
and rebinds it with the original transaction and mark. Book moves and network
partitions carry the associated rows. Rust builds predating this optional group
refuse the newer layout. The retired Python app ignores the split and is
unsuitable for processing these books.

Primary automated coverage:

- `tests/test_historical_custody_compatibility.py`
- `tests/test_msat_migration.py`
- `tests/test_custody_migration_acceptance.py`
- `tests/test_custody_lineage_flagship.py`
- `tests/test_device_sync_removal.py`
- `tests/test_custody_component_immutability.py`
- `tests/test_custody_filed_report_exports.py`
- `tests/test_observer_custody_boundaries.py`
- `tests/test_samourai_import.py`
- `tests/test_legacy_ledger.py`

## macOS full-sync durability

On macOS `fsync(2)` leaves data in the drive's cache. Both runtimes set
`PRAGMA fullfsync = ON` and `PRAGMA checkpoint_fullfsync = ON` there on every
book connection (plaintext and SQLCipher opens, every keyed SQLCipher open,
and the plaintext source of `secrets init`), so commits and WAL checkpoints
use `fcntl(F_FULLFSYNC)`. Other platforms keep SQLite's defaults. The pragmas
are per connection and change no stored byte, schema object or journal mode.
Python's file and directory syncs go through `kassiber/durable_sync.py`
(`F_FULLFSYNC` on macOS, falling back to `fsync` where a file system refuses
it, as SQLite does); Rust's `File::sync_all` already uses `F_FULLFSYNC`.
`tests/test_durable_sync.py` and the store's
`macos_connections_set_both_fullfsync_pragmas` check the macOS branch on any
host through a platform seam; `crates/store/scripts/durability_mutations.json`
lists the mutations they kill.

## Austrian consumed-regime journal migration

The `at-outflow-consumed-regime-v2` semantic migration supersedes the earlier
`at-fee-consumed-regime-v1` correction. It marks Austrian books with retained
disposal, fee or transfer-fee rows stale once and requires calculation semantics
version 2. A rebuild records the regime RP2 consumed before any taxability or
category overrides, splitting mixed regimes into separate rows. Books with
disposals but no fees are included. The migration retains observations, custody
evidence, journal rows and saved/filed artifacts; only processing replaces the
derived projection. Generic books receive no migration input-version bump.
Every processed book, including generic books, requires one rebuild after
upgrade because the global calculation semantics version increases to 2
(7 since the import-identity and legacy pair fee changes).
The targeted Austrian migration and the global version check are separate:
the latter also refuses older stamped builds after migration; an audit alone
cannot make journals rebuilt by an older writer fresh.

## ID-less CSV identity compatibility

Binance supplemental autoinvest/dividend, Coinfinity, Pocket Bitcoin and Ledger
Live previously included the export's row position in fallback transaction IDs.
They now use an economic hash plus the occurrence count of identical rows in
that export. Explicit provider and chain IDs keep their original identity.

Import recomputes the economic hash of recognizable stored synthetic rows from
their `raw_json`, separately per wallet. A stored current ID holds exactly the
occurrence number in its suffix. Old positional rows, ordered unbatched first,
then by import order and old numeric row index, fill only the lowest
occurrence numbers no current row holds. Incoming occurrence *n* is already
present when a stored row, including an excluded one, holds *n*. A rolled-back
first import therefore leaves its occurrence free for the next re-import
instead of letting a later occurrence stand in for it. The exception is an
excluded cross-batch copy, old or current: when a group holds more rows than its
largest single-import count, that many excluded rows (latest import first) hold
no number, so a reviewed copy cannot stand in for a later genuine repeat. The
compatibility match changes no stored IDs, fingerprints, raw observations, batch
memberships, or reviews. Overlapping exports can add new rows and genuinely
repeated occurrences without reopening reviewed gaps.
Missing or malformed source payloads and explicit provider IDs are not guessed
into this compatibility mapping. An old ID qualifies when its stored raw row has
no provider ID, it starts with the old prefix and raw date, and it ends in a
positive row index; earlier amount spellings do not matter. Old Binance
dividend IDs (`binance:<index>`) also need text-only CSV cells, because the API
importer writes `binance:<epoch>` for an ID-less dividend with numeric cells.

Import order is `import_batches.import_sequence`, not `imported_at`, which has
one-second resolution, nor the random batch ID. An insert trigger numbers every
new batch, including one an older binary writes. Opening an existing book
numbers its batches once by `(imported_at, rowid)`, the best insertion evidence
it holds; batches already in the same second keep their rowid order. Partitions
and SQLCipher exports copy the stored number, so later rowid changes do not
reorder imports. The msat rebuild does not touch import batches.

Journal calculation semantics version 4 detects existing excess copies by
wallet and economic hash. Rows without an import batch predate batch recording
(batches landed after these importers shipped), so all unbatched rows count as
one more import beside the recorded batches. If active rows span at least two
such imports and exceed the largest single-import count, every active member
gets the report-blocking `synthetic_import_duplicate_review_required` review
item. Excluded members still establish the original single-export count. A
current occurrence suffix also establishes that count when its batch inserted
only the new remainder of an overlapping export. One export's genuine identical
repeats remain valid. Version 3 ignored unbatched copies, so a duplicate whose
first copy predated batches escaped the hold.

Version 5 also holds a group when an active current row took an occurrence
number that, among earlier imports, only an excluded copy had held: the
exclusion does not say whether that copy was the same trade, so the owner
excludes the new row or confirms distinct trades, which counts the excluded
trade again through the new row. Version 6 checks this even when every earlier
copy is excluded, orders imports by sequence, and compares each earlier copy's
number at its own import, so an old row renumbered around a later current ID
does not cause a hold. Version 6 also fails closed when every active row
predates batches: such rows count as one export only when stored in the same
`created_at` second, and the group is held when its active rows exceed the
largest such count. One old import that crossed a second boundary is the known
false hold; confirming distinct trades clears it and nothing is merged. The
quarantine detail and review case list `hold_reasons` (`cross_import_excess`,
`refilled_excluded_copy`, `pre_batch_excess`) and
`refilled_excluded_transaction_ids`.

The detector excludes and deletes nothing and chooses no survivor. Review the
exports, use `metadata exclude --transaction <id>` for the copies the user
identifies, and rebuild journals. When every held row is a genuine separate
trade (for example, an older build recorded only part of a batch that held real
identical repeats), confirm that instead through `review plan`/`review apply`
with `{"type": "confirm_distinct_import_rows", "transaction_id": "<held id>",
"expected_fingerprint": "<group_fingerprint>", "reason": "..."}`. The case and
quarantine detail carry the `group_fingerprint`. Apply appends a
`synthetic_import_duplicate_reviews` row bound to the group's exact members and
their exclusion state, then invalidates journals; it changes no transaction.
A stale fingerprint returns `review_case_changed`, a replayed plan fails its
input-version check, and any later change to the group (another copy, a removed
or re-included row) re-opens the hold. The AI boundary refuses the operation
with `interaction_required`. Earlier version-2 through version-5 journals
require a current rebuild before report use; retained journals, authored reviews and saved/filed
snapshots are unchanged until their normal explicit processing/review steps.

Coverage: `tests/test_import_csv_upgrade_compatibility.py` restores exact rows
written by the pre-change parsers/storage writer and checks all five families,
overlapping exports, genuine repeats, reviewed gap evidence, cross-batch review,
copies that predate batches (including the per-second fail-closed rule),
rolled-back imports, either choice of excluded copy, a genuine repeat after an
excluded copy, refills when every earlier copy is excluded, imports in the same
second, the batch sequence migration and encryption, the confirmed-distinct review
and its binding to exclusion state, and a network partition that must carry
import batches with their rows so a held group stays held.

The version numbers 3 to 6 above belong to the Python fix line that introduced
these holds. That line also used version 2 for the legacy pair fee blocker
below, while the Austrian consumed-regime migration used version 2 for its own
change. The merged calculation semantics version is 7 and includes all of them,
so every journal stamped 2 to 6 requires a current rebuild.

## Same-time source order

Opening a book adds the nullable `import_batch_transactions.source_position`
column (after `journal_entries.calculation_compact`) and the base schema's
`idx_import_batch_transactions_transaction` index on its `transaction_id`.
Existing links keep a NULL position, so their rows sort before positioned
rows of the same time and among themselves by content; rows created by later
file imports record their place in the run. No transaction row changes.

The global calculation semantics version becomes 8 and the
`same-time-source-order-v1` audit raises every processed book's required
version to 8 without touching its input markers. Freshness then reports
"journal calculation semantics changed; rebuild with current Kassiber" until a
version-8 rebuild, which may book different gains, cost basis or fallback
rates where same-time rows were ordered by row id before. An older build that
rebuilds stamps an older version, which stays stale for current readers.

The Python reference fix line numbers this change version 3; the merged
version is 8, after the import-identity and legacy pair fee versions above.

The Rust store adds the column and runs the audit at Python's positions in
its ordered pass (`crates/store/src/compat_ordered.rs`, `semantics.rs`), and
both runtimes stamp and require version 8 alike
(`tests/test_rust_store_migrations.py`). A Rust binary from before this
change refuses the new column, index and audit until it is upgraded.
Frozen oracle dumps gain the column through `upgrade_schema_dumps.py` and
older stamps through `restamp_journal_semantics.py`; only vectors the order
itself changes are regenerated.

## Dependency-origin correction

The custody dependency-origin fixed-point correction changes only the
`blocked_by_transaction_ids` explanation stored in `journal_quarantines`:
previous builds could omit a connected explicit root depending on Python's
hash seed. Selected rows, blocked transaction membership, journal amounts and
report-readiness barriers are unchanged. No schema migration or automatic
journal invalidation is needed. Existing stored explanations remain until
`journals process` rebuilds them; review evidence and the displayed root may
then name a previously omitted blocker. Saved exports and filed snapshots
are not rewritten.

## Exact exchange withdrawals

[Exact exchange withdrawals](custody-resolution.md#exchange-withdrawals-that-name-their-txid)
and [deposits](custody-resolution.md#exchange-deposits) add no schema,
stored column or migration. Before them, the exact case was held as
`recorded_transfer_authority_conflict`, which blocks every report. That holds
for every case the later extensions book as well: a Bitfinex or Bitcoin.de
withdrawal or any platform deposit with one same-txid wallet row was a
row-matched pair, a payout to two owned outputs of one wallet likewise, and
an exact payout split across two or more wallets was a recorded fan-out of
a graphless source; each was held. A split whose platform row includes its
fee in its amount formed no fan-out and is not promoted.
Books that held it book the move on their next journal rebuild; until then
they keep that report-blocking hold, so a retained journal never carries a
figure the new build would contradict. Books whose user already reviewed
the pair keep their authored component unchanged. The calculation semantics
version therefore stays as it is: a rebuild by an older writer re-creates
the same hold, never a different number.

Kraken and Binance rows (2026-11-30) are the exception: before, neither
reached custody with a chain scope, so their payouts and deposits were
booked as a disposal and a new acquisition rather than held.

- **Binance.** A row on the `BTC` rail (`network` `BTC`) is now scoped to
  mainnet from the rail code it already stores. An on-chain one
  (`transferType` 0, a 64-character `txId`) books as a transfer when exact
  and holds when inexact (`recorded_transfer_authority_conflict`); one
  without a txid, which earlier builds held for its network, links by
  amount and time or books as a presumed disposal or acquisition. Opening a
  processed book that holds such an active row runs the one-time
  `binance-onchain-scope-v1` invalidation (`crates/store/src/semantics.rs`,
  via `Book::open_migrating`): its audit row and cleared processing markers
  block reports until `journals process` rebuilds
  (`upgrade_invalidates_a_processed_binance_book_until_it_is_rebuilt` in
  `crates/journals/tests/exchange_split_payout.rs`). A book this build
  processes records the audit itself, so reopening it changes nothing;
  books without such a row are untouched and get no audit row. Older Rust
  builds refuse a book with the audit row (`schema::verify`), so they cannot
  rebuild it with the old figures; the released Python app (v0.22.78) opens
  it and would, like every correction since its release. The calculation
  semantics version is not bumped: a global bump re-stamps every processed
  book and would change every recorded session that processes journals.
  Since 2026-12-01 a row on the `SEGWITBTC` rail books like one on `BTC`, a
  `LIGHTNING` row books on mainnet without a chain identity (earlier builds
  held both), and a row naming no rail takes no chain identity from its
  `txId`. Those rows rebuild through `binance-bitcoin-rails-v1`, the same
  one-time invalidation under a new name, so a book that already carries the
  `binance-onchain-scope-v1` audit is still rebuilt; the audit's own
  selection stays the `BTC` rail.
- **Kraken.** A row gains its txid only from a sync after this change,
  which writes `raw_json.txid` into the stored row (no schema change) and
  so invalidates the book's journals like any import. A row an authored
  custody component already anchors keeps its stored evidence instead, so
  the review stays valid ([Kraken API](imports.md#kraken-api)). An older
  build that opens such a book reads the txid too but does not know Kraken
  as a platform: it holds the pair (`recorded_transfer_authority_conflict`)
  instead of booking it, never a different number.
- **Kraken and Bitstamp funding evidence (2026-12-01).** A sync may now
  write more into a stored row than its txid, all without a schema change:
  `raw_json.normalized_network = "lightning"` (Kraken), `raw_json.txid` and
  `raw_json._kassiber_address` (Bitstamp, also onto a row its CSV stored
  first), and for a Kraken withdrawal or deposit Kraken has since booked
  back, `raw_json._kassiber_reversed_by`, `excluded = 1` and the
  `exchange-funding-reversed` tag. Each change invalidates the book's
  journals like any import; the user can re-include the row, and a later
  sync does not exclude it again. A row an authored custody component
  anchors keeps its stored evidence. `_kassiber_reversed_by` is reserved:
  every reader strips incoming markers. Only the native [Kraken API](imports.md#kraken-api)
  and [Spot Ledger](imports.md#kraken-spot-ledger-csv) readers set it after
  verifying an exact reversal pair. An older build reads the stored
  `excluded` flag and tag as the user's own and the raw keys as inert data.

## Exchange movements without a txid

Before 2026-12-01 a custodial platform's BTC withdrawal (or deposit) row
without a usable txid never paired with the owner's wallet: the withdrawal
booked as a presumed disposal (`external_presumed`) and the receipt as a new
acquisition, and those journals passed freshness checks. This build links
a unique exact amount-and-time match as a transfer
(`exchange_amount_time_unique`) and holds a row with several candidates as
`exchange_transfer_ambiguous` ([exchange movements without a
txid](custody-resolution.md#exchange-movements-without-a-txid)).

Opening a processed book runs the one-time `exchange-amount-time-v1`
invalidation (`crates/store/src/semantics.rs`, via `Book::open_migrating`)
when it holds an active BTC movement row (kind empty, deposit, withdrawal,
send, receive or transfer) of a platform wallet kind without a typed txid
or a 64-character `txid`/`txId` in its raw JSON, and an active BTC row of
any wallet that its backend observed
(`chain_observation_provenance`); only such rows can pair (custody refuses
every row naming a txid, well-formed or not, so a malformed typed id or a
64-character `txId` that is no hex is neither selected nor matched). The selection is
still wider than the rows the rule links (amounts and times are not
compared), so some books merely rebuild to the same figures. Its audit row and cleared processing markers
block reports until `journals process` rebuilds
(`upgrade_invalidates_a_processed_book_with_platform_rows_until_rebuilt` in
`crates/journals/tests/exchange_amount_time.rs`); a book this build
processes records the audit itself, so reopening it changes nothing, and
other books get no audit row. Older Rust builds refuse a book with the audit
row (`schema::verify`); the released Python app (v0.22.78) opens it and
would rebuild it with the old figures, like every correction since its
release. The calculation semantics version is not bumped, for the reason
given for `binance-onchain-scope-v1` above.

## Coinbase network objects

Coinbase's transaction resource carries a `network` object (`name`,
`status`, `hash`, `transaction_fee`), never a main/test declaration. Before
2026-12-01 custody read the object as a network name, failed to scope the
row and held it; a send to another Coinbase user without the object could
match a chain receipt by amount and time. This build scopes a BTC row whose
object names `bitcoin` to mainnet, reads its chain transaction from
`network.hash` unless it stayed inside Coinbase, and never matches a move
inside Coinbase (`network.status` `off_blockchain`, a `user`, `account` or
`email` counterparty) by amount and time
([Coinbase custody scope](../exchanges/coinbase.md#custody-scope)). The
stored rows themselves are not rewritten: rows earlier builds keyed by the
hash keep that id, and the chain identity reads the same hash.

Opening a processed book that holds such an active row runs the one-time
`coinbase-network-scope-v1` invalidation (`crates/store/src/semantics.rs`,
via `Book::open_migrating`): its audit row and cleared processing markers
block reports until `journals process` rebuilds
(`upgrade_invalidates_a_processed_coinbase_book_until_rebuilt` in
`crates/journals/tests/exchange_amount_time.rs`). A book this build
processes records the audit itself, so reopening it changes nothing; other
books get no audit row. Older Rust builds refuse a book with the audit row
(`schema::verify`); the released Python app (v0.22.78) opens it and would
rebuild it with the old figures, like every correction since its release.
The calculation semantics version is not bumped, for the reason given for
`binance-onchain-scope-v1` above.

Stored amounts are not repaired in place, and a book known to be wrong
does not look report-ready. A send synced before this change holds its
whole debit with no fee, and a movement Coinbase had not completed was
booked anyway: the rebuild holds each such active row as
`coinbase_movement_repair_required` (a stored `status` other than
`completed`, or none; or a nonzero `network.transaction_fee` with no
stored fee), so reports wait. The invalidation also selects books holding
such a row without a network object. A re-sync (once CDP keys are
supported; the legacy keys expired in February 2025) gives a movement
stored under its hash that id again instead of storing it twice, also
when "Reset book data" kept it; a fee-bearing send then differs from the
stored row and is reported as a changed row, and the user chooses
(`--changed-rows`): imported as a correction beside an excluded gross
row, or the gross row excluded alone, the next sync converges. A
movement stored before Coinbase completed it is refreshed by the re-sync
that reads it completed (same id, amount and fee): its stored raw status
becomes `completed`, which clears the hold, and a row the owner excluded
while it was unsettled comes back into the book once. A row an active
custody review anchors keeps its stored evidence and stays held
(`coinbase_repair_kept`). A movement Coinbase never completed stays held
until the user excludes it.

## Exchange link hardening

The [exchange links](custody-resolution.md#exchange-withdrawals-that-name-their-txid)
changed again on 2026-12-01: both rules share one platform registry (a
platform row naming a valid txid of any of the then 14 platform kinds links
exactly, where earlier builds held one outside the six-kind txid list),
exact links are gated by movement kind and typed rail, a counterpart
contradicting the address a row names is refused (a payout a foreign output
of the batch provably received is a plain disposal), a free-text note no
longer decides the rail, a replaced receipt is never paired, a row known
only to the day is matched across that day, and fee-inclusive and split
withdrawals without a txid link. A book that the build carrying
`exchange-amount-time-v1` already rebuilt and audited would pass freshness
checks with the older figures, so this is a separate one-time invalidation.

Opening a processed book runs `exchange-link-hardening-v1`
(`crates/store/src/semantics.rs`, via `Book::open_migrating`, after
`exchange-amount-time-v1`) when it holds an active BTC row of a platform
wallet kind, of any kind and with or without a txid, and an active BTC row
of any wallet that its backend observed (`chain_observation_provenance`).
The selection is wider than the rows the rules link, so some books merely
rebuild to the same figures. The platform kind list is custody's registry
written out again in SQL (`crates/custody/src/interpretation/platforms.rs`);
the journals test `the_invalidation_selects_custody_s_platform_and_movement_kinds`
fails when they drift. Its audit row and cleared processing markers block
reports until `journals process` rebuilds
(`upgrade_invalidates_a_processed_book_with_platform_rows_until_rebuilt`,
which also reopens a book carrying the earlier audit); a book this build
processes records the audit itself, and other books get no audit row. Older
Rust builds refuse a book with the audit row (`schema::verify`); the
released Python app (v0.22.78) opens it and would rebuild it with the old
figures, like every correction since its release. The calculation semantics
version is not bumped, for the reason given for `binance-onchain-scope-v1`
above.

## Recorded exchange counterparts

Since 2026-12-01 a platform row's counterpart may be a record rather than a
wallet observation: an own wallet's file-imported row naming its txid
(Ledger Live, Wasabi, BTCPay export, Bull wallet, a generic import), or
another platform wallet's movement row
([recorded counterparts](custody-resolution.md#recorded-counterparts)).
Earlier builds booked such a pair as a disposal and a new acquisition, and
neither exchange invalidation above selects a book whose only other
wallets are unobserved.

Opening a processed book runs `exchange-recorded-counterpart-v1`
(`crates/store/src/semantics.rs`, via `Book::open_migrating`, after
`exchange-link-hardening-v1`) when it holds an active BTC movement row of a
platform wallet kind, with or without a txid, and an active BTC row of
another wallet without `chain_observation_provenance` that could be its
recorded counterpart: of the other direction and the same principal,
another platform's row, or a row naming a txid (a
typed txid, or a raw field mentioning a txid, hash or transaction), never a
CoinTracking or Blockpit row. The selection does not compare txids or
times, so some books merely rebuild to the same figures. Opening a book
and finishing journal processing use the same test. It counts candidates
by principal and subtracts rows with the same direction or wallet, counting
their intersection only once. This avoids scanning all pairs in large
imports and changes no stored fields or audit criteria.

The audit row, the cleared processing markers, the
processing-time audit (`mark_exchange_recorded_counterpart_current`), the
refusal by older Rust builds and the unbumped semantics version behave as
for `exchange-link-hardening-v1`
(`upgrade_invalidates_a_processed_book_with_a_file_receipt_until_rebuilt`
opens a processed book through `Book::open_migrating`, finds it stale and
rebuilds the recorded move).

## Exchange Lightning payments

Before 2026-12-01 a platform's Lightning withdrawal (or deposit) row never
paired with the owner's Lightning wallet: the recorded hash rule needs two
stamped LND or Core Lightning records, so a Strike payout to Phoenix booked
as a presumed disposal and the receipt as a new acquisition, and those
journals passed freshness checks. This build links one exact payment by
its settled payment hash (`exchange_lightning_hash`) and holds a hash naming
more rows as `exchange_lightning_hash_ambiguous` ([exchange Lightning
payments](custody-resolution.md#exchange-lightning-payments)).

Opening a processed book runs the one-time `exchange-lightning-hash-v1`
invalidation (`crates/store/src/semantics.rs`, via `Book::open_migrating`)
when it holds an active BTC row of a platform wallet kind with a
64-character `payment_hash` that an active row of another wallet names too
(compared case-insensitively). The selection is wider than the rows the
rule links (hash sources, kinds and amounts are not compared), so some
books merely rebuild to the same figures. Its audit row and cleared
processing markers block reports until `journals process` rebuilds; a book
this build processes records the audit itself, so reopening it changes
nothing, and other books get no audit row. Older Rust builds refuse a book
with the audit row (`schema::verify`); the released Python app (v0.22.78)
opens it and would rebuild it with the old figures, like every correction
since its release. The calculation semantics version is not bumped, for
the reason given for `binance-onchain-scope-v1` above.

The same build lets native HTLC claims and refunds reserve their rows
before amount-and-time links. No released build carried amount-and-time
links, so no stored journal needs that ordering repaired; a book a
development build of them processed is covered by rebuilding it.

## BTCPay on-chain wallet-source sends

Before 2026-12-05 a BTCPay on-chain wallet source's row and an own wallet's
observed row of the same transaction were at best held as
`recorded_transfer_authority_conflict`, and a send (BTCPay states only
its net debit, a manual send with the fee inside) booked as a disposal when its
transaction paid two of the owner's wallets or an exchange deposit, beside
new acquisitions, and those journals passed freshness checks. This build
books a row the sync wrote that the observed graph proves exactly as a move
(`btcpay_txid_exact`) and holds any other such send as
`btcpay_send_unproven`
([BTCPay on-chain wallet history](custody-resolution.md#btcpay-on-chain-wallet-history)).

Opening a processed book runs the one-time `btcpay-chain-links-v1`
invalidation (`crates/store/src/semantics.rs`, via `Book::open_migrating`,
after `exchange-lightning-hash-v1`) when it holds an active BTC row of a
`custom` wallet whose config names `sync_source = btcpay` (not the Bark
wallet `BTC-ARK`) with a 64-character external id that an active row of
another wallet names too, as its external id or anywhere in its raw object
(compared case-insensitively). The selection is wider than the rule (either
direction, any fee), so some books merely rebuild to the same figures. Its
audit row and cleared processing markers block reports until `journals
process` rebuilds; a book this build processes records the audit itself
(`mark_btcpay_chain_links_current`), so reopening it changes nothing, and
other books get no audit row. Older Rust builds refuse a book with the audit
row (`schema::verify`); the released Python app (v0.22.78) opens it and
would rebuild it with the old figures, like every correction since its
release. The calculation semantics version is not bumped, for the reason
given for `binance-onchain-scope-v1` above
(`btcpay_chain_links_invalidates_books_sharing_a_btcpay_txid_once`).

The same build stamps BTCPay wallet-history rows with
`_kassiber_provenance: {"import_source": "btcpay"}`. Stored rows are never
rewritten on upgrade: the store cannot tell a sync's row from one a file
import wrote before import batches existed. Instead the next BTCPay sync of
each wallet source reads its whole history once (the freshness checkpoint
then records `btcpay_row_provenance`) and stamps the rows it reads again in
place; until then they cannot be linked and stay held as above. Older
builds keep the marker in the raw object and ignore it.

## Platform Lightning rows off chain

Before 2026-12-06 a Strike or River Lightning row, and a platform row on a
`lightning` or `internal` network without a typed txid, took a chain
identity from its hash column, so it could match or contradict an on-chain
transaction, and the released `exchange-lightning-hash-v1` audit kept such
books from rebuilding. This build keeps those rows off chain
([exchange Lightning payments](custody-resolution.md)).

Opening a processed book runs the one-time
`platform-lightning-off-chain-v1` invalidation (`crates/store/src/semantics.rs`,
via `Book::open_migrating`, after `btcpay-chain-links-v1`) when it holds an
active BTC row of a platform wallet or a `custom` wallet (an exchange
binding can make it River) whose raw object mentions Lightning or an
internal move, or that names a payment hash. The selection is wider than the
rule, so some books merely rebuild to the same figures. Audit, report block,
self-recording (`mark_platform_lightning_off_chain_current`), older builds
and the unchanged semantics version work as for `btcpay-chain-links-v1`
above (`platform_lightning_off_chain_invalidates_books_with_lightning_platform_rows_once`).

## Own Lightning payments

Before 2026-12-05 a Lightning payment between two of the owner's own
wallets (a Bark Lightning send paying the owner's Core Lightning node, LND
paying the owner's BTCPay store invoice, NWC paying Phoenix) never linked
unless both rows were stamped LND or Core Lightning records: the payer
booked a presumed disposal and the recipient a new acquisition, and those
journals passed freshness checks. The payment-hash rule now links one
exact payment between two own wallets as `exchange_lightning_hash` and
holds a hash naming more rows ([exchange Lightning
payments](custody-resolution.md#exchange-lightning-payments)). The same
build binds a BTCPay ledger or Bark hash to the sync's own records before
it counts as an adapter's; earlier builds trusted any hashed row of a
BTCPay-synced wallet that no file import created, so a stored link may now
fall back to a disposal and acquisition where the other side's hash is
self-reported too.

A Bark Lightning row counts only with the `_kassiber_bark_sync: true` stamp
the Bark sync now writes on each Lightning send and receipt (file imports
strip the key). Stored rows are never rewritten on upgrade: the store cannot
tell a sync's row from one a file import wrote before import batches
existed. Instead the next Bark sync of a wallet holding unstamped Lightning
rows outside every import batch reads its whole history once (the freshness
checkpoint then records `bark_row_provenance`) and stamps the rows it reads
again in place; until then their hashes are self-reported. A row a custody
review already anchors keeps its stored evidence, so it stays unstamped. The stamp is a separate key, not `_kassiber_provenance`,
because that marker's `import_source` names the canonical event of a row
without a txid. Older builds keep the key in the raw object and ignore it.

Opening a processed book runs the one-time `own-lightning-hash-v1`
invalidation (`crates/store/src/semantics.rs`, via `Book::open_migrating`,
after `platform-lightning-off-chain-v1`) when it holds active BTC rows of two
wallets naming one 64-character `payment_hash` (compared
case-insensitively, one grouped read per book). The selection is wider
than the rows the rule links (wallet kinds, hash sources, directions and
amounts are not compared), so some books, such as those whose LND and Core
Lightning records the recorded hash rule already pairs, merely rebuild to
the same figures. Its audit row and cleared processing markers block
reports until `journals process` rebuilds; a book this build processes
records the audit itself, so reopening it changes nothing, and other books
get no audit row. Older Rust builds refuse a book with the audit row
(`schema::verify`); the released Python app (v0.22.78) opens it and would
rebuild it with the old figures, like every correction since its release.
The calculation semantics version is not bumped, for the reason given for
`binance-onchain-scope-v1` above.

## Coinos platform kind

On 2026-12-05 `coinos` joined custody's platform registry and the SQL list
of the exchange invalidations above (15 kinds). No invalidation and no
semantics bump: earlier builds refused the wallet kind and the platform
binding `coinos`, so no stored book holds a row the wider registry decides
differently, and a Coinos sync marks the journals stale like any import.
An older build that reopens a book holding a `coinos` wallet reads it as an
ordinary wallet: its withdrawals do not link to the owner's wallets. Use the
current binary for such books. If an older build has processed one, run
`journals process` after switching builds. Both original builds used
semantics version 10. Version 11 requires a rebuild of those journals. The same holds for the Coinos Lightning
payment hashes (2026-12-06, [Coinos](coinos.md#lightning-payment-hashes)):
an older development build of the Coinos stack reads them as self-reported,
so a book whose journals it rebuilds after a sync filled them loses the
links; rebuild with the current binary.

## BTCPay Bark on-chain settlements

[BTCPay Bark on-chain sends](custody-resolution.md#exchange-withdrawals-that-name-their-txid)
did not carry an on-chain scope in earlier builds, so a previously processed
book with Bark sweeps could pass freshness checks with double-counted incoming
BTC or standalone disposals and no hold; the shared observer-graph completeness
checks for exact txid moves (`exchange_txid_exact` and `bark_txid_exact`) also
refuse receipts whose stored graph omits input prevout values or valid hex
scripts. Opening a processed book that holds either an active Bark on-chain
principal row (`send-onchain`, `offboard`, `onchain-send`, or `onchain-receive`
with a 64-hex `transaction_hash`) or a retained `internal_verified`
`exchange_txid_exact` decision runs the one-time `bark-onchain-settlement-v1`
invalidation in `crates/store/src/semantics.rs` via `Book::open_migrating`,
recording its audit row and clearing the affected profile's processing markers
so reports stay blocked until `journals process` rebuilds with the new linking,
completeness checks, and holds. Pre-upgrade Bark on-chain send rows lack the
sync-written `_kassiber_provenance` commitment and stay held as
`recorded_transfer_authority_conflict` until re-synced through BTCPay Bark
sync (which upgrades them in place) or reviewed manually. Books without
affected processed Bark rows or retained `exchange_txid_exact` decisions are
untouched and receive no audit row.

Since 2026-12-05 Bark on-chain rows link under the exchange rules
([exchange withdrawals and Bark sends](custody-resolution.md#exchange-withdrawals-that-name-their-txid)):
an own wallet funding the Bark wallet's `onchain-receive`, one Bark send split
across own wallets or paying several outputs of one, and a Bark send or
receive against a platform row or a file-imported own wallet row naming the
same txid (a [recorded counterpart](custody-resolution.md#recorded-counterparts)).
Earlier builds held all of them. Opening a processed book holding an active
Bark on-chain principal row (the selection above) runs the one-time
`bark-custody-parity-v1` invalidation the same way, also in a book
`bark-onchain-settlement-v1` already rebuilt; some books merely rebuild to the
same holds. A book this build processes records the audit itself, so
reopening it changes nothing; other books get no audit row. Older Rust builds
refuse a book with the audit row (`schema::verify`); the released Python app
(v0.22.78) opens it and would rebuild it with the old holds, like every
correction since its release. The calculation semantics version is not
bumped. Bark `onchain-receive` rows stored before carry no sync provenance and
stay held until the next Bark sync adds it in place, as for the sends above.

## Attested network fees beside the miner fee

Since 2026-12-07 an owner-attested network fee (a guided gap bridge's
`classify_residual` with `network_fee`, or a pair's attested shortfall; a
`fee` leg with notes `reviewed_residual:network_fee`) books in addition to the
source row's own miner fee
([a channel close to your own wallet](custody-components.md#a-channel-close-to-your-own-wallet)).
Earlier builds booked it in place of the miner fee, so the miner fee stayed in
the source wallet's holdings. Opening a processed book with an active
component holding such a leg beside a source leg anchored to an active row
that records a miner fee runs the one-time `reviewed-residual-network-fee-v1`
invalidation like the ones above. A book whose attested fees come only from
rows without a recorded fee (a channel close row) books the same numbers and
is not selected; other books get no audit row either. A book this build processes
records the audit itself, so reopening it changes nothing. Older Rust builds
refuse a book with the audit row (`schema::verify`); the released Python app
(v0.22.78) opens it and would rebuild it with the old fee, like every
correction since its release. The calculation semantics version is not
bumped.

## Prices set by a stored total

Since 2026-12-25 journals read a stored total (`fiat_value`) the way
[imports](imports.md#fees-on-sends) and manual prices define it:

- A total without a rate is the value of what a send moved, whether the fee is
  inside its amount or on top. Earlier builds divided it by the whole debit:
  0.5 BTC sold for 30,000 with a fee of 0.01 BTC inside the amount reported
  proceeds of 29,411.76.
- An exchange's trade (`pricing_source_kind` `exchange_execution`) takes its
  total, which holds the fee, and not the market rate stored beside it. Earlier
  builds took the rate, so 1 BTC bought through Strike, Coinfinity, Pocket or
  Bull Bitcoin at 50,000 plus a fee of 10 cost 50,000 instead of 50,010, and a
  sale's fee did not lower its proceeds. The stored rate stays as it is.

Opening a processed book with such an active row runs the one-time
`stored-total-prices-v1` invalidation like the ones above. A trade whose rate
and total agree to half a cent is not selected. A book this build processes
records the audit itself, so reopening it changes nothing. Older builds refuse
a book with the audit row (`schema::verify`). The calculation semantics
version is not bumped.

## Custody authoring transaction compatibility

The savepoint atomicity fix changes transaction ownership, not the schema or
existing authored revisions. Low-level component and legacy consolidation
helpers leave persistence to their caller; database initialization explicitly
commits consolidation changes, journal processing owns its writer transaction,
and review/component/gap authoring boundaries commit their completed operation.
No caller in these paths requires an outermost savepoint release to persist it.

`tests/test_custody_authoring_atomicity.py` injects component/gap failures after
the outermost authoring savepoint has actually been released, before the caller
commits. A failure inside that savepoint cannot expose an accidental release
commit. The suite compares
all persisted tables after rollback, including input versions, memberships and
audit records. It also pins rollback of successful `commit=False` applies.
There is no reliable historical failed-request marker from which to reconstruct
an owner's intended review. Opening an existing book does not silently repair
or replay authoring; see [recovery](custody-components.md#authoring-transactions-and-recovery).

## Compact retained calculations

Opening a book adds the nullable `journal_entries.calculation_compact` column
after the msat rebuild. Existing rows keep their `calculation_json` text and
are read as before. The next `journals process` stores each realized entry's
calculation in the compact column and leaves `calculation_json` NULL. A
calculation the compact form cannot restore exactly keeps the legacy column.
Explanations and `journals events get` return the same values and bytes from
either column. An older Python build ignores the column: it reports
compact rows' engine detail as unavailable until it rebuilds the journal
itself. An older Rust build refuses the newer schema. See
[storage-format speedups](r4-journal-pipeline.md#storage-format-speedups).

Journal entry identities now use the deterministic UUIDv8 construction in that
contract. Opening a book never rekeys it; its next rebuild replaces old uuid4
entries. Later rebuilds retain unchanged entries and quantity postings, including
their creation times, and rewrite a changed entry's whole timestamp group.
No new schema or migration audit is needed. The Rust store manifest and ordered
pass remain identical; both runtimes accept these opaque text ids. Older Python
can rebuild with uuid4 ids and legacy calculations, causing one full entry
rewrite the next time current Python rebuilds. Backups preserve both formats.

The scoped 128 MiB rebuild cache is a connection setting. It adds no schema,
migration or stored-format change, so the same Python/Rust schema manifest and
older-binary coexistence rules apply. SQLCipher retains DELETE/FULL durability.

Native journal persistence has a separate process-termination campaign in
`crates/journals/tests/crash.rs`: kills at the first, a middle and the last
DML write and pre/post-COMMIT on physical SQLite WAL/NORMAL and SQLCipher
DELETE/FULL books. Reopen checks
complete typed dumps, integrity and foreign keys. This covers the unregistered
R4-12 writer, not migration termination or the R4-13 pipeline caller.

## Other crypto assets and older builds

A wallet whose `asset_scope` is `crypto` ([plan 24](../plan/24-crypto-assets.md))
stores rows of other assets (ETH, USDT) next to Bitcoin, in the same integer
column at 10^-11 of a unit. No migration marks such a book, so an older build
opens it as usual:

- It keeps the wallet's `asset_scope` key in `config_json` untouched and
  ignores it, so its own imports and syncs bring in Bitcoin only.
- Its reports treat every row as Bitcoin: another asset's raw units show as
  sats or BTC in totals, holdings and the summary PDF, and the stored
  difference of a crypto-to-crypto swap pair shows as a fee.

This is display only. Stored rows, pairs and journals are unaffected, and the
current build reads them correctly again. Use the current build for any book
with other assets.

## coinos v3 wallets and older builds

A [coinos v3](coinosv3.md) import stores its Spending rows in a `coinosv3`
wallet and adds no schema, audit row or semantics bump. Its boards,
offboards and exits name the Savings descriptor wallet's observed
transaction, and the current build holds both legs for review (the coinos
row as `recorded_transfer_authority_conflict`, the Savings send or receipt
as `transfer_pair_dependency_blocked`; see
[links to other wallets](coinosv3.md#links-to-other-wallets)). An older
build that reopens such a book does not know the wallet kind's two-leg
hold: it holds the coinos row alone and books the Savings send by itself,
as a disposal, when it processes journals. Use the current build for any
book that holds a `coinosv3` wallet.

## Fee-inclusive Ledger Live and Phoenix sends

Ledger Live's Bitcoin `OUT` rows and Phoenix's payments out now store
`amount_includes_fee = 1` (the existing column; no schema change), because
both exports state the wallet debit with the fee in it. Earlier builds
stored them with `0`, so every such send counted its fee twice, and read any
non-empty generic `amount_includes_fee` text (`"false"`, `"0"`, `" "`) as
true. JSON `true`/`false` and `1`/`0` were read correctly.

Opening a book runs the one-time `fee-inclusive-sends-v1` repair
(`crates/store/src/fee_reading.rs`, via `Book::open_migrating`). This is the
one approved exception to never rewriting stored rows: it is deterministic,
proven per row, audited and documented. A row is repaired only when its
stored raw record proves the old reading:

- a Ledger Live operation record (`Operation Type` `OUT`/`send`/`sent`)
  whose `Operation Amount` and `Operation Fees` reproduce the stored amount
  and fee exactly (msat, as the importer rounds), with the fee not above the
  amount: `amount_includes_fee` becomes 1;
- a Phoenix payment record whose negative `amount_msat` and non-negative
  `mining_fee_sat * 1000 + service_fee_msat` reproduce the stored amount and
  fee: the same;
- a generic row whose record holds the file's `amount_includes_fee` text: the
  flag becomes that text read as today's importer reads it. A record that took
  the file-wide statement for a blank cell (`_kassiber_amount_includes_fee`,
  imports since 2026-12-05) is read by that statement instead.

Amount, fee, id and fingerprint stay as stored. A row an active authored
custody component anchors keeps its committed evidence, and a row its record
cannot prove (another record shape, a Ledger Live or Phoenix import run
without the record, a generic value that is neither true nor false) is not
changed. Both are held: journal processing quarantines each active one as
`fee_reading_needs_reimport`, which blocks reports until a re-import of its
export repairs it, the user reverts the review and re-imports, or excludes
it. The hold is derived from the rows on every build, so a rebuild alone
never clears it. The migration records one `schema_migration_audits` row
with the repaired counts per source and the held count, and invalidates the
journals of every processed book with a repaired or held row once; a book
without such rows is untouched and gets no audit row
(`fee_reading::tests`, `crates/journals/tests/fee_reading_upgrade.rs`). The
calculation semantics version is not bumped. Older Rust builds refuse a book
with the audit row (`schema::verify`); the released Python app (v0.22.78)
opens it and reads the repaired flag as this build does, but would import
these exports with the old reading again, like every correction since its
release.

## Ledger Live movements in multiple accounts

When a Ledger Live import first stores two movements in one wallet with the
same operation ID, direction, asset, amount and fee, the import records the
`ledger-account-legs-v1` audit in the same transaction. Older Rust builds
refuse to open that database because their re-import lookup could update
the other account's fingerprint. Use the current build for these databases.
The audit persists after a batch rollback. A single movement or its replay
does not add it. The marker changes no amounts or journal semantics.

## Several keys in one wallet

Adding a second key to a wallet ([several keys](chain-observers.md#several-keys-in-one-wallet))
records the `wallet-keys-v1` audit in the same transaction. Older Rust builds
read only the wallet's first key and would book a payment between its accounts
as money leaving the wallet, so they refuse to open that database. The audit
persists after the key is removed. Wallets with one key or none store nothing
new, except that a wallet with a key remembers the formats of histories
imported into it (`config_json` `histories`), which older builds ignore.

## Unclassified exchange movements

The first import that stores an `unclassified_movement` row
([Kraken transfers](imports.md#kraken-transfers)) records the
`unclassified-movements-v1` audit in the same transaction. Older Rust builds
do not hold such a row and would book it as a purchase or a disposal, so they
refuse to open that database. The audit persists after the rows are
classified. It changes no stored row and needs no semantics bump, because no
earlier build stored this kind.

## Remembered re-import answers

A `--changed-rows skip` answer ([re-importing a newer export](imports.md#re-importing-a-newer-export))
is remembered in the wallet's `config_json` under `changed_rows_kept`:
`{stored transaction id: [{"key": digest, "batch": import run}, ...]}`,
at most 16 per stored row. The versioned digest covers the incoming ID,
date, direction, asset, amount, fee, fee convention, kind, payment hash,
source account where available, fiat currency and exact rate and value.
Equivalent decimal spellings agree. Older digests lack those extra fields,
so the next occurrence needs one fresh decision. Rolling the run back (`imports rollback`)
retires the answer, so the same difference asks again; `batch` is null when
the run stored no row and so left nothing to roll back. It uses no new
table, so no schema group, migration or semantics bump: the answer changes no
transaction or journal input. Older builds and the released Python app keep
the key untouched and ignore it, so their imports and syncs fall back to
their own behaviour for these rows. The key is not part of the wallet's safe
projection (`wallets get`) or of the assistant's view. A wallet edit that
rewrites the configuration may drop it; the next import then asks again.

## Intentionally not inferred during upgrade

### Journal calculation semantics and older writers

Python and native storage install the same semantics columns, adoption audit,
processing-marker trigger and version-2 outflow migration. Native retained-journal
readers apply the same calculation-stamp requirement as the Python core.

Journal builds now stamp `profiles.journal_semantics_version` separately after
publishing their input markers. A trigger clears that stamp whenever a writer
updates the processing markers, including an older binary that cannot stamp
its semantics. The update also requires a stamp for an older binary's first
build in a new book. Required semantics survive that update. Report builders
refuse unstamped or incompatible journals even when input versions and counts match.
Graph readers mark retained custody edges stale, and diagnostics count these
books as stale. Daemon report reads and maintenance rebuild locally through the
same canonical freshness check; they do not acquire network consent by doing so.
A reader missing either semantics column fails closed. Rebuilding with current
Kassiber restores freshness. First-upgrade adoption is keyed on the
`journal-calculation-semantics-adoption-v1` audit, independently of whether the
stamp columns already exist. It records the affected book count and required
version, and requires a stamped rebuild of previously processed books, because
the earlier custody-hold correction applied to every such book. Adoption leaves
unprocessed books alone and preserves input markers. Raw observations, authored
reviews, retained journals and filed snapshots are not rewritten by this guard.

This protects reopen after an older binary rebuilds; it cannot make an older
binary's own reports correct. Use the current binary for accounting. The exact
`ca9a672f` partial-payout fixture covers older publication both before and after
a current rebuild, including repeated publication at an identical timestamp.

Calculation semantics version 7 includes the legacy pair fee validation blocker.
The pair migration requires version 7 for affected books, so an older writer,
including one stamping the Austrian version 2, cannot clear the review barrier by
publishing matching input markers. Previously stamped journals also require a
current rebuild under the shared freshness check. Retained journals and filed snapshots stay intact.

The existing `wages-acquisition-semantics-v1`, `rp2-pool-basis-semantics-v1`,
`custody-fail-closed-holds-v1`, `at-acquisition-valuation-support-v1`, and
`custody-partial-payout-pricing-v1` migrations require stamped semantics
version 1; `at-outflow-consumed-regime-v2` requires version 2,
`custody-legacy-pair-fee-review-v1` version 7 for their affected books,
`same-time-source-order-v1` version 8 for every processed book,
`price-currency-mismatch-hold-v1` version 10 and `cached-rate-age-v1`
version 11 for their affected books. Their
one-shot audits still record the upgrade, but are no longer the only protection
against accepting an older calculation. Future calculation changes must bump
the build semantics version and set the required version for affected books;
an audit sentinel alone cannot establish what generated retained journals.

### Retained authored facts

- Direct payout decimal precision lost through historical float conversion
  cannot be recovered. Existing authored terms are read as stored, including
  float-derived decimal tails; opening a book does not round or rewrite them.
  Use an explicit replacement review to correct the asserted economics.
- The partial direct payout projection correction changes rebuilt derived
  journals and live reports: residuals no longer inherit payout pricing or a
  carrying-value policy. The one-time `custody-partial-payout-pricing-v1`
  migration marks journals stale for exactly profiles with an active payout
  covering less than its whole source. Reports require `journals process`
  before using those journals again. This migration bumps input versions only
  for those profiles; initial semantics-stamp adoption above also requires
  previously processed books to rebuild. The
  `pre_partial_payout_ca9a672f` fixture was processed with pre-fix code and
  verifies refusal before rebuilding and corrected proceeds afterward.
  Missing residual prices can now block output rather than fabricate proceeds.
  Saved exports and filed snapshots remain unchanged; review any resulting
  report differences through the existing amendment workflow.

- A registered wallet or descriptor does not prove that the user imported the
  complete beneficial-ownership universe. Kassiber may clear technical
  quarantine for observed data; it cannot declare the book globally complete.
- A historical transaction is not upgraded to authoritative BDK/LWK evidence.
  Current observer provenance requires a current sync and matching committed
  graph/quantity hashes.
- A missing Whirlpool descriptor is not reconstructed from amounts, timing, or
  labels. Those signals can propose a gap; a reviewed bridge is the only action
  that carries basis across it.
- A legacy report-like row or exported file is not upgraded to a filed report.
  Filing is an explicit legal assertion, not a schema guess.
- An active component without its authored evidence commitments is not
  promoted. It stays visible and ineffective until valid evidence/review exists.

## Remaining fixture limits

- The Rust store migrates both original fixtures completely, authored pair
  consolidation included, to the exact rows Python's migration wrote (see
  [legacy custody migrations](#legacy-custody-migrations-in-the-rust-store)).
- The checked-in fixtures are plaintext. The Rust vectors repeat every
  comparison on disposable SQLCipher copies.
  These do not replace the separate SQLCipher page-format and passphrase tests.
- They do not simulate process termination at every migration statement;
  transaction/crash atomicity is covered by migration-specific tests rather
  than this scenario matrix.
- They do not prove that an unknown wallet was the user’s wallet. That fact is
  unknowable from a database alone and remains a user-reviewed boundary.


## Transaction page index

`idx_transactions_profile_page` is a nonunique covering index on
`transactions(profile_id, occurred_at, created_at, id, wallet_id)`. It changes
no row values, accounting authority, migration audit, or input version. Existing
indexes remain. Python fresh creation and the Rust creation transcript include
it; existing books defer creation from the base installer to the final ordered
compatibility step, after table rebuilds. The msat rebuild restores it too.
Python uses a savepoint and Rust a transaction. Both check the same stored
index definition and reject a conflicting definition without replacing it.
Unchanged creation is a no-op: no index rebuild, root-page change, or schema
cookie increment from this step. No `ANALYZE` or planner hints are used.

**Upgrade Rust before opening a book with the new Python build.** Rust at
`f261b9b2` rejects an additional index through its structural admission gate.
The gate remains strict. Older Python can ignore the additive index. Do not
remove the index to bypass admission; deploy the matching Rust build instead.

The page-index migration tests cover current books missing the index with
Python-first and Rust-first upgrades, plaintext and SQLCipher, complete typed
logical row dumps, subsequent opens, injected rollback and process termination.
The ordered matrix covers both historical fixtures and SQLCipher copies,
original authored-pair fixtures included.

Python's existing compatibility pass recreates unrelated indexes, views and
triggers on every open (a fresh control book advances `schema_version` by 36).
This change does not address that existing behavior. Whole-open schema-object
and row equality and isolated page-index cookie/root-page stability are checked
separately; whole-open Python cookie stability is not claimed.

See the [page-index implementation evidence](transaction-page-index.md) for
measurements and verification results.

## Native journal pre-build legacy numeric inputs

R4-10 changes no schema or stored values on open. The unregistered pre-build
stage preserves historical REAL/text storage classes and the Python stage's
lazy quantity conversion. Malformed reviewed integer text propagates its exact
Python refusal and rolls back the stage; it does not silently become a skipped
migration. An oversized valid integer becomes the same exact blocking migration
issue as Python, without a native fixed-width panic. Existing fractional-msat
truncation is retained only for parity; see the [R4-10 edge evidence](r4-journal-pipeline.md#r4-10-legacy-and-refusal-expansion).

Binary numeric prices retain their stored BLOB class and Python's chained
decimal refusal during processing, including rollback of earlier pricing writes.
The private comparison dump preserves infinite REAL bits rather than substituting
null; this adds no database or product format. See the
[uncovered numeric paths](r4-journal-pipeline.md#r4-10-uncovered-numeric-paths).

## Opt-in schema groups

### Imported originals and managed evidence

Encrypted projects create `managed_evidence` when storing a managed file
or migrating an existing one. `attachment_contents` follows the attachment
identity. A keep-decisions reset moves those bytes to
`parked_attachment_contents` until the corresponding decision rebinds.
Both plain and encrypted books add the optional `import_history` group
on the first recorded file import. `import_history` keeps the ordered profile receipts.
`import_history_changes` stores ordered typed previous values and links
runs to receipts. A wallet configuration change includes the wallet ID
so it remains identifiable after a profile move renumbers the rows.
Removing a wallet or its public keys deletes that wallet's
saved configurations and clears the affected receipts' checksums in the
same transaction. An empty checksum prevents preview and reversal. The
receipt stays in sequence so a reversal cannot skip over it.
These values inherit the book's encryption setting and
remain in plain text in unencrypted books. The import and its history
commit together. Older books
get no invented before-images. Full wipe clears both tables for that
profile. Separation copies a profile's history, but a different database
instance cannot replay the old changes. Network partition refuses books
using this feature. Older Rust builds that do not know this group refuse
the database after first use.

The `import_evidence` group stores `import_originals` by profile and digest,
`import_sources` by run and digest, and `import_evidence_links` for transactions
including previously existing payments. After a [re-import](imports.md#re-importing-a-newer-export),
an earlier run's `import_sources` row can point to a more complete export.
`import_batches` retains the name and digest of the actual input. The book
removes the old bytes only after the last source releases them.
A full wipe clears the profile's
evidence. Project separation transfers these tables. Network partition
refuses profiles with binary evidence. Older Rust builds that do not know
these groups refuse to open the project database after first use.

### Assistant working copies

The first successful **Keep in this book** or custom analysis save in
an encrypted book creates the optional `assistant_files` table. Older
Rust builds without that group can refuse the entire project even after
the last copy is deleted. Listing files does not create the table.

Each profile owns up to 256 copies totaling 256 MiB, at most 25 MiB each.
Identical bytes reuse the same id and filename within that profile.
The database must stay within 3,840 MiB to leave backup headroom.
Profile deletion cascades to its copies. Copies have no accounting or
import provenance role.

### Bitcoin account memberships

The first successful [Bitcoin account group](desktop.md#bitcoin-account-groups)
save creates `bitcoin_account_memberships` and `idx_bitcoin_accounts_group`
atomically. The schema and network-bound account identity hashes match the
existing `bitcoin_accounts` format. A membership belongs to one wallet and
cascades on wallet deletion. A network partition copies only selected wallets'
memberships and includes them in its preview digest. Group edits leave the
journal input version unchanged. Older Rust builds without this optional
schema refuse every book in the project database after first use, even
after the last group is dissolved. The released Python app (v0.22.78)
ignores the extra table and index. The editor checks whether the table exists to
warn before the first save. A book-scoped MCP grant cannot enable this
project-wide schema. The user can authorize the first save in the desktop
editor or through an individual confirmation in desktop or terminal chat.

The first saved signer name or [signature check](daemon.md#signature-checks)
creates `bitcoin_signer_events` with its wallet index (group `bitcoin_signers`)
and two lookup indexes (group `bitcoin_signer_lookup`) atomically. The
definitions match the experimental Pro build, so either build reads the
other's records. A table without the lookup indexes is admitted and gets both
on its next write; a partial group is refused. Records belong to one wallet and
cascade on wallet deletion. A network partition copies only selected wallets'
records and includes them in its preview digest. They leave the journal input
version unchanged. Rust builds without this group refuse the project database
after first use; reading an unchecked payment or an unnamed wallet does not
create it.

Some features keep their rows in tables a book gets only on first use
(`crates/store/fixtures/optional-schema.json`, one key per group;
`crates/store/src/optional.rs`). A book that never used the feature has none
of the group's objects; once one exists, admission expects the whole group
exactly as the fixture defines it. The first group is `provider_trade_holds`,
Bisq trades the importer [holds for review](../exchanges/bisq.md#holds-and-refusals).

- **Older Rust builds refuse such a book**: admission refuses a table its
  manifest does not know (`requires_python_migration`); the store test
  `opening_refuses_a_table_this_build_does_not_know` pins it.
- **The released Python app (v0.22.78) opens it and ignores the holds**, as it
  ignores every journal correction since its release, so its own journals
  would book a held deposit as a disposal; use the current app for accounting.
  Its rebuild updates the processing markers, and
  `trg_journal_semantics_unstamped` clears the semantics stamp, so the current
  app rebuilds with the holds on its next open
  (`a_v0_22_78_rebuild_leaves_holds_journals_stale`). No semantics bump is
  needed; writing a hold invalidates the book's journals.

The second group, `bank_statements`, holds the tables of the
[bank-statement import](bank-statements.md). Older Rust builds refuse a book
that has them in the same way; the released Python app opens it and ignores
them. No journal reads them, so its journals are unaffected. Each group is
expected on its own (`groups_are_expected_independently`).

The third group, `merchant_evidence`, holds the source-neutral merchant
records a sync reads ([Coinos invoices](coinos.md#merchant-invoices)): one
row per invoice and the wallet rows it names by external id (a link
resolves only to a unique included row, so rows `--changed-rows import`
stored twice are named by none). Older Rust
builds refuse a book that has them
(`the_merchant_group_is_opt_in_exact_and_refused_by_older_builds`); the
released Python app opens it and ignores them, and since no journal reads
them its journals are unaffected. BTCPay's own provenance stays in
`btcpay_provenance_records`; moving it into this group is a follow-up
(TODO.md).

`btcpay_coins` holds the coins a BTCPay store's wallet listed at its last sync.
The first such sync creates it, so from then on older Rust builds refuse the
project (`btcpay_coins_are_opt_in_exact_and_refused_by_older_builds`). No
journal reads it.

## Testnet4 network bindings

`book_network_bindings.environment` carries a CHECK listing `main`, `test`
(testnet3), `signet` and `regtest`. A project gets a wider definition that also
lists `testnet4` only when a book in it is first bound to
[testnet4](book-networks.md#testnet3-and-testnet4): `networks bind` (and the
bind inside a network partition) calls
`kassiber_store::network_bindings::ensure_testnet4` inside its write
transaction. It renames the table aside, creates the wider one, copies every
row with its rowid unchanged, drops the old table and recreates the table's
four triggers exactly as the manifest defines them, after the copy, so the
chain-index clock does not move and the immutability trigger never fires. A
failed bind rolls the rebuild back. The definition is the manifest's with
`'testnet4'` inserted after `'test'`; nothing else changes.

- **This build accepts both definitions.** The structural gate expects the
  wider table when the stored one is exactly it, and the manifest's otherwise;
  any other drift still fails closed.
- **Books never bound to testnet4 keep the manifest's layout**, including new
  books, existing ones bound to `test` or `main`, and the frozen dumps.
  Existing `test` bindings are never relabeled.
- **Older Rust builds refuse a project with the wider table**: their structural
  gate knows only the manifest's CHECK
  (`a_rebuilt_book_reopens_and_older_rust_builds_refuse_it`). The released
  Python app (v0.22.78) has no such gate and opens it, but does not know the
  `testnet4` environment, so it cannot use a testnet4 book; use the current app.

## Storage added by main #675 to #708

Main after #654 added four storage changes. Python fresh creation includes
them; existing books receive them in `ensure_schema_compat`, and the Rust
store runs the same steps at the same positions of its ordered pass:

| Change | Existing books |
| --- | --- |
| `transactions.pricing_review_accepted_price` (#708) | Added after `pricing_quality`, and again after the msat rebuild, whose fixed column list drops it from a legacy REAL-typed table |
| `ai_providers.agent_access TEXT NOT NULL DEFAULT 'full'` | Added after `omit_store_field`; every existing provider stays `full` |
| `ai_provider_checks` | Created by the base schema, then by `_ensure_ai_provider_checks_schema` after the secret-reference table |
| Custody AI audit `consent_decision` CHECK widened to `mode_auto`, `mode_full_access`, `mcp_host` | Rebuilt once after the custody leg-role rebuild and before the projection view: foreign keys off, one immediate transaction, rows copied by Python's exact column list, row count checked (`custody_schema_migration_failed` if it changes), index and immutability trigger restored. A table that already admits all three values is left alone |

None of them writes a migration audit; they are schema steps, not semantic
migrations, so books keep the same ledger. A rebuilt or altered table keeps
the migration's own SQL spelling, as in Python, and the structural admission
gate accepts it.

Coverage: `pre_sync_bae01537b.sqlite3.gz.b64` (a processed Austrian book
with an AI provider and narrow-CHECK audit rows, written by main #654) joins
the historical fixtures, so the exact first-pass dump, Python reopen and Rust
re-migration comparisons run on it in plaintext and SQLCipher.
`tests/test_rust_store_migrations.py` also compares the audit rebuild with
Python's step, kills it at each checkpoint and resumes in either runtime,
opens a current Python book holding rows in every new object with Rust (both
open modes) without any change, and alternates Rust and Python opens of a
Rust-created book with no migration loop.
`crates/store/scripts/mutations.json` breaks each step and the refusal rules
one at a time (`crates/store/scripts/mutation_check.py`); every entry fails
a Rust store test.

Rust tests that rebuild their books from the manifest carry frozen Python
dumps cut from the older schema. `tests/rust_port/upgrade_schema_dumps.py`
upgraded them for these steps, filling in each added column's default and
the empty table, as this compatibility pass does. A later additive column
can extend its `ADDED` list. A step that backfills other values, drops a
column or reorders one needs its vectors regenerated instead. Whole-book
checks compare their table names with `kassiber_store::table_names()` or
`tests/rust_port/book_schema.py`, not with a fixed count.

**Newer layouts.** The Rust store refuses a book carrying any object, column
or migration audit it does not know (wire code `requires_python_migration`,
kept from the coexistence period), in both its admission-only and migrating
opens, before writing anything. Python did not: its open was additive and left
unknown tables, columns, indexes, triggers and audits in place. The asymmetry
is deliberate. A Kassiber binary must not run accounting on a schema written
by a newer build; upgrade Kassiber instead.

**Unreleased development leftovers.** A book a development build (an unmerged
branch or an intermediate `main` commit) opened can carry schema no release had, which the Python
releases then ignored. The migrating open repairs the known ones as the last
step of the ordered pass (`crates/store/src/unreleased.rs`), with no prompt,
before the structural gate runs; the admission-only open still refuses them.
Each repair matches its leftover exactly, so an object a newer release creates
is still refused, and never discards rows:

| Leftover | Origin | Repair |
| --- | --- | --- |
| `transaction_metadata_sources` (with or without `managed_labels_json`) | unmerged BTCPay follow-up, April 2026 | dropped while empty; a populated table is kept and refused |
| `source_funds_links.chain_data_confirmed DEFAULT 1` | the unmerged source-of-funds branch before its squash merge (2026-05-09); `main` always had `DEFAULT 0` | table rebuilt under the current definition, rows copied as stored, foreign keys off so no cascade fires |

Add an entry when a book from a development build is refused: name the
leftover's exact shape, keep populated data refused, and add the repair's
tests and mutation entries (`unreleased-*` in `crates/store/scripts/mutations.json`).

## Legacy custody migrations in the Rust store

Python's `ensure_schema_compat` handed three book migrations to the custody
core, because they need the component validator or the gap matcher. The
store's ordered pass runs them at the same positions through
`kassiber_store::custody_hooks`. The product binary installs their
implementation, `kassiber_transfers::legacy_migration`, at start-up
(`crates/kassiber/src/main.rs`) before any command runs, so every migrating
open in the process gets them: CLI, daemon and desktop, `backup export`,
`secrets init`/`rekey`, the open after a restore, and broker children. A
library open that did not install them refuses a book that needs one with
`unsupported_schema_layout` (`migration_step`, `reason`) before the step
writes anything. No older book needs Python to open.

| Step (Python) | Position | Books | What it writes |
| --- | --- | --- | --- |
| `backfill_legacy_componentless_review_relations` | after the review relation backfill, before the immutability triggers | dismissed componentless gap reviews without a complete relation set (main checkouts of 2026-07-15) | relations and completeness header only when the current matcher, without journal claims, finds a candidate with the review's gap id and full candidate fingerprint |
| `refresh_legacy_authored_components` | after the immutability triggers | `transaction_pairs`/`direct_swap_payouts` without a component (v0.21.0 to v0.22.55), unresolved `custody_authored_migration_issues` | deleted rows: a component authored, activated at review time and superseded at deletion time; connected pair groups: one component, reusing an exact active one or revising the group's lineage; payouts: one conversion; Python's stable ids, hashes, terms, evidence and change reasons |
| `mark_legacy_pair_fee_reviews` | before the price-currency audit | active quantity components with a `reviewed_residual:network_fee` fee leg and no `custody-legacy-pair-fee-review-v1` audit (v0.22.56 to v0.22.78) | the audit with the counts of components whose validation reports `legacy_pair_fee_allocation_review_required`, and the invalidation of their books with semantics version 7 |

Each step commits as one immediate transaction; the earlier steps of the pass
stay committed, as in Python. An interruption leaves none of the step's
writes, and the next open completes the same migration. A legacy row whose
consolidation fails with a review-level refusal keeps no component and gets
an unresolved migration issue, which journals hold as
`custody_authored_migration_incomplete`; every later open retries it, as
Python does. Any other failure rolls the step back and refuses the open
(`custody_migration_failed`, with the failure's `error_code`).

Admission follows Python's open. A book with unresolved migration issues, or
with a dismissed componentless review the matcher could not match (it stays
unscoped and grants no authority), opens; before this port the Rust binary
refused both. The `legacy_pair_components` admission probe flags only a legacy
row the migration would still pick up: unlinked, reachable through its
transactions and not held by an unresolved issue.

The component normalizer also checks a payout's value per reviewed BTC, as
Python's `normalize_economic_terms` does, so a payout whose implied rate is
outside the supported price range becomes a migration issue in both runtimes.

Coverage: `crates/transfers/tests/legacy_migrations.rs` migrates frozen input
books with the product open (pinned clock and identity) and requires the
complete typed dump Python's `open_db` produced from the same input, plaintext
and SQLCipher, then an unchanged reopen; it also interrupts the consolidation
and the fee review at their commits. The inputs (fetched test data under
`crates/transfers/tests/data/legacy_migrations/`) are the historical fixtures,
the books Python's legacy-custody tests migrate
(`tests/rust_port/capture_legacy_books.py`) and era-shaped books for the
outcomes those tests lack (`tests/rust_port/build_legacy_scenarios.py`);
`tests/rust_port/gen_legacy_migration_vectors.py` froze the Python dumps.
`crates/kassiber/tests/black_box/legacy_migrations.rs` opens such books with
the binary. `crates/transfers/scripts/legacy_migration_mutations.json` (suite
`transfers-legacy-migrations`) breaks each rule. The review-scope test's
half-migrated book, whose rebuilt relation table lacks its foreign keys, is not
a vector: the structural gate refuses that drift by design.

## Stored values Kassiber refuses

Some stored values have no exact Rust reading: NaN or infinity, integers
beyond 64 bits, and text with an unpaired surrogate (plus collections where
text is expected). Python's open read them with CPython semantics where a
migration step or the admission gate converts them, and raised on several of
them anyway (`int(nan)`, an integer SQLite cannot store). This is a deliberate
refusal, not a gap to port (owner decision 2026-11-11): Kassiber does not open
such a book.

The refusal is `unsupported_schema_layout` with details
`{"reason": "unsupported_stored_value", "value": ...}`, where `value` is
`non_finite_number`, `integer_beyond_64_bits` or `lone_surrogate` when the
site knows the shape, and a message that names it (for example "this book
stores NaN or infinity where Kassiber needs an exact number"). No message
mentions Python. The refusal sites are the migration conversions
(`compat_backfill.rs`, `compat_ownership.rs`, `compat_liquid.rs`,
`compat_custody.rs`, `compat_json.rs`) and the gate's stored JSON
(`schema.rs`: wallet `config_json`, pending payment-hash `raw_json`, gap review
`snapshot_json`). Values the migrations read exactly with Python's JSON rules,
such as NaN in a field they only copy, are not refused.

Nothing is written before the refusal. A book whose objects differ from the
current schema by type and name, or that lacks a required audit, is first
copied into memory (a SQLCipher book through an attached plaintext memory
database, never a file) and migrated and gated there
(`crates/store/src/stored_values.rs`); a stored-value refusal there refuses the
open before the journal-mode change or any migration step touches the file.
Any other outcome of that rehearsal is left to the real pass. A book whose
names and audits are current skips the copy: its pass has no layout work, and
the gate refuses before any change. The rehearsal draws identities from a
counter, not SQLite's random generator, so the real pass writes the ids it
always would.

Coverage: `crates/store/src/stored_values.rs` tests open books holding each
shape, in a migration input (the legacy gap projection's input version, an
inline ownership policy's text) in plaintext and SQLCipher, and in the gate's
JSON in a current and a legacy layout, and require the code, message, hint and
details and every file beside the book byte for byte unchanged. The `store`
mutation suite (`stored-values-*`) removes the rehearsal, never detects a
pending layout, swallows the refusal, and blurs each shape and the message.

The additive nullable `profiles.disposal_order` column leaves existing books on their country default. Austria defaults to Neu first. Changing the effective order invalidates journals through the profile input version.
