# Smart Import

Open **Wallets & sources → Smart Import** in an existing book, or choose
**Start with files** on the Welcome screen and finish creating the book first.
Choose local transaction exports with **Choose files** or **Choose folder**,
or drop them on the page. Put only exports in the folder. Leave out wallet
backups, keys, recovery words and unrelated private files.

Inspection reads the files locally. It never uploads them, runs OCR, calls
an AI provider, fetches prices or starts a sync. It saves no attachment,
wallet or transaction. **Clear preview** returns to the manual source catalog.

## Review and confirm

1. Check each numbered source, its UTC date range and asset count. A date
   range describes the rows present. It cannot prove the export is complete.
   Expand the overlapping files to inspect alternatives. Expand the duplicate
   and omitted counts for details about files that need attention.
2. Choose **Import plan**. Kassiber runs the provider readers on a private
   in-memory copy of the active book. Check the existing or proposed wallet,
   asset scope and counts of new, updated and skipped transactions for each
   file. Check whether a new wallet will save the file path for sync.
   A provider can refresh existing metadata or prices.
3. Deselect any unwanted files. Linked files are selected together because
   each file's counts depend on the earlier files. **Select all** covers every page. The import
   button confirms the selected files together. If the proposed destinations
   are wrong, go back and use the individual source setup instead.

Confirming files found in a folder or its subfolders authorizes a one-time
import. Only a delimited file selected directly can become a new wallet's
sync source. A directly selected delimited file takes precedence over a
folder copy in either order. Among directly selected copies, the first wins.
The preview keeps each file's original number. The plan binds the chosen
copy's number, path, selection method and exact bytes. A later sync reads
the current contents of that path. Workbooks are always one-time imports.
Linked files are one-time imports too, since no single path represents
the whole history. Existing wallets keep their sync settings.

Kassiber rechecks the files and book at confirmation. It writes the selected
wallets, transactions and import runs in one transaction. A stale plan, failed
import or changed effect rolls back the entire selection. The local journal
step runs once after commit. If journal processing fails, the imports remain
saved. Check journal status before reporting.

Each file has its own [import run](imports.md#import-runs-and-rolling-one-back).
Check those runs before retrying an interrupted confirmation. A rollback of
one run can remove eligible new rows but cannot reverse all updates to
earlier records.

## Statements and public wallet files

Bank statements and public wallet policies never join the import plan. Each
opens its own review after Kassiber reads the file again and compares its
content with the preview.

- **Find payments** compares up to 250 rows of a recognized statement with
  Bitcoin activity in **Transactions → Matches**. This saves nothing until a
  separate [confirmation](bank-statements.md#confirm-estimate-or-undo).
- A public descriptor or supported public wallet export fills in the
  watch-only setup. Check the policy, [network](book-networks.md) and first
  receiving address before saving. Sync is off.

## Wallets with a password or passphrase

For **Sparrow**, open the wallet in Sparrow. Its file password unlocks the
file. A BIP39 passphrase selects a wallet, and a typo can produce another
valid wallet. Enter both only in Sparrow. Choose the intended account and
copy **Settings → Output Descriptor**. In Kassiber choose **Add descriptor**
to paste it, scan a QR code or open a public export. Compare the first
receiving address at index 0 with Sparrow before saving. Repeat for each
account or passphrase you use.

Encrypted Sparrow headers, legacy wallet JSON and possible `.mv.db`
databases lead to this empty form. Other applications also use that database
format. The hint never selects or decrypts a database.
Sparrow [omits the public key for hot keystores](https://github.com/sparrowwallet/sparrow/blob/master/src/main/java/com/sparrowwallet/sparrow/io/db/KeystoreDao.java#L72-L74)
and [derives it when opening the wallet](https://github.com/sparrowwallet/sparrow/blob/master/src/main/java/com/sparrowwallet/sparrow/io/Storage.java#L156-L201).

If a selected JSON file contains private fields alongside a readable public
account, Smart Import can recover the public part in two cases.

- A standard Electrum wallet with a single BIP32 keystore and a supported
  extended public key. The key prefix determines the script. Individually
  encrypted private fields can stay encrypted.
- A single public `descriptor` with an optional matching `change_descriptor`
  and separate seed, mnemonic or private-key fields. Unrecognized fields
  in this format block the handoff.

The isolated reader skips private fields. It cannot verify that a public
key belongs to a seed. Check the first receiving address in the original
wallet. A fully encrypted file or a seed alone cannot supply an account.
The original file stays unchanged.

## CLI

Use the same paths in the same order for planning and confirmation. Repeat
`--path` for several files or folders. Inspection works without a book.
Planning and confirmation use the active book. In a project configured for
[brokered access](operator-broker.md), all three commands require a running
broker with a suitable lease, including preview.

```sh
kassiber --machine wallets inbox-preview --path ./exports
kassiber --machine wallets inbox-plan --path ./exports
```

Check `data.files`, then review the destinations and effects in `data.items`.
An item with `save_sync_path` set to `true` will save the selected file path
for future sync. Changing a folder argument to a file requires a new plan,
even if both selections yield the same export.
The indices in `data.review` require individual review. Use the exact
`data.token` from the plan and repeat `--select` for each approved file.
Select all or none of the indices in each `export_group`. To import just
one version, plan again with only that file.
For example, after reviewing files 2 and 4 and setting `TOKEN` locally, run

```sh
kassiber --machine wallets inbox-apply --path ./exports --token "$TOKEN" --select 2 --select 4 --confirm
```

A missing confirmation, duplicate index, empty selection or index outside
the plan cannot apply an import. Treat digests, tokens and wallet labels as
private. The [desktop daemon](daemon.md#desktop-invoke-contract) uses the same
Rust implementation. These file operations are unavailable to chat and MCP.

## What the preview means

File indices start at one in selection order, with children of each folder
visited in sorted order. The preview omits paths, file names, raw rows and
parser messages. It returns a format and a reason for each status.

| Status | Meaning |
| --- | --- |
| `ready` | A provider reader validated the export. Check the destination and overlap findings before confirming. |
| `needs_input` | A heading or format suggests a source that needs setup, mapping, evidence review or additional checks. |
| `duplicate` | See `duplicate_of` for the chosen copy, which may have a later file number. The same bytes, identical validated tables or the same public wallet policy (`same_descriptor`) count once. |
| `unsupported` | The content could not be identified. |
| `blocked` | The file was unsafe, unreadable, opaque, over a limit or flagged by secret screening. |

A table comparison includes the provider, heading, all cells and row order.
A byte order mark, CSV quoting or line endings between records can differ.
The plan still binds the exact selected bytes. It preserves repeated rows.

Separate validated exports can overlap. Kassiber compares movements at the
same time, in the same asset and direction. It checks kind, quantity, fee
and fee treatment, currency, execution value, and known venues and original
references. For example, a Bitvavo transaction ID can also appear in
Blockpit. A Bitvavo buy and a swap that share a reference and an inbound BTC
leg require review if their times differ. Fees remain separate. The overlap
check rejects BTC and LBTC amounts and fees that still have sub-millisatoshi
precision after parsing. It cannot detect rounding that already happened in
a provider reader. Repeated movements at the same time across different
readers require review. The
`overlaps` summaries count possible matches and conflicts for each file pair
and list the reasons for differences.

For versions from the same reader, Kassiber compares complete normalized
records including their frequency. When no single version covers the
history, matching records at shared times can link files in an `export_group`.
The plan simulates them in file order in one wallet. Two payments without
IDs in one Ledger Live export stay separate even if an earlier export
contained only one. Conflicting records go to individual review. This
includes a purchase in a tax export that disappears on one date and
appears on another with otherwise identical details.

If one export covers every entry in an overlap group, the preview can
suggest that file in `suggested_source`. It can also suggest complementary
whole files in `suggested_sources` when they cover every entry without
overlapping each other or splitting simultaneous legs. A tie between readers, conflict or
incomplete comparison prevents a recommendation. Suggestions never merge
rows or decide ownership, custody, basis or tax treatment.

A destination can match an existing compatible wallet by an active import
of the same bytes, by complete matching records from the same reader, or
by provider transaction IDs with matching details.
A name, amount or tax export's exchange label alone cannot pick a wallet.
The plan holds back uncertain destinations, corrections, competing exports,
possible overlap with another wallet and known provider references repeated
at different times. Separate exports from the same provider may propose
separate new wallets. If they belong to one account, use manual setup.

## Supported sources

Smart Import shares the [provider readers](imports.md) and their currency,
fee and precision checks. It can plan whole exports for the following sources.

- Bitstamp RFC 4180 transaction history, Binance transaction history,
  Bitvavo, Bitcoin.de and individual Bitfinex reports in supported CSV
  layouts. Use one account per file. Bitcoin.de and Bitfinex read BTC only.
- Ledger Live operation CSVs with dates and no skipped operations.
- CoinTracking and Blockpit transaction exports, including delimited files
  and simple single-sheet XLSX tables with the same headings. Use complete
  exports. Workbooks need one visible table starting at A1 without hidden
  rows or columns, formulas, merged cells, comments or links. Stored values
  determine amounts. An exact replay can match the wallet from an active
  import even if you renamed the workbook. A newer export can match by
  unchanged records. If the workbook has changed and
  no eligible match identifies the existing wallet, Smart Import leaves it
  for individual review. Use the individual source setup to select the
  intended wallet and a supported export.

Mixed exports include the supported crypto assets, swap legs and fees.
Existing wallets keep their asset scope. Missing prices stay unresolved.
No blockchain observer is created.

Other recognizable headings, BIP329 labels, generic tables, PDFs and photos
can lead to manual review only. No signing material or wallet database is
imported. Screening cannot prove an arbitrary file safe.

Try the [synthetic exports](../../crates/kassiber/tests/fixtures/smart_import)
in a disposable EUR book. Blockpit covers the two purchases found separately
in Bitstamp and CoinTracking. The other CoinTracking export contains swaps
and a fee in a third asset. Check the two proposed wallets, then confirm
both. A fresh plan for the same exports should add no transactions.

## Limits

- Choose 1–512 local paths. A walk counts roots, folders and children toward
  512 entries, descends at most eight directory levels and checks a
  30-second budget between entries. A read or parser can finish later.
- Regular files are limited to 8 MiB each and 32 MiB in total. Links, special
  files, parent traversal and network path syntax are rejected. Use local
  storage. Unix opens each component without following links and uses the
  opened directories to list and open children. Windows checks each
  component for reparse points and verifies the opened file's path and
  identity before reading. An operating system can present a mounted share
  as a local path.
- Delimited text uses UTF-8 with an optional byte order mark, up to 20,000
  data records, 128 columns and 250,000 cells. Spreadsheet candidates use
  the bounded ZIP and XML reader.
- Overlap analysis allows 40,000 records, 40,000 comparisons and 2,048 file
  pairs. If `truncated` is true, choose smaller groups and inspect again.
  A partial scan cannot authorize a batch.
