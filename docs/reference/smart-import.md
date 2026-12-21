# Smart Import

Use the import inbox to inspect a mix of local files before choosing a
connection. Choose **Start with files** during setup and finish creating
the book, or open **Wallets & sources → Smart Import** in an existing book.
Drop files or a folder there, use the picker, or run the same read-only
inspection from the CLI.

```sh
kassiber wallets inbox-preview --path ./exports --path ./older-statement.csv
```

Select a folder containing **exports**. Keep signing keys, recovery words,
wallet backups and unrelated private files outside it. Prefer a public
output descriptor and, separately, any BIP329 labels.

Inspection uses the Rust readers on this computer. It creates no wallet,
imports no transaction, stores no attachment and sends nothing to a model.
It starts no OCR, network lookup, price fetch or wallet sync. The result is a
list of proposals.

## Import a folder with one confirmation

Choose **Import plan** on the desktop after a complete inspection. Kassiber
tries the eligible exports on a temporary copy of the book in memory. Each
line shows the file number, asset scope, proposed new or existing wallet
and how many transactions would be added, updated or skipped. Review the
destinations. Select all across pages or clear individual files, then
confirm the selection once. You can go back to set up a file individually.
A repeated row counts as skipped when it brings no new information.
A new price, a change in its source or new payment details can update
an existing row without creating another transaction.

If the bank or exchange offers a fresh export every month, you can leave
the overlapping rows in place. Use the same wallet for the same account.
For example, a January–March export and a February–April export with matching
records for February and March can go into one wallet. On a new book, the
plan counts January through April once. If January through March are already
in that wallet, it adds only April. There is no need to remove individual
rows before importing. If both files contain two equal payments made at
the same time, both payments remain in the book. A third matching payment
in the newer file adds one.

Ledger Live can show two accounts receiving the same amount in one
transaction. Keep the **Account Name** column and both rows. Each account
gets its own booking under the original operation hash. For a later export
that adds another account to the same operation, include the original rows
so the plan can verify the destination. A hash alone cannot choose a wallet.

The plan can suggest the most complete file, complementary whole files or
a group of overlapping versions. Select or clear the whole group together.
Check the account and destination on the plan. Unrelated files from the
same provider can propose separate wallets. If they belong to the same
account, choose that wallet in individual setup. Competing versions,
uncertain matches, incompatible prices, corrections and possible overlaps
with another wallet stay out of automatic selection. Bank statements,
wallet policies and files that need input keep their own review steps.

Kassiber checks the files and book again when you confirm. If a selected
import fails or its effect changes, the entire selection rolls back,
including any new wallets. After success, the desktop shows totals and
leaves the other sources available. It refreshes journals once after the
commit. If this step fails, the imports remain saved. Check journal status
before reporting. Each file has its own import run. If confirmation was
interrupted, check those runs before trying again.

## Wallets with a password or passphrase

For **Sparrow**, open the wallet in Sparrow. Its file password unlocks the
file. A BIP39 passphrase selects a wallet, and a typo can produce another
valid wallet. Enter both only in Sparrow. Choose the intended account and
copy **Settings → Output Descriptor**. In Kassiber choose **Add descriptor**
to paste it, scan a QR code or open a public export. Compare the first
receiving address at index 0 with Sparrow before saving. Repeat for each
account or passphrase you use.

Certain encrypted Sparrow headers, legacy wallet JSON and possible
`.mv.db` databases lead to this empty form. Other applications also use
that database format. The hint never selects or decrypts a database.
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

## Try it with sample exports

Drop the [sample folder](../../crates/kassiber/tests/fixtures/smart_import)
into a disposable book. The four files illustrate two separate decisions.

1. The Bitstamp purchase also appears in Blockpit. The older cash purchase
   appears in both Blockpit and CoinTracking. Compare the dates, counts and
   overlap warnings. In this example **Blockpit** contains both purchases.
   Smart Import suggests Blockpit and groups the two smaller files under
   **Show overlapping files**. Review the new historical wallet in the
   import plan. The file contributes two purchases totaling 0.03 BTC for EUR 800.
   Importing that file into the same wallet again adds no purchases.
   Importing the competing files into other wallets could double count them.
2. The other CoinTracking export has four assets. Review its separate
   historical wallet and confirm both exports together. Smart Import keeps
   all supported crypto. Follow the
   ETH → USDT → BTC trades and BNB fee. The swap prices are missing. Check the original
   records before using that history for tax reporting.

In your own book, check which accounts and dates each file actually covers.
If no single export covers the period, review remaining activity using
[Review → Tools → Compare a tax export](imports.md#checking-cointracking-or-blockpit-against-the-book). Smart Import
cannot yet combine selected rows from different files.

## Reading the result

The desktop shows the sources you can act on first. Copies, blocked files
and unsupported formats take no space in the list or its page count. Expand
the counts below it for file numbers and recovery steps. If no source is
usable, the steps appear immediately. Clear the preview to pick a source
manually. Original files stay untouched.

The CLI and `ui.wallets.inbox_preview` return `files` and `truncated`.
Each file has a one-based `index`, `format`, `status` and `reason`. Where
available, `rows` counts the data records inspected. The index refers to
the current selection, in input order with each directory visited in sorted
order. File names, paths, raw rows, descriptor text and parser messages stay
out of this result.

For validated exports, `coverage` gives the earliest and latest observed UTC
dates and the number of distinct crypto assets represented in the parsed
records, including separate fee assets. These bounds cannot establish that
the export includes all activity in the interval.

| Status | Meaning | Next step |
| --- | --- | --- |
| `ready` | A provider reader validated the export. A mixed history uses the full supported crypto scope, including swap legs and fees. | Review the proposed connection, account, coverage, scope and possible overlaps before importing. |
| `needs_input` | A likely source needs a choice, has a conflicting layout, requires the dedicated reader or serves as evidence. | Use the appropriate route below. A recognized heading alone cannot validate a transaction. |
| `duplicate` | The same bytes, identical cells in a validated provider table, or the same validated public descriptor (`same_descriptor`) already appeared in this selection. | Refer to `duplicate_of`. Different exports can still describe the same movement. |
| `unsupported` | The content could not be identified. | Check the original export and use a dedicated reader when available. |
| `blocked` | The file was unreadable, unsafe, over a limit, an unsupported archive, opaque, or flagged by local key or secret screening. | Obtain a smaller, readable public export. A blocked item has no handoff to mapping, attachments or chat. |

A validated provider table counts once when the
provider, header, every field and row order match. A BOM, CSV quoting or a
different line ending between rows can vary. The selected file still has
to match its original bytes. Repeated transactions within it stay intact.

For separate validated exports, `overlaps` identifies other file indices with
the same timestamp, asset and direction. A single record on each side with
equal kind, amount, fee, fee inclusion, currency and execution value counts
as a possible match. Known venues and original references must also agree.
Differences in those terms or multiple records in that
group count as a conflict. For each file pair, `reasons` lists the differences
found across its conflicting groups. These can be `source`, `reference`,
`time`, `kind`, `amount`, `fee`
(including how it was applied), `currency`, `execution_value` or
`multiple_records`. Repeated entries at the same time can be legitimate.
This summary cannot tell which entries to keep.

For versions from the same reader, Smart Import also compares the complete
original records, including accounts, times, references and fees. It counts
identical occurrences separately. If one file covers every occurrence,
`suggested_source` identifies that file. For equal complete versions the
first one suffices. Otherwise `export_group` can link overlapping files
when each shared instant has the same set of receipts and at least one
version shows every occurrence at that instant. Two copies of a payment
in one version and three in the next count as three. A partially matching
swap or a shifted reference requires review.

For different sources, a single covering file must be strictly larger and
match each other file in full. An incomplete scan prevents recommendations.
Expand folded files to inspect alternatives. A suggestion never changes
the book.

Sometimes two exports cover different years and a third overlaps both.
If unique movements require several files, the inbox can suggest them
together in `suggested_sources`. They must cover every movement in the
group, have no overlaps with each other and keep simultaneous legs together.
Choose **Show overlapping files** to inspect the remaining exports. The
folder plan checks destinations before offering a combined confirmation.
It also holds back exports when the same known provider reference, asset
and direction appear at different times.

Ready exports and recognized statements include a SHA-256 `digest` of the
selected bytes. A plain public output descriptor export has a separate
fingerprint over the canonical public descriptor. Blank lines, a UTF-8 BOM
and whole-line comments beginning with `#` are discarded. Every remaining line
must be a valid public descriptor and the full set must describe one policy.
The reader checks the branches and compares the derived address previews.
Only this reconstructed descriptor can prefill watch-only review. Inspect
the addresses and network before saving. Sync is off. Other recognized
wallet formats can still require manual setup. No private wallet database
is opened or decrypted. A `public_only` result uses a separate selection
fingerprint over the reconstructed descriptor. Matching public policies
still count as duplicates across both formats in one selection.

Treat these fingerprints as private. On explicit desktop selection, the native
`ui.wallets.inbox_select` route scans the supplied selection again and requires
the same index, eligible status and digest. For a ready export it returns a
local path and an import preview token bound to the profile, format and file
contents. The provider reader uses the verified in-memory bytes. A stale
selection needs a new inspection. A digest alone authorizes no book change.
Both individual selection and the folder plan look for a destination in
the active profile.
A single eligible wallet can match by a previous import of those exact
bytes, compatible provider transaction IDs, or the same original export
records. A renamed or reordered file can therefore lead back to the same
wallet. Excluded transactions and rolled-back runs cannot establish a
destination. A matching amount or a tax export's exchange label alone is
insufficient. Conflicting records, multiple destinations or an incomplete
lookup leave the decision to you. Verify the destination before confirming.
The path-based routes are unavailable to AI tools.

## Reader inventory

The [imports reference](imports.md) owns each provider's validation, fee
interpretation, currency support, wallet compatibility and re-import rules.
These are the entry points from a mixed selection.

| Source | Inbox treatment | Review and authority |
| --- | --- | --- |
| [Bitstamp](bitstamp.md) transaction history | Native validation of the RFC 4180 transaction export. A legacy layout, missing account, invalid row or skipped record requires review. | Use a separate export per account. The reader checks UTC times, transaction IDs and fee currency. Fiat fees adjust trade execution values. |
| [CoinTracking and Blockpit](imports.md#moving-from-cointracking-or-blockpit) | Native validation of complete transaction CSVs, delimited variants and simple single-sheet XLSX tables with the same columns. | Use an unfiltered export in its dedicated historical wallet. Confirm the export clock, fee conventions and the source account. A platform name in a row cannot assign it to a particular exchange account. |
| Binance transaction history, Bitvavo, Bitcoin.de and individual Bitfinex reports | Native validation of supported CSV layouts using the [exchange readers](exchange-contract.md). | Supply one account per file. Use the dedicated readers for supplemental Binance exports, Bitfinex archives and reversals. Bitcoin.de and Bitfinex read Bitcoin only. |
| Ledger Live | Validated operation CSV with dates and no skipped operations. | Confirm account coverage, currencies and fees. |
| [Bisq](imports.md#bisq) | Recognizes English and German headings for either file. | Supply Portfolio history and the Funds transactions companion, plus the export's IANA time zone. The dedicated importer checks escrow and the book. |
| Phoenix, coinos v3, River, Bull Bitcoin orders and wallet export, Coinfinity, 21bitcoin, Pocket Bitcoin, Strike and BTCPay CSV | Recognizable headings lead to review. | Choose the dedicated source and check its units, network, fee rules and supported assets. |
| [Generic ledger](imports.md#generic-ledger-import) | Likely date and amount columns or a readable spreadsheet lead to mapping review. | Check sheets, columns, time zone, currency, direction and whether outgoing amounts include fees. No formula runs and no external reference is followed. |
| Public descriptor or supported public wallet export | The local watch-only validator must accept the material before setup is suggested. | Confirm wallet policy and [book network](book-networks.md) during setup. A sync is a separate action. |
| [BIP329](imports.md#bip329) | Recognizes common line-delimited label records. | Match labels against the intended wallet separately. Labels grant no ownership. |
| [Bank statement](bank-statements.md), earlier tax report, photo or PDF | CAMT.053 markers, common bank CSV headings, PDF, PNG and JPEG signatures suggest evidence review. | Select the appropriate evidence workflow separately. A statement line or report total cannot establish a purchase, basis or filed-year fact. OCR requires a separate explicit action. |
| Other inputs such as generic JSON, BTCPay JSON, Wasabi bundles, Samourai account sets or Silent Payments sources | Use the [individual import routes](imports.md#supported-import-paths). | The inbox does not open a wallet database or configure a backend. |

For a tax workbook, use Smart Import again when adding a newer version.
The direct CSV import and tax comparison still expect delimited files.
The inbox needs one visible table starting at A1 with no hidden rows or
columns, formulas, merged cells, comments, links or extra sheets. It reads
stored decimal values, ignores display formatting and uses date cells only
in date columns. It never recalculates a formula. Unclear layouts stay in
review. Koinly has no verified transaction reader yet.

New wallets for a ready `crypto_history` export include supported crypto
after a fresh check of the same bytes. Both sides of a swap stay together.
If the matching wallet tracks only Bitcoin, individual setup offers to
expand it. Confirm the scope change with the book passphrase or the
plaintext acknowledgement, then confirm the import separately. You can
cancel without changing scope. A scope change that you already confirmed
remains in effect if you cancel the import. Manual provider setup still
offers the asset question.
The reader checks amounts at 10⁻¹¹ precision, preserves exact values and
leaves missing prices for review.
An import creates no new blockchain observer for those assets.

For a recognized statement, **Find payments** rechecks the same bytes and
opens a local comparison in **Transactions → Matches**. Kassiber checks the first 250 booked
lines together. Inspect the preview by position, booking date, amount and
currency. Preview saves nothing. A separate [confirmation](bank-statements.md#confirm-estimate-or-undo)
records only selected trade facts.

## Limits and recovery

- Select 1–512 paths. The walk counts selected roots, folders and children
  toward a shared budget of 512 entries. It descends at most eight directory
  levels. It checks a 30-second budget between entries, so a filesystem read
  or parser already in progress can finish later.
- The intake reads regular files of up to 8 MiB each and 32 MiB in total.
  Links, special files, parent traversal and network path syntax are rejected.
  Use locally stored files. An operating system can present a mounted share
  as a local path.
- Delimited text uses UTF-8 with an optional BOM, up to 20,000 data records,
  128 columns and 250,000 cells. Oversized headers and expanded header copies
  are refused. Spreadsheet candidates use the bounded ZIP and XML reader.
  Secret screening is conservative and cannot prove an arbitrary file safe.
  Image and PDF signatures only route an item to review.
- If `truncated` is true, file discovery or overlap comparison is incomplete.
  The comparison considers up to 40,000 records, 40,000 pair comparisons
  and 2,048 file pairs. Split the folder and inspect smaller groups. A
  per-file limit can also block an individual item without stopping the walk.

Discarding a preview requires no rollback. After a confirmed import, use
[import runs and rollback](imports.md#import-runs-and-rolling-one-back) for
readers that support it. A rollback removes eligible rows created by that run.
It cannot undo every enrichment of pre-existing rows. Exchange syncs, Wasabi
bundles and document OCR imports have no such batch rollback.
