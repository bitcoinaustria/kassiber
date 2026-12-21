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

## Compare a missing P2P trade

Use one signed payment to investigate a missing trade export. A debit looks
for receipts and a credit looks for sends. Choose one input per search.

On desktop, open **Review → Tools → Match payment**. Enter the signed
amount, select a saved payment, or preview a CSV or CAMT.053 statement.
The statement picker uses a local dry run and can require an account label
for a CSV. It compares up to 250 rows. Check the selection, inspect any
ambiguous rows individually, then preview the proposed bookings and their
effects before confirming. When the preview reaches 250 rows, check for
competing payments outside the preview and select the trades explicitly.
**P2P history** shows active bookings and
estimates. Choose a year and platform to inspect the payments behind the
displayed premium. Use **Add payment** to complete an estimate or withdraw
it separately. The app reloads the estimate before either action.

```sh
kassiber --machine source-funds bank-lines p2p --amount -1000 --currency EUR --booking-date 2025-03-03 --days 3
kassiber --machine source-funds bank-lines p2p --line LINE_ID
kassiber --machine source-funds bank-lines p2p --file statement.csv --row 2
kassiber --machine source-funds bank-lines p2p --estimate sell --currency EUR --booking-date 2025-03-08 --days 7
kassiber --machine source-funds bank-lines p2p --payments '[{"line_id":"LINE_ID"},{"amount":"650","currency":"EUR","booking_date":"2025-03-04"}]'
kassiber --machine source-funds bank-lines p2p --history
```

The file form reads an auto-detected CSV or CAMT.053 once. Choose the
one-based CSV row (including headers) or CAMT entry. A CSV needs no account
for this comparison. The preview keeps no file, statement lines, account,
banking text, decision or payment in the book. Nothing enters a backup or
undo history from this read. **Import statement** separately retains the
entire file outside SQLCipher. Use manual entry to avoid providing a file.

Use an approximate date and a direction when the payment is lost. CLI and agent requests default to ±3 days.
The daemon and AI read `ui.source_funds.bank_lines.p2p` accepts `line_id`,
or `currency` and `booking_date` with exactly one of `amount` and
`estimate` (`buy` or `sell`).
Only the CLI accepts a file directly on this comparison operation.
Each search reads the current book, decisions
and local cache in a single snapshot. Run it again after changing inputs.

- `days` is the radius around the booking day, from 0 to 31, default 3.
  The comparison uses the UTC confirmation day when known, otherwise the
  observation day. A bank value date does not establish settlement time.
  Narrow a window with more than 200 movements. Rows without a usable date
  cannot be placed in the window.
- Inspect each entry in `movements`, including excluded alternatives.
  Counts show competing movements and equal signed payments in the window.
  Rejected pairs, used payments, existing allocations, classified trades,
  platform rows, repeated payment hashes, shared identifiers, privacy
  boundaries, Bisq holds and escrow returns need separate review. An
  acceptance still reserves the payment if the linked transaction disappears
  or returns with changed facts after a reset. Check `stale_support`.
  An unknown or zero principal supplies no price. An included fee of unknown
  size or a wallet delta without a split also rules out estimates and batch
  selection. A hash or identifier
  overlap is a warning and cannot establish an ownership edge.
- Divide the absolute payment by principal BTC after separating any
  identified network fee. No separate fiat fee is assumed. The preview
  compares BTC and known LBTC amounts with the latest positive exact local
  BTC quote in the same currency at or before that time, up to 24 hours old.
  Check the source, timestamp, quality and granularity. Without a benchmark the
  premium stays null. EUR 1,000 for 0.020 BTC implies EUR 50,000/BTC and
  a 6.38% premium over EUR 47,000/BTC. The display rounds to two places,
  half even. A price above five times or below one fifth of the benchmark
  is shown as a counterexample to check for decimal errors.

For an estimate, `estimate.around_date` is the search center. Each eligible
movement's `estimated_market_value` uses its principal after separating
network fees and the same local benchmark described above. For example,
0.020 BTC at EUR 47,000/BTC gives a reference value of EUR 940.00.
Excluded movements and missing quotes have a null estimate. The movement
remains visible even without a quote. The actual payment, payment checks,
implied rate and premium are null. No payment is invented or reserved.

These are one-to-one hypotheses. Review the economic event and any fees
in the book before linking evidence separately. For a possible own transfer
inspect [missing wallets and allocations](custody-components.md#missing-historical-wallets).
The preview creates no exact suggestion ID, trade, basis, ownership,
identity verification or review override.

### Confirm, estimate or undo

The comparison supplies an `operation` for eligible movements in the book's
currency. Choose a platform if known. Preview the selected operations with
`review plan` at the returned `input_version`. Inspect the exact transactions
and effects before confirming the unchanged artifact with `review apply`.

- A confirmed payment sets the buy or sell classification and the total
  fiat value together, including when a cached rate was already available.
  The total prices the principal. Check any separate fiat fees independently.
  Imported prices and prices with unknown origin block the proposal.
  Replacing a manual price requires an individual confirmation that names
  the old price. A later change invalidates that preview.
  The payment is reserved against reuse. Revert the whole booking through
  transaction history. Only the current, unchanged booking can be undone.
  Changed or missing observations stay reserved. Editing the category and
  price together leaves the payment reserved. The undo records which
  booking it reverses, so later edits cannot reserve it again. Without that
  record, earlier draft bookings stay reserved. To restore a reversed
  booking, compare the payment again because another trade may now use it.
- With no amount, saving records the quoted estimate and its source in the
  review receipt only. This supplies no journal price, trade classification,
  tax basis or payment. Use the history row's `retract_operation` alone in
  a review plan to withdraw it. A later confirmed payment supersedes it.
- The batch read accepts 1–250 `payments` and a shared `days` window.
  Only one compatible movement, no competing payment, a local quote and
  a premium or discount within 20% qualify for automatic selection. Repeated
  movements and repeated signed amounts on the same day in the same currency
  require individual review. Existing manual prices and possible rivals
  in an overfull search window also stay out of automatic selection.
  This filter is a triage choice, never proof.
  Other plausible cases remain available in single-payment search.
- `--history` groups active decisions by booking year, platform, side and
  currency. The arithmetic mean uses individual premiums before display
  rounding. `priced_count` reports coverage within confirmed `count`.
  Estimates count separately. Changed or missing observations and reverted
  trades leave the totals. Prior receipts remain in the audit history.

## Privacy

Outputs show bank free text (names, remittance, references, bank name) with
every IBAN in it masked (compact or in groups of four, valid check digits).
Other account numbers inside free text are not recognized. The assistant
and MCP tools see masked IBANs, a counterparty only as a curated exchange
name, and no remittance text, bank references, previews or column plans
(`ai_projection`, `ai_project_bank_evidence`); accept and reject go through
the usual plan and consent gates. Bank lines never enter diagnostics, logs
or support bundles. Statement files live in the attachments directory,
outside SQLCipher, like every attachment.

## Surfaces

```sh
kassiber documents import-statement --file statement.xml [--format auto|camt053|csv] \
  [--account IBAN-or-label] [--column-map '{...}'|@map.json] [--currency EUR] [--label LABEL] [--dry-run]
kassiber documents statement-imports
kassiber documents rollback-statement --import IMPORT_ID [--confirm]
kassiber source-funds bank-lines list [--direction out|in|all] [--document DOC]
kassiber source-funds bank-lines suggest [--transaction TX]
kassiber source-funds bank-lines accept|reject --line LINE [--line ...] --transaction TX [--transaction ...]
```

Daemon kinds of the same names (`ui.documents.import_statement`,
`.statement_imports`, `.rollback_statement`, `ui.source_funds.bank_lines.list`,
`.suggest`, `.p2p`, `.accept`, `.reject`) take the same arguments through one parser
(`Command::from_args`).
