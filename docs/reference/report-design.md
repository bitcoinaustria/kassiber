# Report design

**Status:** approved by the owner on 2026-11-04 and rolling out report by
report (see [Rollout](#rollout)). Plan 21 ports report rendering to Rust; this
document decides what the rendered reports look like once they are Rust's.

## Goal

One minimalist report format for every country and every file type. Today
Austria gets hand-made accountant reports while generic books get a
fixed-pitch text PDF and CSV/XLSX dumps that look like nothing. From now on
every report is built from one **report model**; PDF, XLSX and CSV are three
renderings of the same sections, with the same columns, labels, order and
number formats. A **country layer** adds legal fields (Austrian Kennzahlen,
Alt/Neu regimes, exit tax; the generic method's lot details) inside the shared
structure instead of forking the layout.

Python stays the reference for the **data**: every number, row, label meaning,
threshold, unknown or unsupported state and refusal. Layout, structure and
styling are new and shared; ReportLab's page layouts are not reproduced.

## What exists today

| Export | Command / kind | Audience | Shape | Country-specific |
| --- | --- | --- | --- | --- |
| Full report PDF | `reports export-pdf`, `ui.reports.export_pdf` | book owner, auditor | fixed-pitch Courier text, landscape, Latin-1 only; 14 sections from book metadata to all transactions | none; generic only |
| Summary PDF | `reports export-summary-pdf`, `ui.reports.export_summary_pdf` | owner, treasury | ReportLab: KPI strip, data integrity, balance line chart, wallet donut, PnL and flow bars, largest disposals/activity, wallet appendix | none |
| Austrian E 1kv PDF | `reports export-austrian-e1kv-pdf`, alias `reports export-austrian`, `ui.reports.export_austrian_e1kv_pdf` | Austrian taxpayer, Steuerberater | ReportLab, German: cover, taxable summary 1.1–4, details 1.1–4.5, holdings, Besonderheiten, explanations, landscape transaction appendix, FinanzOnline Kennzahlen, FAQ | wholly Austrian |
| Exit-tax PDF | `reports export-exit-tax-pdf`, `ui.reports.export_exit_tax_pdf` | Austrian taxpayer leaving | fixed-pitch text lines | Austrian |
| Wealth statement PDF / XLSX / CSV | `reports export-wealth-{pdf,xlsx,csv}`, `ui.reports.export_wealth_{pdf,xlsx,csv}` | taxpayer, bank, tax adviser | point-in-time holdings, Alt/Neu split, optional valuation (cost basis, spot rate, lower-of-cost-or-market), optional per-wallet breakdown; portrait PDF | Austrian Alt/Neu labels when Austrian book |
| Source-of-funds PDF | `reports export-source-funds-pdf`, `ui.source_funds.export_pdf` | bank/exchange compliance | ReportLab: cover, flow diagram, overview, narrative, data sources, gates, source mix rings, landscape detail tables, disclosure preview | report title/subtitle per jurisdiction |
| Source-of-funds bundle | `reports export-source-funds-bundle`, `ui.source_funds.export_bundle` | compliance recipient | ZIP: the PDF, disclosed evidence files, `manifest.json` with SHA-256 | as above |
| Audit package | `ui.reports.export_audit_package` | auditor | directory: `manifest.json` (evidence summary) and copied evidence; no rendered report | none |
| Full report CSV | `reports export-csv`, `ui.reports.export_csv` | spreadsheet users | one file, 12 sections stacked with title rows; floats in Python `repr` (exponents possible); `_sat` float and `_msat` int columns | none |
| Full report XLSX | `reports export-xlsx`, `ui.reports.export_xlsx` | accountant | the same 12 sections as sheets plus Verify, Acquisitions, Disposals, Control, Quarantined with live formulas | Austrian readme text |
| Capital gains CSV | `ui.reports.export_capital_gains_csv` | spreadsheet users | 13 columns incl. `at_category`, `at_kennzahl` | Austrian columns always present |
| Austrian XLSX / CSV bundle | `export-austrian-e1kv-xlsx`, `export-austrian-e1kv-csv` | Steuerberater | Übersicht, 13 numbered section sheets/files, Erläuterungen; German headers | wholly Austrian |
| Exit-tax XLSX | `export-exit-tax-xlsx` | Austrian taxpayer | overview and lots | Austrian |
| Year handoff PDF, XLSX and CSV ZIP | `export-year-handoff` (XLSX), assistant `report=annual` (all formats) | Year-end bookkeeping for every country | Overview, Wallets, Transactions, Journal, Balances, Roll-forward, Reconciliation, Excluded | none |
| Cross-check XLSX | `reports cross-check --xlsx`, `ui.reports.export_cross_check` | users of CoinTracking/Blockpit | Summary plus difference sheets | none |
| Transactions CSV/XLSX | `transactions export`, `ui.transactions.export_*` | owner | one ledger table | none |
| Platform CSV | CoinTracking / Blockpit formats | another tool's importer | the other tool's format | — |
| Lightning, commercial subledger CSV | `export-lightning-profitability-csv`, `export-commercial-subledger-csv` | owner | one table each | none |

The generic, non-Austrian user gets the fixed-pitch full report, the summary
PDF and the stacked CSV/XLSX. Since plan 20 the generic numbers come from
Kassiber's tax engine; RP2 is only its test oracle, and nothing RP2 itself
renders reaches a user.

Platform CSVs are another program's import format and keep that format.
Cross-check workbooks compare against such a file and stay a diagnostic tool;
they adopt the visual style only.

## One report model

Every report is a document of **sections**. A section is a titled list of
blocks: facts (label and value pairs), tables, charts and notes. A table has
an id (its sheet and CSV file name), typed columns and rows of typed cells.
Report kinds choose sections; renderers never choose content.

Shared sections, in this order wherever a report has them:

| # | Section (id) | Contents |
| --- | --- | --- |
| 1 | Cover and scope (`scope`) | book (workspace / profile), period, wallets in scope, fiat, country, method, generated at, journal input version, readiness |
| 2 | Summary (`summary`) | start and end value, net flow, realized gain, unrealized gain, fees, holdings quantity, benchmark |
| 3 | Holdings at period end (`holdings`) | per wallet and asset: quantity, cost basis, market value, unrealized |
| 4 | Disposals (`disposals`) | date, wallet, asset, quantity, proceeds, cost basis, gain, category |
| 5 | Income (`income`) | date, wallet, kind, quantity, value |
| 6 | Fees (`fees`) | network and venue fees in BTC and fiat |
| 7 | Transfers and custody (`transfers`) | internal transfers, swaps and pegs, reviewed custody notes |
| 8 | Open issues (`issues`) | quarantines, stale journals, missing prices, review gates, report blockers |
| 9 | Method and provenance (`method`) | method, engine, pricing sources, assumptions |

Disposals and income stay apart. Python's capital-gains rows hold both
(`entry_type` `disposal` and `income`), so the full report lists them in the
Disposals and Income sections, each with its own total (income at its value
when received, without cost basis or gain), as separate sheets and CSV files
(`all_disposals`, `income`). Where a figure is Python's combined total it says
so: the full report's headline figures read "Disposal proceeds and income" and
"Realized gain incl. income". The summary's realized gain and its largest
disposals count disposals only, as Python's do; the Austrian report, the year
handoff and the cross-check already keep income separate.

Columns are typed (text, code, date, fiat, BTC, msat, count, percent). The
type decides alignment, face and number format in every renderer. One
exception keeps the PDF readable: the integer `_msat` companion of a BTC
column appears in XLSX and CSV but not on paper.

A report kind is a selection: the summary is 1, 2, 3 (period end), activity
charts, the largest disposals and movements, 8, 9; the tax report is 1, 2, 4,
5, 6, 8, 9 plus the country layer; the full report adds every transaction.
Source-of-funds is a disclosure, not an accounting report: it keeps its own
sections (flow, sources, gates, disclosure preview) in the same style.

When a summary's selected period has yet to end, page one flags provisional
figures and explains the end date used for holdings and holding periods.
The month column identifies UTC buckets. Empty UTC months falling outside
the displayed local year are omitted. A month with a balance, fee, disposal
or flow stays visible. Incomplete exit-tax estimates carry a draft watermark
if quotes are missing or rows are quarantined. The managed PDF filename
also marks these estimates as drafts.

The summary's monthly totals include both sides of transfers between the
selected wallets. Net inflow subtracts the outgoing total from the incoming
total. Summary fees come from each transaction’s fee field. The payment
history of a source-of-funds statement can also include fees recorded as
separate journal entries. The summary and full report plot month-end balances only when there
are at least two months. Single observations stay in the table. The summary
omits the flow chart if all values are zero. With names hidden, the
summary replaces wallet names with custody types. Separate positions
can share a custody type. Each keeps its quantity and cost basis.
Identical empty wallet rows and identical coverage rows on paper show
a count. The underlying tables keep each row.
The wealth statement groups holdings by custody in privacy mode.
Its scope covers the selected wallets, including those without a
balance at the cutoff. The optional breakdown only lists holdings.
Where the Austrian split is known, a quantity-only statement gives
Altbestand and Neubestand their own figures. A statement with valuation
shows the split under the total quantity.
In the exit-tax, full and Austrian reports, the holdings table title
also changes to reflect the custody column when names are hidden.
The scope and footer use the same label for the journal input version.
Wealth and exit-tax PDFs print rate pairs as searchable text. The
exit-tax notes describe which rates the estimate uses, what remains
incomplete and which evidence requirements need individual review.

### Country layer

A country adds sections at fixed slots and extra columns at the end of shared
tables. It never changes a shared column, label or order.

- **Austria** (`at`): after Income, an *E 1kv* section with one row per
  Kennzahl (code, the form's German wording, amount) for each tax year the
  period covers; disposals gain `regime` (Alt/Neu) and `kennzahl` columns;
  Method lists the moving-average method, the 2021-03-01 Neuvermögen
  cutoff, the self-custody Kennzahl mapping (172/174/176, 801 outside
  E 1kv) and the domestic-provider placeholders (171/173/175) as unsupported.
  Exit tax is its own report kind built from the same sections.
- **Generic**: Method names the lot method (FIFO, LIFO, HIFO, LOFO), the
  long-term threshold in days and Kassiber's tax engine; disposals gain a
  `term` (short/long) column.
- **United States** (`us`, preview): after Income, *Form 8949* (one table,
  `form_8949`, every row with its tax year, part, box, columns (a)–(c),
  (d), (e) and (h), wallet and transaction), *Schedule D lines* (table
  `schedule_d`: per tax year the short and long boxes, proceeds, basis and
  the line 3 and 10 amounts, ordinary income, network fee basis and the Form
  1040 digital asset question; a year without forms reads "Unknown year")
  and *ordinary income and network fees* (`us_income`,
  `us_network_fees`); Method states the holding-period rule, the pool scope
  and the forms. See [the US specification](tax-country-us.md).
- **Ireland** (`ie`, preview): after Income, *CGT computation (Form CG1)*
  (tables `ie_cg1`: per calendar year lines 1(k), 10, 11, 14, 17, 18, 19 and
  21 to 23 in whole euros; `ie_rate_lines`: the net gain taxed per payment
  period (line 24 or 25) and rate; `ie_payments`: the exemption, the CGT on
  crypto, the 15 December and 31 January payments, an initial-period
  overpayment and Case IV income), *disposals* (`ie_disposals`: date,
  kind, consideration, allowable cost, gain, payment period and rate) and
  *Case IV income and review* (`ie_income`, `ie_review`: flags and held
  transactions with Ireland's codes); Method states FIFO across wallets,
  the Dublin calendar, the rates, the exemption, losses brought forward and
  the ordinary basis. See [the Irish specification](tax-country-ie.md).
- **United Kingdom** (`gb`, preview): after Income, *SA108 Capital Gains Tax
  summary* (`gb_sa108`: per tax year the section and its boxes in whole
  pounds; `gb_years`: the exact figures, annual exempt amount, the three
  reporting tests and SA100 box 17; `gb_rate_split`: 2024-25 before and
  from 30 October), *computations and section 104 matching*
  (`gb_computations`: one row per token and UK day with its same-day,
  30-day and pool parts; `gb_matches`: every match with the pool before a
  pool match) and *section 104 pools and miscellaneous income* (`gb_pools`
  at each tax year's end, `gb_income`). A book with a transaction the rules
  refuse shows only `gb_refusals` and withholds every figure; a year whose
  last disposal is within 30 days of the report's time is marked
  provisional. See [the UK specification](tax-country-gb.md).

New countries plug in through `report_design/countries.rs`: a country
registers a `CountryLayer` under its registry code with the generator name
its registry entry lists (`us.form_8949`). The layer's `collect` adds its
data to the report model (`country_layer`) when the model is built, its
`sections` come right after Income and its `method` facts join Method, so a
country never touches another's builder; a test requires a layer for every
country generator the registry lists (Austria's layer predates the hook and
stays inline). XLSX and CSV exports carry the
[country preview notice](tax-countries.md#preview-countries) where applicable.
Regular PDF reports carry a short disclaimer about the recorded data and
tax advice once in the first page footer and nowhere else. XLSX shows it on the
summary sheet and the CSV summary as `report,disclaimer`. Source-of-funds
statements have their own scope note.

A caveat appears only when it applies to this report, once, and before the
figures it affects: a tax year or period that is still running, and sources that
do not reach its end, are noted with the scope on page one. The CSV summary
(`period,notice`) and manifest (`period_notice`) carry the first, as they do the
second. The table of those
sources stays with the open issues. Text for the book's owner (which command to
run, what to check before sharing) belongs in the app, not in a document
someone else reads.

### Austrian sections

The Austrian PDF overview places a short label above each euro amount
and its Kennzahl below it. The FinanzOnline table retains the full field
names. The workbook keeps self-contained labels for the same figures.
Sections Kassiber does not calculate read "not included" and have no figure.
The transaction list keeps notes, descriptions and tags in their own `note`
column, which a report without names leaves out in every format.

Today's Austrian report numbers its sections (1.1 Veräußerungen Altvermögen …
4.5). The shared report keeps one Disposals and one Income table; each row
carries a `section` column with today's Austrian section number (`1.2`), so an
accountant can still filter a section. The Kennzahl page keeps an index of the
sections: number, title, the Kennzahlen it feeds, whether Kassiber models it,
rows and amount. Python's English assumption texts are translated by their
code; an unknown code keeps Python's text. The transaction appendix is wide
and gets landscape pages.

### Transaction confirmations

**Preview transaction confirmation PDF** uses the compact source-of-funds layout
with the wordmark, dawn artwork, amount band and numbered sections on one
portrait A4 page. The preview and PDF come from one Typst layout. The
service rejects extra pages and off-page text. The document describes one
confirmed local observation, separate from a proposed transaction or a
source-of-funds declaration. It names the payment direction, uses exact
integer quantities, distinguishes the sent amount from the total debit
and marks known test networks with a watermark. The optional euro equivalent
uses the recorded EUR rate or, when absent, the proportional share of the
recorded EUR value for the principal. **EUR only** puts this value in
the amount band and omits the original quantity, fee and total debit.
Both euro modes require a stored EUR valuation. A BTCPay on-chain send is
recorded as one total with the miner fee inside it. Once the book holds the
transaction's inputs and outputs, the document names the payment and the fee
from them; until then, or when another wallet funded part of the transaction,
no confirmation is issued. The booked amounts do not change. The reference section
includes a short digest of the entry ID. When present, the full TXID fits
on one copyable line aligned above the entry reference. It appears only when the
explicitly typed ID matches the on-chain identity and the entry carries no
off-chain marker or payment hash, including in the raw import. This keeps
Lightning hashes and provider references private even when an older import
labelled them as TXIDs.

### Source of funds

The source-of-funds PDF renders the saved case snapshot. The desktop starts
with the [Overview](source-of-funds-review.md#pdf-layouts). It uses
an explicit set of aggregate fields for origins, destination and reconciliation.
The holder can select additional fields, document summaries, originals and
the target ID with its saved public explorer link. All layouts name the
holder’s declaration in the title, identify Kassiber as the software and
say whose records it rests on. Shared PDF templates leave the author
field empty.

All layouts open with the pixel wordmark and a small print of
Kassiber's [dawn motif](desktop.md). The renderer draws the same fixed
orange pixels for every book, clear of the figures. The
transaction purpose, selected amount, receipt date and reference value
follow where applicable. Numbered sections share the same orange markers
and a single rule above the reconciliation total. A partial selection is
labelled as such and omits the whole transaction's valuation.

In the compact layout the disclosure setting stays in the export controls.
Neither the first page nor continuation headers use a book caption.
Source categories replace the opening
gross row only when their integer amounts add up exactly to that row in
the same asset. Otherwise sources and reconciliation stay separate.
The compact statement describes gaps and holder attributions in words.
Evidence percentages and bank counts remain in the private review. The
reference value at receipt is distinct from purchase cost. Missing records
remain visible in text when the holder includes that information.

The [payment path](source-of-funds-review.md#payment-path) keeps that opening
and fits short paths on the same page. A linked heading leads to a separate
page for longer statements and ID lists. Selected TXIDs each have a caption and a copyable line.
Each PDF contains at most one payment path. The compact path reads only
the frozen route classification and disclosed totals. A way through the
holder's wallets alone is part of the sources picture. Otherwise lines show the
ways through and past shared transactions. With explicit release, the final
spend's input amounts set the band proportions. The caption reports earlier deductions
and the final fee separately.
An unresolved or unavailable path uses a text description. Both
compact layouts total only the purchases selected for the recipient and
group identical unknown funding notices.

In the detailed layouts the opening statement
shows the selected amount, its valuation if available, economic origins and the
recorded differences between gross sources and the target. Each original fiat
amount belongs to its whole source. A difference in valuations does not
establish a gain or loss. The PDF keeps multiple source assets separate.
Graded cases show nonzero evidence categories and proportional allocations,
including fractions of a satoshi. The allocation chart covers up to five
sources. The table retains the exact shares when a small bar is hard to see.
The cover shows a single divided bar only when all displayed shares add
up to the target in integer msat. It quotes a combined purchase cost only
for whole imported purchases in one currency.

Two pictures carry the statement. Orange is the money, black is where it
starts and ends, grey is everything else.

- **Sources.** Each source category enters the amount at one scale, with fees or
  another recorded difference beside it. It appears only when the sources add
  up exactly to the recorded gross amount in one asset and there are at most
  five categories. An unknown origin is dashed. Where the recorded way leads
  only through the holder's wallets, one block stands for them. A shared
  transaction, a declared gap or an unresolved boundary removes that block. The
  summary gives no number of transfers; the payment path and the detailed
  layouts do.
- **Payment path.** The detailed layouts draw the way as a line. A station is one
  wallet and each dot in it one entry. Entries of one wallet that follow each
  other, or go the same way side by side, share a station. The connections keep
  their evidence: solid for transfers, dotted for the holder's confirmation,
  dashed for a declared gap, two rails for a shared transaction. Branches get
  their own lane and print the amount they pass on. The line continues in the
  next row. Beyond 16 columns the middle of a run folds into "27 more stops"
  with the weakest evidence inside it. A fold never contains a declared gap or
  joins shared transactions with ordinary transfers.

The table under the line lists every connection in order. Omitting flow links
hides it. The line needs a graded path in one asset with a single end and at most
four lanes. Ambiguous groupings, deferred privacy boundaries, incomplete data
and wider paths use the tables alone.
With flow links enabled, the fallback table preserves each connection in
the saved simplified flow by endpoint and amount. The diagram never
changes allocations or combines fiat valuations.

Transaction table levels retain the saved distance from the target, independent
of these visual positions. One table covers transaction and level details when
both are selected. Values can overlap within a level and are never summed there.

The detailed statement shows the payment path on its first page when it
fits and links to selected sections by number and page.
Continuation headers link back to the opening. The scope includes the
target timestamp, transaction counts and snapshot hash. The appendices
share landscape pages and repeat column headings when a table continues.
The PDF translates recognized codes and standard privacy notices. Findings,
authored explanations and unfamiliar wording keep the saved text. See the
[layout choices](source-of-funds-review.md#pdf-layouts).

## Language

The book's tax country picks the language: Austrian books read German, every
other book English. Every label, note and heading is a key in one string
table per language (`crates/reports/src/report_design/strings.rs`); builders
and templates never translate ad hoc, and a test requires both tables to hold
the same keys. German uses the Austrian tax terms (Veräußerungen,
Anschaffungskosten, Einkünfte, Altbestand/Neubestand, Spekulationsfrist,
Wegzugsbesteuerung) and Austrian month names (Jänner); the Kennzahl wording is
verbatim from today's Austrian PDF.

| Format | English | German |
| --- | --- | --- |
| PDF numbers | `1,234.56`, `−0.5` | `1.234,56`, `−0,5` |
| PDF dates | `2025-03-15`, `2025-03-15 14:05 UTC` | `15.03.2025`, `15.03.2025 14:05 UTC` |
| PDF months | `2025-03` (axis `2025-03`) | `März 2025` (axis `Mär 25`) |
| PDF percent | `59.2%` | `59,2 %` |
| XLSX | real numbers and dates; headers in the language; date format `yyyy-mm-dd` | the same numbers; date format `dd.mm.yyyy` |
| CSV | machine format: plain decimals, ISO dates, English `snake_case` headers | identical to English |

Sheet and CSV file names are the table ids in every language, so a script
reads either book the same way.

## Visual style

- **Type:** DM Sans (upstream 4.004, Regular and Medium) for text and
  amounts, amounts with its tabular figures (`tnum`) so columns line up;
  JetBrains Mono (2.304 Regular) for identifiers such as codes, ids and
  hashes, plus the compact statement's headline amount and section numbers.
  Liberation Sans is the glyph
  fallback (Greek, Cyrillic, ₿); characters no bundled font draws become
  U+FFFD before layout, so nothing renders as a missing glyph. Sources and
  hashes: [`crates/pdf/fonts/README.md`](../../crates/pdf/fonts/README.md).
- **Identity and navigation.** Every PDF opens with the bundled Kassiber
  wordmark and report title. The desktop starts regular exports in privacy
  mode. It replaces the book caption with a generic label and removes the
  book fact, including in the shared model used for XLSX and CSV.
  Holdings by wallet omit the account column in this mode. Holdings by
  account hide the name and retain the amounts. A wallet's custody class
  cannot be inferred from its account name. The audit package has separate
  controls. The wordmark and dawn motif sit above the left-aligned title.
  Regular reports with more than 120 table rows link to all titled sections
  in a two-column index; shorter ones need none. The detailed source-of-funds statement uses the same layout for
  its selected sections. Each entry links the section number, title and
  actual page number to the heading. PDF bookmarks cover the whole report.
  From page 2 the underlined running title returns to the cover.
  Links work across page rotations.
- **Colour.** PDF headings use near-black ink and Bitcoin orange
  (`#F7931A`) marks sections. The shared palette in `kassiber_pdf::palette`
  includes blue for charts, amber for caveats and red for blockers.
  Index entries use dark text, muted numbers and fine horizontal rules.
  Source-of-funds reports use underlined references, grey bands for transfers
  and orange for shared transactions. Labels, numbers, line weights and dashes
  keep the information available in black and white.
- **Tables and figures.** Pale grey PDF headers and fine horizontal rules
  guide the eye across amount columns. A column gives up its spare width before
  text in another one wraps, and the longest text wraps first. Regular reports
  print a transaction ID by its first eight and last six characters; the
  workbook and CSV carry it whole. Detailed tables use a warm tint
  behind totals. Headline figures use the same column widths on every row.
  Six figures form two rows of three. Labels align at the top and values
  share a baseline even when a label wraps. The heading carries a shared
  three-letter unit once. Mixed units stay beside the corresponding figures.
- **Numbers:** right-aligned; fiat with two decimals and thousands
  separators, the currency named once in the column header; BTC with eight
  decimals, `sat` where the report option asks for it; true minus sign
  (−) for negatives; percentages with one decimal. Unknown values print
  `—` with the reason in a note, never `0`. In sparse columns (fees, gains
  and disposal counts by month) a zero prints `–` so the few values stand
  out; XLSX and CSV keep the zero.
- **Dates:** per [language](#language).
- **Page:** A4 portrait, 18 mm side margins. Tables wider than the page
  switch the section to landscape pages. Adjacent landscape sections share
  a page unless the report requests a page break. A table whose header words do not
  fit side by side (a long unbroken wallet name) hyphenates its headers
  instead, so its last columns stay on the page. The PDF tests check every
  rendered page for text past its edge (`Rendered::off_page`); only text
  wider than any page (a 400-character unbroken description) may still run
  off, never a figure. Running header from page 2:
  *Kassiber · report title* left, *book · period* right. For source of funds
  the left link uses the declaration title alone and Minimal omits the book. Footer on every page:
  generation time and journal version where applicable on the left,
  page count on the right. Only the last page links to the public
  [Kassiber repository](https://github.com/bitcoinaustria/kassiber).
  PDFs and previews show the generating CLI or daemon's version and
  seven-character commit beside that link. The commit matches the desktop
  sidebar when both binaries come from the same revision. A separate daemon selected with
  `KASSIBER_BIN` can have a different revision.
  Both labels are self-reported. A modified build can print the same labels.
  Builds without a known commit still include the version.
  Every export also gets a separate [check code](#check-codes).
- **Charts:** few and quiet: a balance line (market value solid, cost basis
  dashed, quantity thin on a second axis) and monthly bars (gain/loss,
  inflow/outflow). Axes step on round values (1, 2, 2.5 or 5 times a power of
  ten: `0`, `20k`, `40k`; German `20 Tsd.`, `1,5 Mio.`), one hairline per
  tick. Charts never split across pages, so the summary puts its Activity
  section right after the headline figures, where it starts on page 1, and
  the holdings after it.

## XLSX

The same document as the PDF, as sheets in the same order: a `summary` sheet
first with the facts and headline figures, then one sheet per table with the
table id as its name (`holdings_by_wallet`, `disposals`, …), the same in
every language. Headers are frozen and autofiltered and read in the book's
language; amounts are numbers with formats (`#,##0.00` fiat, `0.00000000`
BTC, up to 11 decimals for other crypto assets, `0` msat), dates are dates
with the language's date format, never text.
Widths account for the column type, translated heading and text values.
The summary spans titles and notes across both columns. Long labels wrap.

Annual handoff captions show the first and last local dates. The scope also
records the inclusive start and exclusive end as UTC instants. Opening and
closing balances follow the wealth statement’s wallet pool rules at each
cutoff. Where transfers or a pool transition prevent reconstruction and
there is no applicable holdings snapshot, the remaining asset basis is
allocated by quantity. Global pools always use this allocation.

Checks a reviewer recomputes stay live formulas: the year handoff's
roll-forward and reconciliation columns are formula cells over the row's own
columns with their computed values cached, and the full report's
verification appendix (Verify, Acquisitions, Disposals, Control, Evidence,
Quarantined) keeps its formulas. Headers and totals use the PDF palette.
Verification inputs remain neutral, passes are teal, coarse checks amber
and failures red. Report sheets have orange tabs, a printed Kassiber header
with the sheet name and a page counter. The printed footer and the workbook's
`kassiber_version` and optional `kassiber_commit` properties give the build
labels. Sheets print one A4 page wide with
frozen rows repeated at the top. Wide tables use landscape orientation.
Import templates stay separate.

| Workbook | Sheets |
| --- | --- |
| Full report | the full report document, then the verification appendix unless `--no-verify` |
| Austrian E 1kv | the Austrian document (Kennzahlen, sections, disposals, income, holdings, transactions); the PDF shows the holdings on request only |
| Exit tax | the exit-tax document |
| Year handoff | scope and status, then wallets, transactions, journal, balances, roll-forward, reconciliation and excluded rows |
| Cross-check | a summary of the comparison, then one sheet per outcome (differences, only in the tool, only in Kassiber, excluded, matched, not comparable) |

## CSV

Machine-first, one file per table. The full report's bundle is one ZIP
(`reports export-csv --file report.csv` writes `report.zip`; the desktop's
managed name ends in `.zip`); the Austrian bundle is written into its
directory. Single-table exports (transactions, capital gains) stay one file.

- file name = table id (`holdings.csv`, `disposals.csv`, …);
- header row only, stable `snake_case` column names, no titles or blank rows;
- UTF-8 without BOM, `\n` line endings, RFC 4180 quoting;
- dates and times ISO 8601 in UTC (`2025-03-15T14:05:00Z`);
- amounts as plain decimal strings without exponent or grouping: BTC from the
  exact msat value with eight places (`0.12345678`, `0.05000000`, zero as
  `0.00000000`) and more places only for the sub-satoshi digits an msat
  amount has (`0.000000015`, up to eleven: `0.00000000001` is one msat),
  never rounded; fiat at the stored precision;
- every BTC amount has an integer `_msat` column beside it;
- unknown values are empty, with the reason in a `*_status` column where the
  model has one;
- a single-table export that can be a draft list (transactions) ends with a
  plain `status` column holding `draft` or `final` on every row, so the file
  itself says what the envelope's warning says;
- `summary.csv` holds the facts and headline figures as `section`, `key`,
  `value`, `unit`; labels stay in PDF and XLSX;
- `manifest.json` lists `schema` (`kassiber.report/1`), report kind, book
  (workspace and profile labels), period, fiat, country, generated at, journal
  input version and every file with columns, row count and SHA-256.
  CSV bundles, source-of-funds bundles and audit packages include the build
  in the top-level `kassiber_version` and optional `kassiber_commit` fields
  of their manifests. Individual CSV files keep their existing columns and rows.

The new layout replaces today's CSVs outright; there is no legacy option.

### CSV changes against today

CSV consumers break on renames, so every change is listed here and the
manifest's `schema` lets a consumer detect the new layout.

| Today | New | Why |
| --- | --- | --- |
| full report: one file of 12 stacked sections with title rows | one ZIP: `summary.csv`, one file per table, `manifest.json` | stacked sections cannot be loaded by any CSV reader without hand-editing |
| transactions: a title row and a section title row above the header | header row only | title rows break CSV readers; the title stays in the envelope |
| transactions: a draft list said so only in its section title (`Transactions (draft: … withheld)`) | a last column `status`, `draft` or `final` on every row | without title rows the file itself must still say it is a draft |
| `quantity`, `amount`, `fee` as Python float `repr` (`1e-08` possible) | `quantity_btc`, `amount_btc`, `fee_btc` as exact decimal strings with eight places, more only for sub-satoshi msat | floats lose msat precision and exponents break spreadsheets; the suffix names the unit |
| `*_sat` as float msat/1000 | removed | duplicates `*_msat` with less precision |
| `*_msat` integer | unchanged | exact |
| `cost_basis`, `proceeds`, `gain_loss`, `market_value` floats | same names, decimal strings, `fiat_currency` column | names are already clear; values become exact text |
| capital gains: `at_category`, `at_kennzahl` on every book | only in Austrian books (country columns) | generic users get empty Austrian columns today |
| Austrian bundle: German headers (`Börse`, `Anlage`, …) and merged total rows | snake_case headers, totals in `manifest.json` and the E 1kv table | German headers stay in PDF/XLSX where people read them |

Unchanged: platform CSVs (another program's format), the transaction export's
column names except the unit suffixes and the added `status` above, and every
`_msat` column.

## Export proofs

The default save creates only a comparison code. When the sender asks for a
[Kassiber Proof](kassiber-proof.md), the PDF ends with a page under the Kassiber
Proof wordmark that says in one sentence what the proof shows, prints the
proven figures and carries the QR code above the words *Don’t Trust, Verify*,
which stay in English in every language. It uses
the head, figure box and footer of the other pages. The black hole fades out
inside the margins, so the page prints well. The proof
itself sits after the last trailer dictionary. Workbooks and ZIPs carry it in
the QR image. The page of a source of funds shows the deposit, its amount, the
number of transactions and the oldest year. If there are any, it adds how many
starting points, links stated by the holder and untraced inputs the path has.
A stated link or an untraced input changes its headline to *Part of this path
is verifiable*. The
exporter and the desktop compare the three totals and the method of a tax
report with the proven ones, also in a report without names. Previewing a
report never starts the prover.

## Check codes

Every report or transaction export, for every tax country and format, leaves
a PNG beside it, named `<file or folder>.verify-qr.png`. Its QR opens
<https://kassiber.app/verify/> with a salted checksum in the link's fragment,
and the page compares the original file in the browser.
The CLI, the desktop daemon and the AI tools share one path
(`crates/reports/src/verify_qr.rs`, called by the store after any writer).

**What it says.** The bytes are the ones this code was made for. It is
unsigned: it does not prove who made the file, that a report is final, or that
its figures are right. Anyone can replace a file together with its code.

- Saving a full, summary, wealth, exit tax, country form or source-of-funds
  PDF adds a final comparison page in the report language. Its **Kassiber Proof**
  wordmark uses the same pixel grid as the cover. The name applies to the
  page whether or not the PDF carries a proof. This includes
  the PDF inside a source-of-funds bundle. Its code covers that PDF alone.
  The desktop preview includes this page with a static, blurred pattern
  and a localized **Preview only** label. It has no encoded data. The
  final export fills that space with the code. The page distinguishes
  file comparison, an embedded file proof and an embedded calculation
  proof. It describes local verification in Kassiber and the browser and
  links to the verification guide and GitHub.
  Final page counts and saved hashes include it.
  The one-sheet transaction confirmation keeps the exact preview bytes.
- The [embedded comparison](../../crates/kassiber-verify/README.md#embedded-pdf-comparison)
  lets a recipient drop the PDF by itself. That checks consistency with
  the code in the same file. For an independent check, get a code through
  a trusted channel and supply it first. An externally selected code always
  takes precedence. The website and its downloadable offline copy share
  the Rust comparison with **Verify** in the desktop Reports panel.
- The separate PNG covers the final published bytes. An XLSX,
  ZIP or CSV stays exactly as written. A folder (Austrian CSV, audit package)
  is covered with all its files and relative paths, and its code sits outside.
  If a folder named on the CLI holds other files too, those are neither read
  nor covered, and the answer says so.
- Public labels: tax country, report type, backend version and the short
  commit when known. Transaction lists, transaction confirmations, source of
  funds, Lightning, commercial and audit exports name no country. A draft or a
  report with missing rates carries `-draft` in its type. No name, file name,
  period, amount, identifier or book data goes in. The format is
  [KFILE1](../../crates/kassiber-verify/README.md#universal-file-comparison).
- Only a saved export gets a code. Previews, print layouts, report reads and
  the export preview make none. A transaction confirmation is previewed and
  then saved by the desktop from the same bytes, so its code is made at that
  save; the preview only states the labels (`verify_labels`).
- Readiness, freshness and draft checks run first. A refused export leaves
  neither file nor code.
- An existing code is never overwritten. Exporting to the same path again
  numbers the new one (`.verify-qr-2.png`) and warns that the earlier code
  belongs to the previous contents. The image gets no wider permissions than
  the export.
- If embedding fails, the PDF is refused before publication. A later failure
  to save the separate PNG leaves the export in place. The answer's `verify_qr` has
  `status` `created`, `skipped` (`disabled`, or `non_regular_target` for a pipe
  or device) or `failed` with a `reason` and `message`. `created` adds `file`,
  `covers`, the labels and optional `warnings`.
- `--no-verify-qr` omits both the comparison page and the separate PNG.
- Making a code opens no connection. Only a person opening the link does; see
  [privacy](privacy-and-security.md#check-codes-on-exports).

The desktop copies the code beside a file saved elsewhere and offers it as
**Check QR** on the save confirmation. An assistant learns the outcome, never
a path.

Not covered: command output redirected with `--output`, wallet labels
(BIP329), balance checkpoints, chain-analysis graphs, logs, and encrypted
backups or replay bundles. They are not report exports.

## What must not change

- Tax numbers: every amount is the same as Python's model for the same book,
  and the renderers receive finished models; no tax, journal or custody
  decision is made while rendering.
- The Austrian filing's legal labels: Kennzahl codes and their wording.
- Report-readiness barriers: stale journals, custody blockers, freshness
  blockers and review gates refuse an export exactly as today.
- Privacy: no descriptors, xpubs, addresses lists or wallet configuration in
  any export; wallet labels only.
- Reproducibility: byte-identical output across runs and processes of the
  same build for a fixed `generated_at`. PDF metadata dates come from the
  report, fonts and templates are embedded, and the Typst world is sealed
  (no system fonts, files, packages or network).

## Implementation

`crates/reports/src/report_design/` holds the document types and the three
renderers (`mod.rs`), the language rules (`locale.rs`), the string tables
(`strings.rs`), one builder per report kind (`summary.rs`, `full.rs`,
`austrian.rs`, `exit.rs`, `source_funds.rs`) and the country layers
(`countries.rs`, the United States in `us.rs` over `crate::us_tax`, Ireland in `ie.rs` over `crate::ie_tax`, the United Kingdom in `gb.rs` over `crate::gb_tax`). Builders
take the data Python's reports produce and decide nothing a tax, journal or
custody decision depends on. The PDF template is
`crates/pdf/templates/report.typ`; the engine is sealed (`crates/pdf/src/engine.rs`).

Desktop preview and PDF export share the report builders and the same
Typst layout. Preview converts those pages to SVG in memory with
`typst-svg`. The desktop rasterizes them for display. It provides no
file picker, link navigation or embedded attachment viewer. Saving runs
the normal export again with the selected options and current data.
Only the export creates files or saved markers. See the
[desktop contract](daemon.md#desktop-invoke-contract) for request limits.

Evidence for every rolled-out report:

- a data-parity test: the model handed to the renderers equals Python's for
  fixture cases, refusals included (`crates/reports/tests/report_design.rs`
  for the summary's 23 cases, `crates/reports/tests/full_pdf.rs` for the full
  report's 89: Python's `_build_full_report_context` values, exact;
  `crates/reports/tests/austrian_pdf.rs` for the Austrian report's 47: the E
  1kv report, portfolio and transaction rows Python's writer receives;
  `crates/reports/tests/source_funds_pdf.rs` for 14 saved source-of-funds
  cases and refusals; the exit-tax report in its vectors);
- whole-process tests (`tests/test_rust_pdf_exports.py`) run each CLI leaf and
  daemon kind against Python and require identical envelopes, errors, files,
  saved and filed markers and database effects, except where this document
  lists a necessary difference;
- PDF, XLSX and CSV bytes repeat across runs and processes;
- mutation entries (`crates/reports/scripts/report_design_mutations.json`,
  `crates/pdf/scripts/mutations.json`) for the model and formatting rules;
- PNG samples for two books built with the CLI
  (`crates/reports/scripts/report_design_books.py`: an Austrian
  moving-average book from 2020 and a generic FIFO book from 2022) rendered by
  `crates/reports/scripts/report_design_prototype.py` into
  `target/report-design/{austria,generic}/`.

Cost of the engine (2026-11-05, clean `cargo build --release -p kassiber`, 8
jobs): the binary grows from 85.8 MB to 137.9 MB (71.3 MB to 110.1 MB
stripped; the four bundled fonts are 0.8 MB of it) and the clean build from
3 min 22 s to 5 min 04 s wall, 945 s to 1490 s user CPU.

## Rollout

One report per commit, each with data parity against Python's model.

| # | Report | Commands | State |
| --- | --- | --- | --- |
| 1 | Summary | `reports export-summary-pdf`, `ui.reports.export_summary_pdf` | native, shared design |
| 2 | Full report | `reports export-pdf`, `ui.reports.export_pdf` | native, shared design |
| 3 | Austrian E 1kv | `reports export-austrian-e1kv-pdf`, its alias `reports export-austrian`, `ui.reports.export_austrian_e1kv_pdf` | native, shared design |
| 3 | Exit tax | `reports export-exit-tax-pdf`, `ui.reports.export_exit_tax_pdf` | native, shared design |
| 4 | Source of funds | `reports export-source-funds-pdf`, `ui.source_funds.export_pdf` | native, shared design |
| 4 | Wealth statement | `reports export-wealth-pdf`, `ui.reports.export_wealth_pdf` | native, shared design |
| 5 | XLSX | full, Austrian, exit tax, cross-check, verification, year handoff | native, shared design |
| 6 | CSV | full, capital gains, Austrian bundle, transactions | native, shared design |
| 7 | Bundles | `reports export-source-funds-bundle`, `ui.source_funds.export_bundle`; `reports export-austrian` is the Austrian PDF (row 3) | native, shared design |
| 8 | Registration | every report export leaf and kind above is registered natively and never falls back to Python | native |

Two report routes are not report-design work: the audit package
(`ui.reports.export_audit_package`) renders no report (it writes an evidence
summary as JSON and copies evidence files), and `reports privacy-mirror` is a
read. Both are native; see the [audit and Mirror port](rust-audit-mirror.md).

### Envelope differences

Envelopes, file names, overwrite and managed-destination rules and errors
keep byte parity with Python except where the new format changes them:

| Report | Field | Difference |
| --- | --- | --- |
| Summary | `pages`, `bytes`, `report_snapshot.content_sha256` | the new PDF's; `title` stays Python's (`Kassiber Summary Report`) while the PDF's own title follows the book's language |
| Full report | `pages`, `bytes`, `report_snapshot.content_sha256` | the new PDF's; `title` stays Python's (`Kassiber PDF Report - <scope>`) |
| Exit tax | `pages`, `bytes` | the new PDF's; Python registers no saved marker for it, and neither does Rust |
| Source of funds | `pages`, `bytes`, `renderer`, `title` | Typst renders a localized holder declaration. The export title follows the PDF. No saved marker. |
| Full report XLSX | `bytes`, `sheets`, `rows` | the design's sheet names (then the appendix's); `rows` counts the design's table rows |
| Austrian, exit-tax and year-handoff XLSX | `bytes`, `sheets` | the design's sheet names; every other key keeps Python's value |
| Cross-check XLSX | `bytes` | the envelope names no sheets |
| Full report CSV | `file`, `bytes`, `sections`, `rows`, `report_snapshot.content_sha256` | the ZIP's path (`.zip` instead of `.csv`), size and hash; `sections` lists the design's table ids and `rows` counts their rows; `title` and `wallet` stay Python's |
| Austrian CSV bundle | `files`, `sheets`, `report_snapshot.content_sha256` | the design's files (`summary.csv`, one per table, `manifest.json`) and table ids; `form`, `tax_year`, `rows` and `summary_rows` stay Python's |
| Transactions and capital-gains CSV | `bytes` | the new columns' file; `rows`, `title`, `wallet`, `warnings` and `range` stay Python's |
| Source-of-funds bundle | `bytes` | The ZIP includes the declaration PDF and updated hash. The manifest explains what hashes can establish. Minimal includes only selected originals with neutral names and omits book and case identifiers. |
| Austrian E 1kv | `pages`, `bytes`, `report_snapshot.content_sha256`, `renderer` | the new PDF's; `renderer` is `typst` instead of `reportlab`; `title`, `sections` (Python's section ids without `faq`, which the layout no longer has), `assumptions` and `transactions` stay Python's |

## Owner decisions (2026-11-04)

1. **Language:** German with Austrian formats for Austrian books, English
   otherwise; one string table per language. See [Language](#language).
2. **Fonts:** full upstream DM Sans and JetBrains Mono, pinned by SHA-256;
   amounts move from mono to DM Sans tabular figures; Liberation Sans as
   fallback with a test for Greek and Cyrillic wallet labels.
3. **CSV:** the new format, no legacy option.
4. **Austrian sections:** shared Disposals and Income tables with a `section`
   column; a section index on the Kennzahl page.
5. **Colour.** PDF and XLSX reports use the shared palette above.
