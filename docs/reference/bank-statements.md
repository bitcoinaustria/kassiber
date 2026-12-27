# Bank statements as source-of-funds evidence

Banks ask where the money for a Bitcoin purchase came from. Kassiber reads
the statement files a user downloads from their own bank and lets them attach
the line that paid for a purchase as source-of-funds evidence. Files only:
no FinTS/HBCI, no PSD2, no aggregator, no account at any provider, and
importing, matching, reviewing and reporting open no network connection.

A bank line is evidence of what the bank booked. It never becomes a
transaction, journal row, balance or ledger entry, and it grants no
ownership, basis or tax fact. Each import is an `external_documents` row of
type `statement` with the file as its attachment. The bank tables
(`crates/store/fixtures/optional-schema.json`) are created by a book's first
statement import, inside that import's transaction.

## Formats

- **CAMT.053** (`camt.053.001.02` to `.08`): booked `Ntry` entries with
  amount, `CdtDbtInd`, booking and value date, `AcctSvcrRef`, and from a
  single `TxDtls` the counterparty name and IBAN, remittance and
  `EndToEndId`. Pending (`PDNG`, `INFO`, `FUTR`) entries are skipped and
  counted. A batch entry (several `TxDtls`) stays one line with its booked
  amount and no counterparty; its parts are never split out. DTDs and other
  namespaces are refused.
- **CSV**: one generic reader. It reads UTF-8 (BOM optional) or Latin-1,
  tries `;`, tab and `,`, and finds the header within the first 40 rows by
  German and English names (Buchungsdatum/Booking date, Valuta, Betrag/Amount
  or Soll/Haben/Debit/Credit, Soll/Haben marks, Währung/Currency or
  `Betrag (EUR)`, Empfänger/Counterparty, IBAN, Verwendungszweck/Reference,
  Bankreferenz). When a file names its columns differently, a column map
  names them, by header or 1-based number:

  ```json
  {"booking_date": "Tag", "amount": "Wert", "currency": 6,
   "remittance": ["Zweck 1", "Zweck 2"], "decimal": ",", "date_format": "DD.MM.YYYY"}
  ```

`--format auto` reads XML as CAMT and anything else as CSV. MT940 is refused
by name (`bank_statement_mt940`); export CAMT.053 or CSV instead.

## Refused, never guessed

Each refusal names the row, column number or field and never quotes the file.

- A map that names every column only by number, when the delimiter it read
  with skipped a row another delimiter splits into every mapped column
  (`bank_csv_ambiguous_delimiter`): a comma file with semicolons in its
  descriptions would otherwise take a transaction as the header and a
  description suffix as an amount. Name the columns by header instead.

- A decimal mark no row decides (`1.000` alone), a day/month order no row
  decides (`03/04/2025`), malformed grouping (`1,2,3`), a currency symbol,
  space or apostrophe grouping, or two columns that could be the same field.
  A column map settles each.
- A currency that is not one of Kassiber's fiat codes
  (`kassiber_transactions::FIAT_CODES`; crypto assets and stablecoins
  included), currencies that disagree within a row (column, code in the
  amount, amount header, `--currency`), or no currency at all.
- A line without an own account: CAMT names it per statement; a CSV needs
  `--account` (IBAN, number or a label) or a mapped `account` column.
- A CSV whose quoted field is never closed (it would swallow the rows after
  it), and a row with an amount whose date cell starts like a date but is
  not one (`2025-0x-02`); blank dates and footer labels are skipped.

## Storage and re-import

Amounts are exact signed decimal text (outgoing is negative). Counterparty
IBANs are stored masked only; the own account is stored in full, like
addresses. The original file name is never stored or echoed.

The same bytes for the same account and parsing configuration record nothing
(`already_imported`). The same bytes read with another configuration are
refused (`bank_statement_reparsed`); roll that import back first. Lines are
grouped by account, booking date, amount, currency, direction and bank
reference: a line equal to a stored one on every field is skipped only when
the bank's reference or end-to-end id identifies it; without one it is
refused (`bank_statement_line_ambiguous`), and a line whose group holds only
different lines is refused naming the field (`bank_statement_line_conflict`).
Within one file, a line carrying the bank's reference that repeats an earlier
line of the file is that same booking (counted as existing); a second version
of it is refused the same way.

`documents rollback-statement` plans first and with `--confirm` deletes the
import's lines, document and file; it refuses while a line is accepted
evidence. "Wipe everything" deletes the bank tables' rows with their
documents; "Reset book data" keeps them. A network partition of a book
holding statements is refused (`bank_statements_partition`).

## Matching and review

A suggestion pairs one outgoing line with one inbound BTC `buy` when all hold:
the same fiat currency, the bank amount equal to the purchase's exact fiat
value (`fiat_value_exact`, or the exact rate times the amount), a booking
date from 10 days before to 1 day after the purchase, and no other candidate
on either side. Reasons name the currency, amount, day gap and a curated
exchange in the counterparty or remittance text. Everything else is listed
in `unmatched` with its reason: `no_exact_amount` (fees, partial or split
payments) or `ambiguous` (two candidates). Purchases without an exact value
are listed separately. Accepted and rejected pairs leave the pool.

Accepting (a suggestion, or any explicit lines and purchases) reuses a
purchase's reviewed `fiat_purchase` source together with its reviewed link,
or creates the source and links it as a `manual_source` (`method`
`bank_statement`), and records an `accepted` decision; the purchase keeps one
allocation. The desktop accepts a suggestion by its `suggestion_id` (the
suggestion's `id`): the daemon refuses it (`conflict`) unless the pair is
still exactly that suggestion, so a match shown as exact and unique never
lands as an explicit pairing after the purchase or the statements changed. Generated text names only dates, amounts, a curated exchange and
the account's short form (`••3201`). Rejecting records `rejected`; on an
accepted pair it withdraws the line from the source's evidence and keeps the
source. The source-of-funds report lists accepted lines as `bank_evidence`
on their source: date, amount and currency always, the bank from `minimal`,
counterparty, masked IBANs and bank reference in `standard` and `full`;
never remittance text, never the statement file. These fields describe
the case and detailed layouts. The [Minimal PDF](source-of-funds-review.md#pdf-layouts)
shows only how many purchases have a matching bank entry. It omits individual
lines even when the target transaction ID is included.

## Compare a payment

A trade between two people often leaves no export: the bank shows the money
and the wallet shows the coins. This read puts the two next to each other.

```sh
kassiber source-funds bank-lines p2p --line LINE [--line ...] [--days 0..31]
kassiber source-funds bank-lines p2p --amount -1000 --currency EUR --booking-date 2025-03-03
```

Money out is compared with Bitcoin receipts, money in with sends, `--days`
either side of the booking (default 3). The daemon kind
`ui.source_funds.bank_lines.p2p` takes 1 to 250 `payments`, each a `line_id`
or an `amount`, `currency` and `booking_date`. Every payment gets one row:

- `candidates`: how many movements could belong to it.
- `rivals`: how many other payments could be meant instead. They have the same
  signed amount within the window, or fit the same movement. A booked payment
  counts too, unless both are bank lines: two lines are two payments.
- `reason`, when nothing was compared: `payment_used` (an accepted or booked bank line),
  `other_currency` (not the book's), or `too_many_movements` (over 200 in the
  window; choose fewer days).
- `movements`: wallet, date, amount without the network fee, the resulting
  rate, the local market price at most a day before, and the premium. The
  price rules are the ones of [Matches](desktop.md#matches-and-transfers). A
  movement that fits carries the `operation` that would [book it](#book-a-trade).

Name one payment alone to see the movements that do not fit, with `reasons`:

| Reason | Meaning |
| --- | --- |
| `classified` | Someone already said what it was. Plain receipts and sends, and Lightning invoices and payments as LND, Core Lightning or Phoenix record them, are still open. |
| `priced` | It carries a price from an import or of unknown origin. A cached market price or one typed by the owner does not count. A Phoenix export names a price for many of its payments, and those are not compared. |
| `linked` | A transfer, swap, custody review, loan, source of funds or bank line explains it. |
| `repeated` | Another movement has the same reference or payment hash. |
| `unconfirmed` | No block holds it yet, so another one can still replace it. |
| `private`, `platform`, `escrow`, `network` | A privacy boundary, an exchange account, a Bisq trade, or an unknown network. |
| `unknown_amount` | The debit includes a network fee of unknown size. |
| `extreme_price` | More than five times the market price, or less than a fifth. |
| `rejected` | The owner said that this line and this movement do not belong together. |

One payment is compared with one movement. Split and combined payments are not
recognized. The comparison saves nothing, asks no server, and proves neither a trade
nor an owner. Outputs name no counterparty and no bank text.

## Book a trade

Pass the `operation` of a movement unchanged to `review plan`, look at the
effects, and confirm with `review apply`. Several trades fit into one plan.

```json
[{"type": "p2p_trade", "transaction_id": "...", "trade": {"payment": {"amount": "700.00", "...": "..."}, "rivals": 0, "candidates": 1, "alone": false}}]
```

Booking sets two things on the transaction, through the ordinary price edit:
it is a purchase or a sale, and its price is the whole payment for the amount
without the network fee. A sale of 0.0101 BTC with a network fee of 0.0001 BTC
for 700 EUR has proceeds of 700 EUR for 0.01 BTC, whether the wallet reports
the fee inside the debit or beside it. The date for tax stays the
transaction's. The trade appears in [Matches](desktop.md#matches-and-transfers)
under the provider `P2P`.

- **Checked twice.** The preview and the write both compare the payment again.
  If the amount, the fee, the price, another record, or the number of `rivals`
  in the book or of fitting `candidates` changed, nothing is booked (`review_case_changed`). Times are not checked, because a
  confirmation may still move them.
- **Confirmed alone.** `alone` is true if another payment or another movement
  could be meant, or if the trade `replaces` a price typed by the owner. Such a
  trade is refused in a plan with others.
- **One payment, one trade.** The price on the transaction is the only record
  of a booking: `pricing_method` `p2p_payment`, with day, amount, currency and
  bank line in `pricing_external_ref`. While it stands, its bank line is used
  and the payment is a rival of every equal payment typed or dated differently.
  A booking uses up its own bank line or, if that is not stored, one payment of
  the same day, amount and currency: a payment that was typed first and imported
  later, or a statement that was rolled back and imported again.
- **Undo** is the undo of that edit in the transaction's history. A booked
  price is one unit, so undoing one of its price fields undoes them all. The
  payment is free again once its price is undone, replaced or deleted with the
  transaction, also after a confirmation or a new link. Undoing an undo is
  refused if the payment is booked for another transaction by then.
- **After "Reset book data"** a used payment looks free until the wallets are
  imported or synced again, because the booking returns with its transaction.
  Compare payments only after that.

## In the desktop

Matches has a button "Trades from bank payments". It takes a statement file, the
saved bank lines, or one typed payment, and lists only the payments that a
movement fits. Nothing is ticked at first. Every row shows the counterparty,
both dates and the wallet, in the list and in the approval. A trade that has to
be confirmed alone has its own button instead of a tick.

The daemon kind `ui.source_funds.bank_lines.p2p_statement` (`file_path` or
nothing for the saved lines, `offset`, `days`) reads the file without importing
it and without asking for the account. A page ends after 50 payments with a
possible trade or 1,000 payments read, and `next_offset` continues. Payments of
the other pages still count as rivals. Payments that a booking or an accepted
purchase uses up are left out. A line that was imported before keeps its
identity if all its fields and the account agree; without an account in the
file, equal lines of two accounts stay open. If more than 10 movements fit a
payment, the page shows their number instead of the rows. The answer names counterparties, so the kind is for the
desktop only: there is no CLI command and no assistant or MCP tool, and the
desktop keeps the answer out of its read cache. Hiding amounts, locking or
leaving the page forgets file, payments and ticks; a refresh of the book keeps
them.

## Privacy

Outputs show bank free text (names, remittance, references, bank name) with
every IBAN in it masked (compact or in groups of four, valid check digits).
Other account numbers inside free text are not recognized. The assistant
and MCP tools see masked IBANs, a counterparty only as a curated exchange
name, and no remittance text, bank references, previews or column plans
(`ai_projection`, `ai_project_bank_evidence`); accept and reject go through
the usual plan and consent gates. Bank lines never enter diagnostics, logs
or support bundles. Encrypted books store statement attachments in SQLCipher. Unencrypted
books keep them in the attachments directory. Protect the original download
and any older backups separately.

## Surfaces

```sh
kassiber documents import-statement --file statement.xml [--format auto|camt053|csv] \
  [--account IBAN-or-label] [--column-map '{...}'|@map.json] [--currency EUR] [--label LABEL] [--dry-run]
kassiber documents statement-imports
kassiber documents rollback-statement --import IMPORT_ID [--confirm]
kassiber source-funds bank-lines list [--direction out|in|all] [--document DOC]
kassiber source-funds bank-lines suggest [--transaction TX]
kassiber source-funds bank-lines p2p --line LINE [--line ...] | --amount A --currency C --booking-date D [--days N]
kassiber source-funds bank-lines accept|reject --line LINE [--line ...] --transaction TX [--transaction ...]
```

Daemon kinds of the same names (`ui.documents.import_statement`,
`.statement_imports`, `.rollback_statement`, `ui.source_funds.bank_lines.list`,
`.suggest`, `.p2p`, `.accept`, `.reject`) take the same arguments through one parser
(`Command::from_args`). On the desktop a statement found by
[Smart Import](smart-import.md#statements-and-wallet-files) goes through the
same import, bound to the bytes of the preview.
