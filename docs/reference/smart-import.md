# Smart Import

Open **Wallets & sources → Smart Import** in an existing book. Choose local
transaction exports with **Choose files** or **Choose folder**, or drop them
on the page. In a new book, drop exports directly on **Overview** or choose
**Import a file** to open the system file picker.
Cancelling leaves Smart Import open. Put only exports in the folder. Leave
out wallet backups, keys, recovery words and unrelated private files.

Choosing or dropping files in the desktop starts an import. Kassiber first
inspects the files locally. Inspection never uploads them, runs OCR, calls
an AI provider, fetches prices or starts a sync.

When an import adds or updates transactions, the desktop automatically
loads [missing prices from Kraken](price-history.md) for the open book.
Counting a held row also checks for gaps. Both checks cover the whole book,
including pairs unrelated to the latest file. Kraken sees your IP address and
the requested currency pairs. It receives no files, transaction dates,
amounts or identifiers. In offline mode, the import completes locally.
You can load prices later in Review.

## Finding a transaction in its original file

In **Transaction → Details**, click the spreadsheet icon beside **Source**.
The latest saved export opens immediately. A complete export can
[replace earlier copies](imports.md#re-importing-a-newer-export).
If separate files still apply, click a file name to switch. For a paired
Bisq export, select the trades or transactions file.
If the list of import files fails to load, choose **Retry** in Details.
Any previously loaded files remain listed until the list refreshes.

The preview opens near the matching record and highlights it. A Kraken trade
can highlight both the outgoing and incoming rows. Row numbers count CSV
records including the header. Quoted line breaks stay in one record.
For an Excel export with a recognized provider table, the preview uses the
same worksheet as the import and keeps its row numbers, even when another
sheet contains notes. When several rows could fit, Kassiber leaves them
unmarked. You can scroll across the columns and page through the surrounding
records.

Encrypted books retain accepted [import originals](imports.md#import-originals)
automatically. Use the download icon to save an **unencrypted** copy. For an
older import with a recorded hash, **Locate original** accepts an exact copy,
even under another name. An edited or re-exported file may have a different
hash. Unencrypted books keep the run reference only.

To browse a whole file, open **Wallets & Sources → connection → Details →
Imports** and click the file name. A saved original opens in place. Choose
a companion by name or page through the CSV members of a Bitfinex archive.
This view starts at the beginning, without a transaction highlight. Closing
the preview or hiding amounts discards the displayed rows. Files that
supplied prices for existing payments appear as **Price evidence**.
These files can be opened without giving the import permission to remove
a payment.

## What Kassiber decides

The desktop imports what it can. The receipt shows what was saved or
updated, what the book already had, which decisions are open and which
files could not be imported. A saved transaction awaiting review remains
excluded until you decide. Missing prices refer to the whole book.
Click the provider or file count below the result to see completed files,
destinations, identical copies, empty exports and rows left out. A single
file opens directly. **Show transactions** shows all years and opens the matching wallet when
there is just one. While decisions or failures need attention, look for it
under **…**. Use the same menu to add files or a folder, or choose **Undo
import** to reverse the whole drop. Once the import finishes, you can drop
another export anywhere on the page. If reading a selection fails, **Try again**
reads that selection while the previous results stay visible.
The next drop after a finished import replaces the file totals and undo history. Up to 50 pending
questions from earlier drops remain available in the same session. Review
links to the transaction queue for any others.

If the connection drops before Kassiber receives the import result, the
files stay stopped while Smart Import checks them again. Open the transaction
review queue to find any rows that were saved but still need a decision.

For a Wasabi bundle found in a folder, the wallet is saved before the
one-time file import. If that step fails, retry in the same setup with the
same name to use the saved wallet. The file must still match the reviewed
copy. Saving a wallet without importing its file leaves the file pending.

The command line shows the same plan first and waits for `--confirm`. If a
file needs a decision, you can answer for just that file while the rest continue.

1. The preview lists each file with its format, UTC date range and asset
   count. A date range describes the rows present. It cannot prove the export
   is complete.
2. The plan runs the provider readers on a private in-memory copy of the book,
   one file after the other, so a later file is checked against the earlier
   ones too. For each file it shows the wallet, how that wallet was found and
   what would change:
   - `matched`: a wallet already holds the same records.
   - `suggested`: the only wallet of this provider. Nothing in the file proves
     it is the same account, so check it.
   - `new`: no wallet fits. Exports of one provider fill one new wallet,
     unless the statements name different accounts or you give a file its own
     wallet name. The same name for the same provider means the same wallet.
   - `chosen`: you picked it.

   A wallet of the provider without transactions, the only one, receives the
   first export. When several wallets fit a Binance history, a matching
   Binance user ID takes precedence over an empty wallet. A label such as
   “Main Account” cannot resolve this choice. All files of a tax tool go
   into its one wallet.
3. Answer the files that need a decision, or leave them out. Every changed
   answer makes a new plan.
4. Files that depend on each other are imported together.

After importing, choose **Open review** from the menu for transfer suggestions and journal issues.
Smart Import expands up to three questions automatically when they all fit.
While the receipt is available, you can answer the first three directly in
Review. **Review in Smart Import** opens the longer list without importing
again. The receipt lists up to 50 questions per file.
While files still need a decision, adding a file also rereads earlier
paths. If an export has changed, unanswered questions from the previous
import stay available. Smart Import keeps up to 50
individual questions across replaced receipts. Undoing an import removes
its questions. When you delete a wallet in the desktop app, Smart Import
and Review also remove pending questions for that wallet's transactions.
If the import held back more rows, a separate link opens the transaction
review queue. If you undo an import decision in transaction history and
the row needs review again, use the same link to find it.
Review hides this link when a fresh check confirms that
no transactions in the book still have review status. The original receipt
cannot identify individual decisions beyond its first 50 rows.
When the receipt is gone, use **Tools** in Review
to open the transaction review queue across all dates.

### Rows the book already has

- **The same coins stay out.** That is a row with the same time, asset,
  direction and quantity, or with the provider's own id and the same quantity,
  even when labels or prices differ. For withdrawals with a fee, compare
  principal and fee separately. A total debit of 0.0201 BTC including a
  0.0001 BTC fee matches a withdrawal of 0.02 BTC plus that fee. A conflicting
  fee still needs review. The book keeps its own version.
- **A shared transaction hash can pay several wallets.** When two receipts
  have the same hash but the account is unclear, the second waits for review.
  Choose **Count both** if the transaction paid each wallet separately.
- A custom table's row match includes the column headings. Identical cells
  under `Amount BTC` and `Amount ETH` describe separate assets.
- **What you excluded stays excluded**, in that wallet and in any other.
- **Rows that may be the same are held for review**: a near amount told by
  another source, another amount at the same moment, or a row a tax tool's
  export has at another time of that day. They are stored in their wallet,
  excluded, tagged `import-review` and in the transactions' review queue, and
  count nothing in journals, holdings or reports. Include one to count it once,
  or exclude it (`metadata include` and `metadata exclude`, or complete its
  review status) to leave it out. Either answer takes it off the queue, and no
  later import changes it. Orders and rows a provider's reader holds wait there
  too.
- **Including a held row sets the one it repeats aside** in the same edit, so
  the coins and their cost count once. That one is looked up in the book as it
  is then, so it can also have come from a later file. Taking the answer back,
  or excluding the row again, counts the other one again. If it could repeat
  several, the row stays held (`held_row_unclear`) until you exclude the one it
  stands for. Moving the book preserves the order of these decisions, even
  when several edits have the same timestamp.
- **Count both** includes both entries (`keep_other`) when two purchases
  only look alike. **Keep existing only** confirms the new row stays out.
- **Two different exchanges never tell one trade.** However alike two of their
  rows are, both count.
- **A swap is never held.** Its two legs and its fee stay together: out if the
  book has it, left out by name (`unclear_swap`) if the book only may have it.
  Excluded legs cannot be paired, and would count as a sale and a purchase once
  included.

One rule says when two rows may be the same movement, for files, tax tools and
[API syncs](exchange-contract.md#after-a-tax-tool) alike: the same asset and
direction, and an amount that is equal with or without the fee, to the eighth
decimal or to the decimals the shorter one has.

### Tables with matched columns

Drop a CSV, TSV or XLSX file on Smart Import or use **Choose files**.
The book can recognize a continuation of a table you already imported.
It needs the same confirmed mapping, a header in the first row, one visible
sheet for Excel, and a complete reading with no skipped rows. Previously
imported cells under that mapping must identify a single wallet. When those
checks pass, the table joins the import automatically, even in a folder.

A single unfamiliar table opens the column preview directly. For a folder
or several files, choose **Assign columns** beside the unresolved file. Check the proposed mapping and rows before pressing **Import**.
Smart Import matches existing transactions to find the wallet. A filename
or matching columns alone cannot identify it. If several wallets match,
choose one in the wallet menu. You can also select a destination yourself. Returning to the list leaves the file
there. Files Kassiber cannot read as tables stay out of the import.
To correct a currency, open the **Total** or **Price** column menu and
choose **More** for the full list of supported currencies.
You can change a remembered type such as Income to Salary, Mining or
Staking by reopening the answered questions. Check the updated preview
before importing. Kassiber rejects type and status mappings whose labels
contain ecash tokens, even if you choose to use a mapping only once.

For a file containing just one coin with no ticker, click the amount column
and choose **Other coin…**. Enter the ticker and check the resulting asset and
quantity. A ticker supplied this way applies only to this file. For mixed
files keep the ticker column so Kassiber can check each row.
When `Currency` identifies the crypto asset, an invalid ticker stops its row
and leaves the valid tickers intact. A header such as `Amount (1M sats)`
counts millions of satoshis. A saved choice to infer direction from signs
also applies to exports containing only positive amounts.

A provider reader that rejects decimal commas gets one retry for unambiguous
numbers in known amount fields. For example, `0,002` can mean 0.002, while
`1,234` needs a decision. Choose the correction action beside the file.
The list counts data rows from one. The editor highlights the original CSV
record, including the header in its numbering. When only one number can be
edited, its value opens directly. Otherwise choose the pencil beside the
value. Enter a number without thousands separators and press Enter.
Kassiber keeps your selected time zone while you correct a number and
checks the entire export again with its provider reader. A correction cannot
change an ID or supply a missing companion.
In a custom table the pencil edits numeric columns according to your mapping.
The original file remains intact in both cases.

If two columns are equally likely to hold the amount or ticker, the mapper
shows them together near the date. Choose the correct role above one of them.
Expanding the full table restores the original column order.

Smart Import keeps each provider's rules for trades, fees and transfers.
To check the columns yourself even for a recognized export, choose
**Add source → Files → Custom CSV / Excel**. The source picker closes before
you choose a file. Cancelling leaves Smart Import open and imports nothing.

A table no reader knows is imported once its
[columns are matched](imports.md#matching-the-columns-of-any-table), as a file
of the drop like any other. It names no source, so it goes after the exports
that do, into the wallet you choose or a new one, and every row is compared with
the whole book by near amount within 26 hours. A later export or API sync is
compared with the table the same way. What may be the same is held.

### Tax tools

A CoinTracking or Blockpit export lists every account of the taxpayer. In an
empty book it brings the whole history. In a book with other wallets it fills
gaps, one account (`Exchange`, `Integration Name`) at a time. The exchanges'
own exports in the same selection go first.

- An account the book does not have comes in whole.
- An account the book has stays out whole. One sign is enough: a wallet of that
  name with transactions, a shared transaction id, an entry of the same asset
  and direction at the same second, or one with the same amount within 26
  hours. Two different exchanges are never taken for one account. The wallet
  the file goes into does not count, another wallet of the same tool does.
- A payment that only passed through a wallet, or that the export's own
  withdrawal explains, is no such sign, even when the timestamps match.
- A purchase paid out straight to a wallet stays out and gives that payment its
  price. The payment must have the exact amount, be the only one that fits, not
  be earlier than the purchase by more than two hours, and have no price but an
  estimate from the rates cache. The file must state the price in the book's
  currency.

An account the book has only in part stays out too. Compare the file under
[Reconcile](imports.md#checking-cointracking-or-blockpit-against-the-book).

If the tool came first, a later exchange export can add missing transactions
even between the first and last dates that the tool lists for that exchange.
A date range alone never sends a row to Review. A possible repeat within
26 hours or a conflicting amount at the same instant still needs review.
Each tool row can match one incoming row. A uniquely matched withdrawal
at the same exchange and instant counts once when both sources state the
same principal and fee, even if only one includes the fee in its amount.
Kassiber never infers a fee from the difference alone.

A saved tax export stops refreshing automatically when the exchange adds
rows for an account the tool names or matches. Otherwise a refresh could
bring the same rows back. The exchange's
[API sync](exchange-contract.md#after-a-tax-tool) follows the same rule.
Existing review decisions and previously held rows stay as they were.

Equal rows without an id in one export can be one entry twice or two purchases,
such as partial fills. One counts when the rows agree in kind and value. The
others wait with the counted row as `other`. Conflicting values stay on hold.
Earlier decisions and previously held rows are preserved.

The tool's own export, made again with another time zone or comment, repeats its
rows. They are held, not stored as new ones.

### Decisions

| Need | What it means | Answer |
| --- | --- | --- |
| `wallet` | Several wallets fit, or the one that holds the records cannot take the file. | An existing wallet or `new`, with an optional name. |
| `overlap` | The export has another amount for a trade the wallet holds under the same id, or a table is read another way than before (`changed`, `changed_rows`, `reference`, `conflict`), or a partly matching row cannot be held (`partly_booked`): a row naming a CoinJoin the book has, or a row of a Bull Bitcoin or Wasabi wallet history. | `import` or `skip`. |
| `timezone` | The Bisq files disagree with earlier trades, or a local time in Bisq or a [transaction history](../exchanges/history.md) has no known zone or no unique instant. Explicit offsets take precedence. | The exporting computer's IANA zone. |
| `columns` | A table Kassiber does not know, two columns for one value, or numbers a spreadsheet rewrote with a decimal comma (`decimal_comma`). Also a matching under which no row is ready. | Match the columns, which opens with the file. |
| `rows` | A row cannot be read. `detail` gives its number and what is wrong with it. | Correct the value where offered or fix the export. Only readers with independent rows and another readable movement offer `can_skip`. Choose `rows: "skip"` to import the readable rows. Until then the file stays out. |
| `review` | A statement, public wallet export or label file needs its own review. A provider export can also need a companion file or a correction. | Open the specific review or follow the instructions beside the file. |

`import` never counts coins twice either. It keeps the book's version of a
corrected row, leaves out what a tax tool told, and counts a movement with
another amount at once instead of holding it.

### What each file adds

`imported`, `updated` and `skipped` are disjoint. A row that another wallet or
file already has counts as skipped. `in_book` says how many of those another
wallet has, and `in_book_wallets` names it. `held` says how many of the imported
rows are stored for review and count nothing yet, such as a partly matching
row, a Bisq trade still open or an exchange order without its transaction. An
order you include stays included when you import the file again.

After a confirmation `held_rows` lists up to 50 of them: `transaction_id`,
`date`, `direction`, `amount`, `asset`, `reason` and `other`, the row it is like
(`label`, `date`, `direction`, `amount`, `asset`) or null. The reasons are
`repeats` (another source may have told it), `other_amount` (a different amount
at that moment or under the same reference), `order` (an order without its transaction),
`possible_duplicate` and `spent_elsewhere` (coinos), and
`lightning_network_unproven`, `payjoin_amount_unverified` and `negative_amount`
(Bull Bitcoin's wallet history). For `other_amount`, the comparison alone
never sets the other row aside when you include the held row.

`left_out` counts rows the reader knows and does not book:

| Reason | Rows |
| --- | --- |
| `cancelled` | Cancelled, expired or failed. |
| `unsupported_asset` | Coins the wallet does not keep, or that the export states more finely than Kassiber stores. |
| `fiat_only` | Moved only fiat. |
| `zero` | Moved nothing, such as a transfer between your own balances at the provider. |
| `unclear_swap` | Legs and fees of a swap the book may have. Import it with the exchange's own importer once you know it is missing. |
| `unreadable` | Rows no reader understands, only with `rows: "skip"`. |
| `other` | Not final yet, or recorded in another source, such as the coinos Savings balance. |

A row Kassiber cannot read is never left out by itself. It becomes a `rows`
decision. Exports that write one trade over several rows (Binance's history,
Bitfinex, Bitvavo, Bitpanda, Strike, Pocket Bitcoin, Bitcoin.de) cannot be taken
in parts, since half a trade would be booked as something else.

A mixed export goes into a new wallet that keeps every supported coin. An
existing wallet keeps its own asset scope and takes only what fits it.
If reading all the coins fails, Smart Import asks about the error. It never
silently retries just the Bitcoin rows. In Binance's seven-column history
only the final empty Remark can be absent.

[Kraken Spot Ledgers](imports.md#kraken-spot-ledger-csv) must include both
sides of a trade. Export all currencies for the same period. Kassiber groups
the rows locally and uses their UTC dates without asking for a time zone. For other tables, an explicit `kind` takes precedence over
direction and balance columns such as `balanceusd` stay out of amounts.

Confirming files found in a folder or its subfolders authorizes a one-time
import. Only a delimited file selected directly can become a new wallet's
sync source, and only while the file is that wallet's one source, none of its
rows were left to another wallet, and the provider's own reader splits it the
same way. A directly selected delimited file takes precedence over a
folder copy in either order. Among directly selected copies, the first wins.
The preview keeps each file's original number. The plan binds the chosen
copy's number, path, selection method and exact bytes, and your answers. A
later sync reads the current contents of that path. Workbooks, matched
tables, repaired files and exports imported with altcoins are one-time
imports. Existing wallets keep their sync settings.

Kassiber rechecks the files and book at confirmation. It writes the selected
wallets, transactions and import runs in one transaction. When local journal
processing is enabled, the same write includes automatic joins of
[entries for the same wallet](chain-observers.md#one-wallet-that-arrived-twice).
The receipt shows which wallet kept the import. Undo also reverses those
joins. A stale plan, failed import or changed effect rolls back the entire
selection. The local journal step runs once after commit. If journal
processing fails, the imports remain saved. Check journal status before
reporting.

### Undo

**Undo import** reverses the whole drop, including new transactions and wallets, the runs,
prices and labels given to earlier transactions, and the links the journals
made. Answering a question about a file is an import of its own. Each is undone
in one transaction, newest first. The journals run again. If counting a held
row set an earlier transaction aside, Undo counts that transaction again
and records the reversal in its history. An earlier reversal or a later
decision about that transaction stays in place.

After Undo, adding another file leaves the undone files stopped, even if
their contents changed. Drop them again or explicitly import the list.
If the database is busy, retry **Undo import** to continue with the last
run that still needs to be undone.

If the connection drops during Undo, Smart Import checks the affected
files again and waits for your next action. If that import had unanswered
questions, Smart Import and Review link to the transaction review queue.
It shows which rows still need a decision. Earlier imports stay in the
book if their undo never started. If the chosen wallet is gone, choose
a destination before importing again.

Undo is refused, and changes nothing, once anything rests on that import: a note,
a tag or another decision on one of its transactions (but not your answer to a
held row, or a transfer your own rule made of it since: both go with it), a
link you made, an attachment or
a checkpoint, another transaction in a new wallet, a later file import that
brought something, or a later sync of a wallet it wrote to. For a tax export,
matched table or exchange history, even a sync of another exchange wallet
in the book can block Undo. A sync may have skipped a movement the file
already supplied, even if the sync added no rows. Renaming a source, filling
prices from the rates cache and rebuilding journals do not block Undo.

All books keep [whole-import history](imports.md#whole-import-history)
across locks and restarts. Quick Undo expires when the session ends.
Open **Imports → Import history → Preview Undo** to check a reversal later.
You can inspect a blocking transaction before deciding what to do. After
a successful reversal the book stays open and any remaining files get a
new plan.
In an unencrypted book, previous values are stored in plain text.
Only encrypted books can save the original file.
Each file still has its own
[import run](imports.md#import-runs-and-rolling-one-back) to roll back. That
removes the run's rows but does not reverse updates to earlier records, such as
a price an order or a tax tool gave.

## Statements and wallet files

Some files never join the import plan. **Review** opens the place that
already handles them. Any other readable file can open the manual setup the
same way, without choosing it again. Kassiber reads the file again first and
refuses it if it changed since the preview.

- A **bank statement** is imported as
  [source-of-funds evidence](bank-statements.md). A CSV asks for the account it
  is from. UTF-8 and Latin-1 files work.
- A **public wallet export** (a descriptor, an account key or another format the
  [wallet setup](daemon.md) reads) opens the setup's review with the first
  addresses. If you replace the export or edit the descriptor in setup,
  saving the replacement leaves the original file open in Smart Import.
  Two files with the same accounts for the same networks count as
  one. A file that also holds a seed or private key stays blocked.
- **Sparrow's own wallet file** is recognized by its header or field names and
  never opened, since it can hold a seed. Export the output descriptor in
  Sparrow and paste it into the form.

On the command line, use `documents import-statement` and `wallets create`
with the file itself.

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

Check `data.files`, then review the destinations and effects in `data.items`
and the open questions in `data.decisions`. `data.review` lists the undecided
files. `data.wallets` lists the wallets an import may go to. Answer a file by
its number, and repeat the same answers when you confirm:

```sh
kassiber --machine wallets inbox-plan --path ./exports \
  --wallet 2=new --label 2="Company" --timezone 4=Europe/Vienna --overlap 5=import
```

`--wallet` takes a wallet ID or `new`, `--overlap` takes `import` or `skip`,
`--rows` takes `skip`. `--columns 3=match.json` reads file 3 as a table, with the
plan of `wallets analyze-file --plan`.
An item with `save_sync_path` set to `true` will save the selected file path
for future sync. Changing a folder argument to a file requires a new plan,
even if both selections yield the same export.
Use the exact `data.token` from the plan and repeat `--select` for each
approved file. Select all or none of the indices in each `export_group`. To
import just one of them, plan again with only that file.
For example, after reviewing files 2 and 4 and setting `TOKEN` locally, run

```sh
kassiber --machine wallets inbox-apply --path ./exports --token "$TOKEN" --select 2 --select 4 --confirm
```

A refused confirmation names its cause in `error.details.cause`:
`files_changed`, `book_changed`, `plan_changed`, `linked_files`, `not_planned`,
`selection`, `confirmation`, `choices`, `files` or `fields`.

A missing confirmation, duplicate index, empty selection or index outside
the plan cannot apply an import. Treat digests, tokens and wallet labels as
private. The [desktop daemon](daemon.md#desktop-invoke-contract) uses the same
Rust implementation. These file operations are unavailable to chat and MCP.

## What the preview means

File indices start at one in selection order, with children of each folder
visited in sorted order. The preview omits paths, file names, raw rows and
parser messages. It returns a format and a reason for each status. Only the
desktop also shows the base name of each file you chose.

| Status | Meaning |
| --- | --- |
| `ready` | A provider reader validated the export. Check the destination and overlap findings before confirming. |
| `needs_input` | The file is readable and needs a decision. For an unreadable row, `detail` gives its number and a reason. |
| `skipped` | A recognized export has only headings (`empty`), or all its rows are fiat-only, cancelled or zero movements (`no_movements`). No wallet is created. |
| `duplicate` | See `duplicate_of` for the chosen copy, which may have a later file number. The same bytes or identical validated tables or wallet accounts count once. |
| `unsupported` | The content could not be identified or the report covers securities or futures. Those reports have no crypto column mapping. |
| `blocked` | The file was unsafe, unreadable, opaque, over a limit, or holds key material. |

For a known limit, `reason` stays `limit`. The optional `detail.reason`
identifies the limit and `detail.maximum` gives the threshold. For example,
a CSV with 513 columns reports `columns` and `512`. Select fewer files
for a batch limit or a shorter date range for a row limit.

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

If one export covers every entry in an overlap group, the preview can
suggest that file in `suggested_source`. It can also suggest complementary
whole files in `suggested_sources` when they cover every entry without
overlapping each other or splitting simultaneous legs. The plan only takes the
suggested files first. A tie between readers, a conflict or an incomplete
comparison prevents a suggestion. Suggestions never merge rows or decide
ownership, custody, basis or tax treatment.

The plan does not rely on that comparison. It checks every row it would store
against all wallets of the book and the files before it, as described under
[rows the book already has](#rows-the-book-already-has). Two payments without
IDs in one Ledger Live export stay separate even if an earlier export contained
only one.

A destination is `matched` by an active import of the same bytes, by complete
matching records from the same reader, or by the provider's or the chain's own
transaction IDs. For an incoming on-chain payment the hash identifies the
transaction. Matching its destination also requires the same account or
receipt, even if the amounts agree. A name or an amount alone never matches
a wallet. If an exchange account's rows are in another wallet,
the import goes there, whichever wallet was named.

## Supported sources

Smart Import shares the [provider readers](imports.md) and their currency,
fee and precision checks. It plans every export Kassiber recognizes and has a
reader for:

- [Additional transaction histories](../exchanges/history.md#8-implemented-coverage)
  include Coinbase, Crypto.com, Revolut, Koinly, CoinTracker, Exodus, Trezor
  Suite and BittyTax transaction files. Drop the original CSV or workbook
  directly. Each reader handles specific layouts. A BittyTax transaction
  export is also an option for a source already converted independently.
  Kassiber reads the exported file locally. It never runs BittyTax.
  Check the [file naming details](../exchanges/history.md#file-context)
  if a legacy file omits its currency or account.
- Exchanges and brokers: Kraken Spot Ledgers, Bitstamp, Binance transaction history, Bitpanda,
  Bitvavo, Bitcoin.de, Bitfinex, Strike, River, 21bitcoin and Trade Republic.
  Use one account per file. Trade Republic reads the ticker of each crypto
  row. Bitcoin.de, Bitfinex, Strike, River and 21bitcoin read BTC only. A Bitfinex
  trades export needs the ledgers export that proves its trades; use the
  dedicated import for the two together.
- Wallets: Ledger Live, Phoenix, coinos, Bull Bitcoin's wallet history, BTCPay
  and Wasabi's history.
- Tax tools: CoinTracking and Blockpit. CoinTracking's own transaction export,
  whose three currency columns are all called `Cur.`, is read as well.
- Orders that settle on chain: Bull Bitcoin, Coinfinity, Pocket Bitcoin, Relai
  and Binance's supplemental export. They prove a price, not a holding. An order
  that matches a transaction of the book prices it. Other orders are held for
  review in the provider's wallet and count nothing.
- Bisq: the trade history and the transactions export together, with the time
  zone of the computer that wrote them. When a matching trade already proves
  the zone, Kassiber reuses it. For new trades it uses the system time zone.
  The file details show the zone. If the export used a different clock,
  undo the import, change the zone in the file details and import again.
  A conflict or a repeated or skipped local time still needs review.

The preview marks other readable tables for column mapping (`map_columns`), also below
title lines.

A delimited file may use another delimiter, blank lines or a title above the
table. A workbook is read when one visible sheet holds the table. Empty and
note sheets, links, comments, titles and formulas with a stored result do not
matter. Stored values determine amounts. Hidden rows with data, hidden
columns, merged cells in the table, failed formulas and formulas without a
result leave the workbook to the column mapping.

Prices still missing after a [Kraken download](price-history.md) stay
unresolved. No blockchain observer is created. An export priced in another
currency than the book's cannot be imported.

Smart Import also blocks files containing sensitive material such as an extended
private key or part of one, a WIF or BIP38 key, a Nostr secret key, a BIP39
phrase in one cell or spread over several, or a JSON wallet file with a field
for a seed, key or password. The word "password" or "seed" in a note blocks
nothing. An error never repeats what the file holds. Screening cannot prove an
arbitrary file safe.

Try the [CSV examples by provider](../exchanges/samples/README.md) in a disposable
book. In a EUR book, [Blockpit](../exchanges/samples/blockpit/transactions.csv)
covers the purchases found separately in [Bitstamp](../exchanges/samples/bitstamp/purchase.csv)
and [CoinTracking](../exchanges/samples/cointracking/transactions.csv).
The [second CoinTracking example](../exchanges/samples/cointracking/mixed.csv)
contains swaps and a fee in a third asset. Importing the same files again
should add no transactions.

## Limits

- Choose 1–512 local paths. A walk counts roots, folders and children toward
  512 entries, descends at most eight directory levels and checks a
  60-second budget between entries. A read or parser can finish later.
- Regular files are limited to 32 MiB each and 128 MiB in total. Links, special
  files, parent traversal and network path syntax are rejected. Use local
  storage. Unix opens each component without following links and uses the
  opened directories to list and open children. Windows checks each
  component for reparse points and verifies the opened file's path and
  identity before reading. An operating system can present a mounted share
  as a local path.
- Delimited text uses UTF-8 with an optional byte order mark, up to 200,000
  data records plus the heading, 512 columns and 2,000,000 cells.
  Blank records also count toward the record limit. Provider readers that
  copy column names into every row have a 64 MiB budget for those copies.
  Spreadsheet candidates use
  the bounded ZIP and XML reader and retain the 50,000-row limit. A large
  table that outlasts the folder walk gets up to 60 seconds for its own
  overlap check. This does not extend the walk for the next file.
- The preview's overlap comparison allows 200,000 records, 400,000
  comparisons and 8,192 file pairs. Beyond that it stops suggesting files.
- When comparing an import with the book, each matching pass allows up to
  400,000 candidate pairs, including those rejected by time or reference.
  The same limit applies separately when checking for conflicting amounts
  at the same instant. Exceeding either limit leaves the whole file
  for review (`need: rows`, `detail.reason: limit`, no individual row).
  Export a shorter period and try again.
- If `truncated` is true, some of the selection was not read or compared. The
  files that were read can still be imported. A large folder always yields the
  same first files, in sorted order.
