# Source-of-funds review

In the desktop, choose a transaction to open its report. The list starts
with incoming payments, including the receiving side of paired transfers.
For a deposit, use **All wallets** to select the receiving wallet. Each
receipt shows its destination first. A transfer's sending wallet appears
below it once the journals identify the transfer. Under **Filters**,
**All flows** also shows outgoing payments and rows with no movement. The eye opens
transaction details. The list uses the space between the filters and
**Coverage of all incoming payments**. Scroll within it for older entries.
In the coverage breakdown, **Hide amounts** masks the totals. **Hide all**
also removes the percentage chart and shares while keeping entry counts.
A new selection starts with the full amount. Choose
**Change amount** in the report to explain a portion. **Planned sale or
exact ID** in the transaction list lets you change the purpose or enter a
specific reference.

**Prepare PDF** shows the interactive payment graph below the sharing
options. Expand the stations there or use **Review payment path** to
investigate gaps. Both views keep the same zoom and expansion state.
Hover over a station or move keyboard focus to it to highlight its direct
connections. Focus a line at its midpoint to follow that connection alone.
These highlights leave the evidence grades and sharing choices unchanged.
The graph is private. Select **Show payment path** to include a simplified
route in the compact PDF. Switching views does not approve an export.
The app's Back and Forward arrows follow these views and keep edits in the
open case. **Change transaction** returns to the list.

Review original attachments separately before including them in a bundle.
The date of issue comes from the clock at export.

The transaction shortcut and **Resolve open questions** open the same graph.
When only history is missing, choose **Review gap**. Select a station for
details. Long routes with up to three sources can open with the intermediate
stations folded together. **Show all … stations** expands the same graph
from the sources forward. A long path with room for its parallel branches
reads from top to bottom. Inbound and outbound entries remain separate.
**Pan and zoom** opens the free canvas. **Back to overview** folds the intermediate
stations again.
Warnings and unresolved history keep the path expanded. Use **Fit graph** for
the whole route, or **Go to start** and **Go to target** to inspect either end.
The local graph marks a gap only at a matching transaction. **Add origin**
opens the missing payment with its amount and asset already set. Choose a
source, optionally adding a name, record or note. When the history is
unavailable, **Document gap** opens the same form with **Origin unknown**
selected. You can add a note or go back. Only confirming the form links
the entry in the book. A documented gap remains visible in the PDF.
The separate **Unknown** source type in the manual editor records a source
without specifying its economic origin. It does not document a history gap.
Before saving, the app calls out the gap and shows the amount at the source,
before deductions, if there is one unambiguous amount and amounts are visible.
Names and notes can appear in the technical appendix.
The choice of files and identifiers to share stays separate.
The legend below the expanded graph shows the line styles used on that path.
**Notes** explains limitations. Expand multi-party transactions to compare
your inputs, outputs and the recorded classification.
Findings for this payment remain visible. **More tools** includes the optional
assistant, book-wide decisions, manual source and link editing and bank statements.
Book-wide decisions can affect other transactions.

When a stale custody link and an allocation shortfall refer to the same
incoming payment, the graph lists the payment once. **Details** keeps both
findings and their actions available. Opening a report checks the active
book's journals. The selected payment remains in view during this check.
If the journals need processing, the desktop normally rebuilds
them locally before showing the payment path. This step never starts a
wallet or rate sync, pairs transfers or approves a disclosure. If automatic
processing is unavailable or fails, **Recalculate journals** remains available
for stale links. Only the resulting review determines whether export is
available. See [desktop updates](desktop.md#loading-and-freshness).

Amounts and **PDF contents** appear side by side in wide windows and stack
in narrow ones. Expand **Other recorded outflows** to inspect the transactions
behind that deduction locally. The technical appendix
also shows an interactive graph of the report's disclosure-filtered flow. Exact references,
recipient and detail controls, and saved flow graphics are expandable. The
PDF arranges the saved graph for print. For an existing transaction in
the default summary without IDs, files or a statement, **Save in book**
confirms the displayed selection and saves the case in one action. Other
selections keep a separate confirmation and save screen. In the compact
editions the confirmation lists the released purchase and sale details,
document summaries, original files and transaction IDs from the recipient
preview. When an ID is included, the desktop explains that recipients can
look up amounts and earlier payments on public blockchains even if the PDF
omits them. References before and after a multi-party transaction also
carry a warning that the IDs can link payments. Both paths require a
current exportable review and the matching disclosure diagram. Approval
is bound to the review fingerprint. Changes to evidence, amount or disclosure
options require another review. Restoring a draft never grants approval.
Truncated reviews, stale responses and preview errors block export.
The selection flags a PDF language that differs from the interface.
**PDF preview** displays the report for the current review.
A disclosure change requires a fresh preview request. Original files stay
outside the viewer. Additional disclosures still go through **Review
disclosures**, and a bundle with originals requires confirmation there.
**Save in book** writes the reviewed PDF into the book, both from the
form and from **PDF preview**. **Save a copy…** opens the file dialog
for each additional copy. ZIP exports still prompt for a copy.
The viewer flags disclosed wallet names and transaction IDs.
Open **Saved** in the toolbar to open or reveal the book file.
After making a copy, the same menu shows the selected file and lets
you switch between it and the book file. **Edit selection**
returns to the disclosure options for another review. **Done** returns
to the previous form. After a successful PDF export the file confirmation
appears above the disclosures. **Go to reports** shows the confirmation
near the top of Reports, with the same file selected. Changing
the tax year keeps it visible. Leaving Reports or starting another export
clears that confirmation. Disclosure settings remain separate.
Canceling the copy dialog keeps
the book's file and the current selection. While the completed selection
is current, the confirmation on the form lets you select, open or reveal
the book file or its copies. **Save another version in book** starts another export.
The technical edition also shows the case ID and snapshot hash. The desktop sends
nothing to a bank or external service.

The Rust review service in `crates/reports/src/source_funds_review.rs`
combines the source-of-funds report with
target-reachable links, sources and attachments under one database read
snapshot. It does not interpret custody or tax independently. The result names
the canonical book and target, the normalized report recipe, current findings,
and a review fingerprint. Guided reviews also return `pdf_language` from
the book's tax profile. Bounded record lists explicitly report truncation.
The fingerprint covers provenance and evidence edits even when those edits do
not invalidate journals. Coverage shares immutable inputs only for one request;
there is no persistent report cache that can outlive a book change.
A smaller target amount follows a single complete, explicit same-asset route
with exact millisatoshi ratios; this changes only the report projection, not
the authored allocation. Multiple possible sources and ratios requiring
rounding remain unresolved.

Stored source, link and case listings refuse fractional or nonfinite
millisatoshi quantities with `validation`. They do not truncate legacy values
into a different BTC display amount or rewrite the retained evidence.

For Bitcoin spends the suggested funding links split the payment in integer
msat. Each link needs a positive payment share. If rounding leaves too little
input value to cover the debit, the smallest necessary number of additional
inputs gets one msat each from the largest shares. Fees stay within each
input's remaining value. If that is impossible, no automatic link is offered.

A report states the gross upstream demand its reviewed routes require, per
source denomination, and says so explicitly when that gross differs from the
selected target. The simplified flow gives a link a `share_of_target` only
when the gross equals the target in a single matching asset. The separate
graded attribution divides the net deposit among its sources proportionally,
even when fees reduced the deposit. A route difference is named as
network fees in a graded report only when the disclosed fees add up to
the difference and no unresolved privacy boundary remains. When one wallet
sweeps all its outputs through several fee-only rounds and free remixes,
the gross requirement includes each reconciled fee once. A partial spend
does not inherit a whole round's fees. A difference that includes other
booked movements is broken down separately. The
verdict is computed once and stored as
`allocations.route_difference_explanation`, so a saved case renders what it was
saved with rather than whatever today's rules would conclude. Source denominations are
never summed together, so a peg-out route funding a BTC target from an L-BTC
root shows both assets rather than one target-denominated total. An `unknown`
root source is exportable but establishes no economic origin, so coverage
reports it in its own `unattributed` bucket rather than as fully traced or
attested, and the report carries a matching `unknown_origin` warning naming the
unattributed amount. Cases saved before source assets and gross demand were
recorded are not re-exported; re-run the report and save the case again.

### PDF layouts

Every source-of-funds PDF identifies the holder’s declaration in the title.
The summary opens with the amount and a picture: each source category flows
into it in proportion, with recorded deductions beside it. The picture uses
only figures the summary discloses, and appears only when the sources add up
to the recorded gross amount in one asset. Otherwise a table lists them. An
unknown origin is dashed. A block names the holder's own wallets when the
recorded way leads through nothing else, without saying how often. The basis closes the first page in two sentences: whose
records the statement rests on, and that intermediate steps and wallet names
are left out or grouped. The PDF makes no claim about verification. Reminders
for the holder, such as what sharing the report reveals, appear in the app
before the export and stay out of the document.
Preparation and confirmation say when the PDF shows multi-party transactions,
even with all transaction IDs and individual path amounts omitted. The
confirmation also shows whether the recipient sees amounts per path.
The logo and project link credit the software. The PDF author field stays
empty. Source-of-funds PDF keywords identify the software and report type
only. The country profile still determines the language of the document.
These rules also apply when exporting a previously saved case.

A recipient cannot establish authenticity from the layout, a link, a version
string or a matching SHA-256 inside the same ZIP. Anyone can modify the
software or replace both files and hashes. Check the underlying records
independently when assurance is needed. Export eligibility is an internal
check on the supplied data.

The desktop starts new and reopened reviews in **Summary** (Minimal). The PDF groups
sources by kind and asset, shows the destination category, date and selected
amount, and reconciles differences where the records allow. The desktop and
PDF show the recorded reference value for a full transaction when available.
Both omit that value for a partial amount or if any purchase price is
shared without its quantity in either compact edition. The PDF identifies
holder attributions, gaps and warnings in words. When documented missing
history is the only finding, the gap notice covers it once. Other warnings
remain visible. For a single shared price without a quantity, the confirmation
and PDF state that the purchased quantity and overall cost are omitted.
When the quantity is included, the price applies only to that quantity.
Both explanations are independent of private entries.
The summary omits coverage percentages,
bank-match counts and internal purchase numbering. Only purchases referenced
in the shared statement are numbered, and only if needed to tell them apart.
Intermediate transfers, names, free text, bank entries, attachments and
transaction IDs stay out by default.

Expand **Attribution and bank matches** for the private breakdown. A transfer
can be documented even when the holder supplied the link to the original
purchase. A linked bank entry supports payment for that purchase. It cannot
establish how the buyer earned the money.

Select **Destination transaction ID and available explorer link** only if
the recipient needs the ID.
This can add one 64-digit hexadecimal reference for an existing transaction.
A matching saved public explorer link can accompany it. Private explorer
addresses and planned sales never produce an explorer link in this summary.
Check the preview again after any change. Minimal starts with a PDF alone.
Selecting an original changes the output to a ZIP containing the compact PDF
and just the selected files. Return all files to internal or summary before
saving another PDF-only case.

On the CLI, add `--omit-section identifying_details` when reviewing and saving
the case. Add `--reveal-mode minimal` to that option only for the target ID.
The target must have a recorded on-chain TXID. A provider's own reference
cannot qualify by looking like a transaction hash.
The omission forces evidence grades and recipient masking. Individual
`show` overrides and broader reveal modes cannot expand the summary. A
`hide` override still suppresses the target ID. The saved investigation and
machine output contain sensitive records. Share only the reviewed PDF.

### Payment path

Check **Show payment path** to add a short account of how funds moved to the
overview. The second part groups transfers between the holder's wallets and
recognized shared transactions, including remixes. It leaves out individual
rounds, participants, times, outpoints and wallet names. A single diagram
shows the source and destination totals. Two rails mark funds that went
through shared transactions, a single line the other transfers. A path without
shared transactions needs no diagram of its own: the picture of the sources
gives the number of transfers between the holder's wallets. Sharing the
split replaces them with bands proportional to the amounts. If the saved
records cannot support a continuous
BTC path, the PDF describes the available steps in words. The diagram
describes allocations and cannot trace individual satoshis. A short diagram
and its explanation share the overview page when they fit. With a separate
statement or an ID list, the overview links to the payment path on a new
page and the running title returns to the first page.

Select **Show branch amounts and the final network fee** only to disclose
the split immediately before the final spend. Band widths then reflect
the two amounts before that fee. The caption also gives the difference
between the gross source total and those inputs when the recorded amounts
establish a positive difference in integer millisatoshis.
This requires a whole BTC transaction,
separately attributable inputs and an exact reconciliation to the target.
Kassiber does not estimate a split after an earlier merge. The choice is
independent of transaction IDs and starts off for every new target.

No IDs are selected initially. Expand **Choose additional transaction IDs to
share** only if a particular reference is needed. The local list groups wallet
entries with the same hash. A recorded spend into or out of a shared transaction
can identify a useful reference without naming a protocol. For example, choose
the preparation transaction or a later spend. Together they can link the two
sides of a CoinJoin. Each ID also exposes public neighbours. Leave the boxes
clear unless that disclosure is intended. The destination has a separate switch.
Changing the payment path setting or switching to or from the technical
appendix clears releases and requires another review. If an entry is
still being checked, it returns to the editor as a private draft. Apply it
again in a compact edition. Original files can independently reveal any of
these details.

On the CLI use both `--omit-section identifying_details` and
`--omit-section intermediate_details`. In a recipe put both strings in
`report_options.omit_sections` and start with `reveal_mode: "labels_only"`.
Keep `report_options.diagram_detail` at `"summary"` for lines without amounts.
When `report.path_amounts_available` is true, `--diagram-detail detailed`
includes the split. Review `disclosure_preview.payment_path.amounts`
before saving. Older cases without a frozen route retain the text version.
The second omission requires the first. Older clients that ignore the second
omission fall back to the overview. Select a local `report.path_candidates`
transaction ID with `--reveal-override ID=show` or
`report_options.reveal_overrides`. The core accepts only typed, 64-digit
hexadecimal TXIDs on the selected path. A privacy marker, a recognized shared
transaction or a hide decision on any active wallet entry suppresses the
hash across entries. Inspect `disclosure_preview.payment_path.references`
and `explorer_links` before saving. Bitcoin Regtest cases carry a test-data
label and no public explorer links in either compact edition.

### Records and holder statements

The statement rounds recorded EUR purchase prices to cents, rounding a
half cent up. Funding portions must sum to that price. The journal keeps
the exact recorded value. Reusing an earlier case keeps only purchases
compatible with the current route and price. Review disclosure again.

In the report, expand **Add details and records** to review files
already attached to the target, upstream transactions, links and sources.
Add a saved email (`.eml`), scan or other file to the target with the local
picker. Kassiber never connects to a mailbox. An assignment says which claim
the record supports. It creates no transaction, ownership proof, bank match,
cost basis or tax event.
A link stays a private reference. For a bank statement use the separate
[bank-line workflow](bank-statements.md) to review particular payments.

Choose **Read and compare locally** for one managed file. Poppler
(`pdfinfo`, `pdftotext`, `pdftoppm`) handles PDFs and Tesseract with English language
data handles PNG, JPEG and scanned pages. Both are optional system tools and require
[isolated readers](privacy-and-security.md#isolated-document-readers).
The MIME reader handles EML, including text from HTML without rendering the
message. The reader also accepts UTF-8 text, CSV and TSV. A TSV amount and
its EUR or BTC label may occupy adjacent cells in either order on the same
row. An ambiguous currency sequence prevents a purchase suggestion even
when another row matches. **Hide amounts** masks EUR and BTC amounts in
the local inspection results. The reader examines up to
three PDF pages and three mail attachments with a 16 MiB file limit, a
15-second subprocess budget and a 262,144-character limit. Exceeding
that limit or failing to obtain text for any inspected PDF page (including
a blank page) stops comparison for the whole document or email. If a recognized
PDF, PNG or JPEG among the inspected email attachments yields no readable
text, inspection stops and asks for manual review. No purchase suggestion
is made from the email body alone in that case. Results may miss
handwriting, mixed scans, embedded files or unfamiliar number formats.
Check the document manually if needed. The comparison shows date, amount,
provider and reference matches or conflicts where available. **Select this
purchase** is offered when one purchase matches the date and amount without
conflicts or multiple candidate values. The selection starts internal and
requires review. It does not import bookkeeping rows.

For a purchase, enter the full EUR price alone or include its funding sources.
The local purchase list pairs the price with the recorded quantity. Sharing
the price alone omits the quantity from the statement and removes the
reference value from the compact PDF. A recipient may still estimate the
quantity using a public exchange rate. To include it, also select the BTC
quantity for that purchase (`share_quantity: true` with `share: true`).
Kassiber takes `btc_msat` from the full BTC purchase in `requirements.purchases`,
even when only part of the purchase funds the deposit. The option is available
only for a known positive BTC quantity. Reuse clears both permissions.
With only a price, the funding origin stays open. If entered, the portions
must sum exactly to the price. Identify the source of savings
when known. A holder statement, an unavailable document and an unknown origin
are separate choices. The report can disclose a missing record without
resolving a gap in custody. A completed sale takes its own date and net EUR
proceeds. A reference value at deposit never populates this field.

Both compact editions show the selected amounts and reconciled deductions
in the report. When additional disclosures are selected, the save screen
repeats the target amount and lists the information being shared. The
summary uses the recipient projection. Private drafts, file labels and
the bank comparison stay out of that summary.

Each file starts internal. A summary adds the record type and claim to the
statement. It copies no text or metadata from the file. **Original** includes
the complete unmodified file, including embedded attachments and metadata.
The compact ZIP uses neutral file names and omits book and case identifiers
from its manifest. Original files are checked against the saved SHA-256 on
export. Kassiber does not automatically redact an original. Review a sanitized
copy separately if one is needed. The saved investigation remains sensitive.

For follow-ups, compare with the previous compact case for this target.
The comparison covers purchases, sale, document summaries, selected files,
target IDs and target amount. It is not a byte comparison of rendered PDFs.
Reusing the prior inputs resets disclosures and skips missing or changed files.
Recheck every entry. Saving creates a new immutable case.

On the CLI, start with a local JSON recipe such as the following. Substitute
the IDs returned by a review with `evidence_grades` enabled. The purchase
and selected email must belong to the traced case.

```json
{
  "evidence_grades": true,
  "report_options": {"omit_sections": ["identifying_details"]},
  "statement": {
    "purchases": [{
      "source_id": "SOURCE_ID", "eur": "1000.00", "share": true,
      "availability": "unavailable",
      "origins": [
        {"kind": "savings", "from": "salary", "eur": "700"},
        {"kind": "gift", "eur": "300"}
      ]
    }],
    "documents": [{
      "attachment_id": "ATTACHMENT_ID", "subject": "SOURCE_ID",
      "role": "purchase", "release": "summary"
    }]
  }
}
```

```sh
kassiber --machine source-funds review-context --target-transaction TX --inspect-attachment ATTACHMENT_ID
kassiber --machine --output review.json source-funds review-context --target-transaction TX --recipe-file recipe.json
kassiber --machine reports source-funds --target-transaction TX --save-case --recipe-file review.json --expected-review-fingerprint FINGERPRINT
kassiber --machine reports export-source-funds-pdf --case CASE_ID --file statement.pdf
```

Read `requirements.purchases`, `requirements.gaps`, the disclosure preview and
the fingerprint before saving. Save the reviewed recipe as-is. Conflicting
command-line options stop the save. The order of omitted sections or
per-transaction visibility choices does not matter. To change the amount or disclosure,
review the revised recipe and use its new fingerprint. For selected originals use
`reports export-source-funds-bundle` with a ZIP destination instead.
Keep the recipe, review and machine output private.

For more detail, expand **Technical appendix** and choose **Configure
appendix**. This replaces the summary. Under **Adjust report**, check the
tables to include and turn on **Detailed diagram** if needed. Review
recipient, masking, reveal mode, overrides and precision separately.
Transaction IDs and bank evidence can appear even with all optional
tables off. **Back to summary** returns to the compact report.

On the CLI, use `--evidence-grades` and `--omit-section flow_levels
--omit-section graph_nodes` for the initial technical selection.
Also omit `transaction_details` and `flow_links` to leave out all
optional tables. Use `--diagram-detail detailed` for the detailed diagram.
When level and transaction details are both selected, they share one table.
The local SVG
is a review aid and can contain more information than the recipient PDF.

The opening statement distinguishes acquisition records from evidence of
how the purchase money was obtained. It shows the target amount, the
original values of the sources, recorded fees and other uses of funds.
A declared gap or untraced share remains visible even when the quantities
balance. Follow the report-local source (`S-`) and transaction (`T-`)
references from the payment path to the registers. The disclosure section lists
included attachments (`E-`), accepted bank entries by source, and the
snapshot hash. The same funds may appear on several transaction rows.
Adding the fiat values of a level can double count them.

The detailed PDF opens with the same amount, reference value when applicable
and date as Minimal. Links below the evidence summary take you to the
selected details. Use the title in the page header to return. The scope
lists the target time and transaction counts. Short appendices share a
landscape page. A matching bank entry supports the funding of a purchase.
The recorded path after purchase is a separate question. On
graded routes that fit, **Payment path** draws the way as a line with a station
per wallet and a dot per entry. Dotted connections rest on an owner
confirmation, dashed ones on a declared gap, and two rails mark a shared
transaction. For wider or ambiguous routes the selected tables carry the
detail. When flow links are included, the table below the line gives exact
amounts and references. Wallet logos come from exact matches against a bundled list
of names. They do not identify a protocol or prove ownership.

An S-number identifies a source. A T-number identifies a wallet or exchange
entry in this report. Two wallets can record the same Bitcoin transaction.
When its ID is disclosed, click the T-number in the table under the line to see
the full ID and all corresponding entries. Click an entry in the register to see its
transaction details when included. Short hashes also link to the register.
The title on later pages returns to the cover.

An explorer link marked ↗ opens the explorer recorded in the saved
case. Compact editions keep Regtest IDs inside the document. A technical
appendix can link to a configured Regtest explorer. Check for private
hostnames and paths before sharing it. Opening an external explorer
link exposes the transaction ID to that explorer. Check
the destination before following any external link. Exporting the PDF or
bundle makes no explorer request.

### BTCPay orders and spends

After importing the store and processing journals, choose **All flows** to
open a supplier payment. For an exchange deposit, choose the receiving
transaction. **Review payment path** shows the BTCPay origin when the
records account for the money. Select the receipt to inspect its invoice
and order number locally. A receipt can pay just part of an order. Each
payment contributes only its own bitcoin amount and valuation.

Kassiber checks a settled payment against its current settled invoice,
the store, the unique confirmed wallet receipt and a matching BTC acquisition
in the current journal. The order number alone cannot match a payment.
When a Lightning or LNURL payment has no hash, its original payment ledger
can identify the receipt by the store, invoice and exact payment key.
If BTCPay supplied a hash, the wallet must confirm it.
An invoice is evidence of a receipt. It does not classify the sale for
taxes, establish a customer's identity or prove delivery of goods.

For full Bark or BTCPay on-chain history, a spend can draw from a single
remaining receipt or exhaust a known pool of receipts. The latter allocates
fees proportionally in whole millisatoshis. A separate Bark receipt fee
reduces that receipt's available balance. For Ark sends, exits and separate
maintenance fees, Kassiber requires a confirmed movement in the wallet's
Bark sync and verifies the debit against the imported amount and fee.
Once a successful wallet read is on file, it must also confirm Lightning
and on-chain sends, even if an earlier import marked them as confirmed.
Older books without a saved read can use the original Bark import marker
for those two types of sends.

Kassiber uses the latest successful read across direct wallet imports,
Bark conversions and book refreshes. If another sync updates the wallet's
history while a read is in progress, Kassiber rejects the overlapping
checkpoint and asks for a fresh sync. A background job superseded by a
successful direct read of the same Bark wallet remains visible in the job
history without blocking exports. Pausing the direct source preserves
its successful read and any separate report block. If two successful reads have the same
timestamp, only movements confirmed by both qualify. After a direct read
that ties or supersedes the last book refresh, the next book refresh reads
the whole Bark movement history again. It keeps the independent invoice
pagination so unchanged invoice pages need no extra payment lookups.
An excluded or file-imported row interrupts the path from that time onward.
Earlier complete payments remain traceable. A verified wallet transfer can
continue the path to another wallet or an exchange without another acquisition.
Descriptor wallets use the existing wallet input checks. A payment ledger can
document a receipt but cannot establish how funds left the underlying wallet.
Partial spends with several possible sources, unknown fees, rejected matches,
missing history and conflicting evidence need review. The report never writes
a source declaration or changes a custody decision.

Summary and payment-path PDFs omit order and invoice numbers. The technical
appendix can include them in the graph details with standard or full disclosure.
Review the references before sharing. Hiding the receipt's reference or
omitting the graph nodes withholds those numbers. The local review fingerprint
includes the reachable payment references even when withheld from the PDF.
The assistant receives the evidence category without the merchant references.

### Shared transactions and exchange records

Start from the transfer out of an owned wallet or the matching credit on
the selling exchange. In the desktop, choose **Where did this come from?** on the transaction. To trace the deposit locally from the CLI, run
the following after syncing wallets and importing exchange records.

```sh
kassiber journals process
kassiber review cases
# Resolve the relevant questions and process any changed inputs.
kassiber source-funds assemble --target-transaction TRANSACTION_ID
kassiber --machine reports source-funds --target-transaction TRANSACTION_ID \
  --evidence-grades --reveal-mode labels_only
```

The desktop uses graded reports. The CLI report and graded review recipes
default to 32 levels. The desktop and CLI run up to 16 assembly passes.
Ungraded review recipes retain the eight-level default used by existing
inspections. Explicit depth limits still stop traversal.

The evidence checklist in a graded report lists checks for the reader.
Passing the export checks does not guarantee that the recipient has every
document they require.

Kassiber uses the current journal and the wallet observers’ own input and
output evidence across the book. A protocol name or denomination pattern
never establishes ownership. The same rules handle Whirlpool, Wasabi,
JoinMarket and Payjoin. A balanced remix needs no answer. A net debit needs
a [reviewed explanation](custody-resolution.md) even when it fits inside
the mining fee. A net receipt needs an acquisition classification.
A stale answer, contradictory parent, excluded leg or quarantine prevents
automatic traversal. Connecting another wallet can change the observed
legs and reopen an earlier question.

`shared_transactions` lists each reached round once in chronological order.
It records the owner's total inputs, outputs, mining fee, payment or service
fee and acquisition in integer msat. A round's amounts cover the owner's
whole participation, even if only part later reaches the target. An
`evidence_grade` on a round describes the wallet observations. A separate
`classification_grade` marks the owner's explanation. Allocation is
proportional and does not identify individual coins after a shared round.
For a detailed case with the round's ID disclosed, new snapshots also store
the network and observed input and output counts. The PDF shows these counts
for the whole transaction separately from the holder's amounts. A 5 × 5
transaction has five inputs and five outputs. This says nothing about the
number of participants or the coordinator. A balanced remix with no wallet
entry keeps its round number in the register. A snapshot without counts
continues to render without them.
Only full disclosure includes the owner's outpoints. The preview lists
those outpoints and hides an input when its parent is hidden. No other
participant's input, output reference, address or whole-round fee is
needed for the report. Sharing a visible transaction ID still allows
the recipient to look up that public transaction.

An automatic purchase root requires a matching exchange CSV import batch
with a file hash, exact positive fiat pricing, an unmodified purchase kind,
a current BTC acquisition and a verified withdrawal naming the payout
transaction. The withdrawal plus its separate fee must consume the entire
unambiguous pool of earlier purchases in that wallet. The report derives
these links locally. It writes no source declaration and respects manual
links and rejections. An API price alone, a generic ledger, an opening
balance or an ambiguous pool needs further evidence. A purchase record
shows how BTC was acquired. The source of the fiat can still require
separate bank or income documentation.

A row whose reviewed upstream covers all of it can continue toward the target
with only part of its amount: a Whirlpool Tx0 sends most of its value into the
mix and the rest to the badbank wallet and the coordinator, and a reviewed gap
bridge carries less than the outbound row because the owner classified the
residual as a network fee. Such a row is not `ambiguous_allocation` when the
current journal accounts for every millisatoshi of the part that does not
continue: the row is not quarantined, every quantity posting is a wallet,
fee or external (booked disposal) posting, the custody moves, fees and
disposals add up to the row's full outflow, and the demand arrived only
through verified custody links whose moves cover it. The report lists each
such row under `allocations.partial_continuations` (network fee, disposal,
moves to other own wallets, and value used further along the route without
reaching the target). The route difference then counts those remainders: when
they are only fees, it is still `network_fees`; otherwise its kind is
`booked_custody` with the disposal and own-wallet parts named. A remainder the
books do not explain keeps blocking. Upstream demand is not scaled down: the
gross requirement still shows the full reviewed sources, and the explanation
says where the rest went.

`reports source-funds --evidence-grades` (daemon argument `evidence_grades`
on `ui.source_funds.preview` and `ui.source_funds.cases.save`) adds evidence
grades, separate from a link's arithmetic `confidence`. Minimal cases always
include grades. For detailed cases the flag controls the grade breakdown
and link labels. Each graded graph edge and simplified-flow edge carries
`evidence_grade`:

- `proven`: chain facts from the owner's wallets, a verified same-wallet spend
  (`utxo_spend`), a custody move the journal verified natively or a reconciled
  movement within the imported exchange account.
- `owner_confirmed`: an owner-reviewed pair or link over observed
  transactions, including hand links through a CoinJoin.
- `owner_declared_gap`: a bridge from the custody-gap review, a missing-history
  attestation or opening balance, and any evidence the report cannot place.
- `declared_source`: a root source; its edge also names `source_backing`
  (`bank_statement`, `document`, `exchange_record`, `btcpay_record` or `owner_statement`).
  A document backing requires a managed file attached to that source. A URL or an attachment to a transfer alone cannot supply it.
  An imported purchase is a declared economic origin backed by the exchange
  record. Its documented movement counts in the wallet or exchange records
  bucket. A settled BTCPay receipt uses the same distinction between the
  recorded movement and a declared economic origin. A manually declared source can count at most as owner-confirmed.
- `untraced` covers an unknown economic origin or demand with no reviewed link.

`evidence_grades` splits the target amount by the weakest grade on its route
(`untraced` for demand no reviewed link covers) and attributes it to root
sources in proportion to the reviewed allocations where funds were pooled.
The narrative states both, the text output adds a grade table, and a case
saved with grades prints the breakdown in the detailed PDF. A declaration
never reads as chain proof, and grades change no gate, ownership or tax fact.

Minimal cases freeze an additional `disclosure_preview.evidence_summary`.
Its `breakdown` splits `owner_confirmed` into two disjoint rows. The
`owner_at_source` share has at least one transfer, every intervening transfer
is graded `proven` and only the source attribution depends on the holder.
Direct declarations and paths with owner-reviewed transfers remain in the
residual `owner_confirmed` row. Older snapshots keep the combined figure.
The Minimal PDF omits the allocation status and bank statistics. The
private review and the detailed report retain the underlying figures.
The detailed PDF shows amounts per evidence type. Percentages describe
how the target amount is split across sources.

Graded reports suppress fee attribution across unresolved privacy links.
Legacy ungraded reports without a resolved round retain the historical fee
explanation, which can still name fees on a route with a privacy warning.
Use the graded report for a new investigation.

Reviewing a link is not editing it. The editor is built from exact stored
millisatoshis rather than an 8-decimal projection, only fields the reviewer
deliberately changed are sent, a rejection may not carry an allocation edit, and
`ui.source_funds.links.review` accepts optional
`expected_allocation_amount_msat` / `expected_from_allocation_amount_msat`
preconditions so an approval cannot land on amounts that changed since they were
inspected (`source_funds_link_stale`). Accepting a link still records an
explicit allocation policy. Batch eligibility has one definition, published as
`bulk_review.eligible_link_ids` on the inspection and used to bound the apply;
`eligible_beyond_inspection` counts eligible hops beyond the reviewed frontier.

Reviewed branching paths are evaluated in dependency order: every downstream
allocation reaches a shared ancestor before its root sources are consumed.
An additional intermediate wallet therefore cannot change coverage merely by
changing traversal order. The planner reads only the bounded target graph;
cycles, depth/size limits, insufficient source amounts and ambiguous partial
source selection still block export.

When complete native history realizes an existing reviewed custody shortcut,
the journal stores a local reconciliation certificate against that component
revision and input version. Every native claim must be fully selected by the
quantity arbiter. The report can then retain the user's already reviewed
compressed disclosure without creating a second MOVE or adding intermediate
wallet identities to it. A stale journal, retired component or retracted route
invalidates the certificate. These records are derived, not authored.

Fiat evidence for an exchange purchase can come from the user's own bank
statements: CAMT.053 and bank CSV files are imported as `statement`
documents, a line is suggested for a Bitcoin purchase only on an exact,
unique match, and an accepted line lands on a reviewed `fiat_purchase` root
source as `bank_evidence`. Lines are evidence only; see
[bank statements](bank-statements.md).

The CLI and built-in assistant cross the same interface:

```sh
kassiber --machine --output inspection.json source-funds review-context \
  --target-transaction TRANSACTION_ID
kassiber --machine source-funds request-input \
  --target-transaction TRANSACTION_ID --action attach_evidence \
  --recipe-file inspection.json --expected-review-fingerprint FINGERPRINT
```

The corresponding tools are `ui.source_funds.review_context` and
`ui.source_funds.request_input`. A recipe file can contain the returned
inspection envelope or the recipe itself. `connect_wallet`, `import_history`
and `attach_evidence` reuse the existing input cards. These requests are
advisory reads, not permission to change provenance. They also work for
transactions that are not quarantined: valid accounting does not necessarily
provide complete documentary origin evidence.

Before a card opens, Kassiber recomputes the original recipe and fingerprint.
The native attachment picker repeats that check after selection and stores a
managed copy on the exact target transaction. Analysis receives an opaque
token for that copy. Import/setup calls retain the original book scope.
Successful input resumes the original conversation; a changed conversation,
book, intervening draft or active turn prevents automatic continuation.
The agent then rereads the current case. Source assertions and links still
require the existing mutation consent, and provenance cannot authorize tax
pairing or turn a CoinJoin pattern into proof of ownership.

Automatic continuation carries the exact recipe in typed, ephemeral screen
context. AI requests reject recipes that would change under privacy redaction
or exceed the continuation size limit; use a short, non-sensitive destination
label and note for that path. Local CLI and desktop review retain their richer
recipe support.

Export readiness comes from canonical `explain_gates`. A reviewed declaration
of missing history can be disclosed as a gap; it remains an assertion about
unknown history. Recipients and disclosure choices remain explicit. Saved
cases bind the target, amount, planned-sale destination/note and disclosure
recipe.
The desktop also supplies the inspected fingerprint when saving; the daemon
rechecks it under the write lock before creating the snapshot.
The case and immutable snapshot are inserted atomically. A failed insert or
standalone commit leaves neither row; nested saves preserve the caller's
transaction and leave its final commit to that caller.
ZIP exports compare copied evidence with the saved file hashes and
retain frozen URLs. Missing or changed disclosed files block export, while
withheld modes never read those files. Publication replaces a prior ZIP only
after the complete verified archive is ready.

The interactive route uses the same `EvidenceGraph` canvas, camera, keyboard
navigation and layered layout as Chain Analysis. Its adapter accepts only the
report's canonical `simplified_flow` nodes and explicit edges; adjacent levels
never imply a connection. CoinJoin/PayJoin boundaries remain marked boundaries.
The printable SVG/PDF stays server-rendered from that same frozen report, so
interactive selection and zoom cannot alter disclosure or evidence authority.

The partial Rust R5 port serves the stored source, link, case and recipient
listings through the CLI and daemon, plus the daemon's paginated evidence
listing. These editor reads retain full attachment metadata without opening
evidence files. Case listings use their frozen recipient fields and do not
load or validate the saved report payload. They do not rebuild journals or
establish provenance, ownership or tax facts. Native source creation and managed
evidence association, link creation/review and managed-id attachment, plus
recipient creation, updates and soft deletion, are
available through the CLI and daemon. They retain the provenance boundary and
roll back failed writes. The in-product AI reaches the same services behind
its consent and once-only admission ([AI](ai.md)). The native report producer also
serves `reports source-funds` and `ui.source_funds.preview`, including
disclosure, current stored custody and
structural-lineage checks, recipients, explorer references, findings, text and
SVG diagrams. These reads hold a database snapshot and open no evidence file
or network connection. Tied-flow order is deterministic; its complete
bytes match one measured Python hash-seed variant. See the historical
[producer checkpoint](rust-shell.md#source-funds-report-producer-checkpoint-r5-partial).
Case saving through `reports source-funds --save-case` and
`ui.source_funds.cases.save` freezes the complete report, SVG, recipient fields
and target external reference. Report generation and both snapshot rows share
writer admission. The native daemon
`ui.source_funds.review_context` supplies the fingerprint used by reviewed saves;
those saves reject stale or truncated inspections under the same write lock.
CLI review-context, input handoffs and coverage share this producer.
Persisted suggest and assemble also use the native service; see the
[persisted-pass checkpoint](rust-shell.md#source-funds-persisted-pass-checkpoint-r5).
Native batch review revalidates the target's
suggested links against current stored custody or authoritative, wallet-scoped
structural lineage under the same write lock as approval. An explicit empty
selection approves nothing; CLI dry runs return the proposed result and roll
back every write. Neither path establishes ownership or tax facts.
PDF rendering (`reports export-source-funds-pdf`, `ui.source_funds.export_pdf`)
and PDF-containing bundles (`ui.source_funds.export_bundle`) use the native
PDF renderer (`crates/pdf`).

A saved deposit case that shows its transaction ID can include a
[wallet history proof](kassiber-proof.md#wallet-history-with-optional-signatures)
in its PDF. This adds an independent assessment of the selected payment path.
It leaves the case's link grades, reviewed custody, tax inputs and export
gates unchanged. A retired descriptor can corroborate an intermediate
output even if its signing device is gone. The sender's explanation stays
a declaration. Signatures cannot establish continuous ownership.
The proof export refuses a saved deposit whose ID, direction, asset, amount
or fee has since changed. Review and save the corrected case first.

Native `source-funds review-context` / `request-input` and the corresponding
daemon kinds bind the recipe, reachable editor records, evidence metadata and
input version to the same review fingerprint. The 200-record inspection caps,
truncation refusals and advisory input handoffs are unchanged from the Python reference.
Current deterministic bulk eligibility is computed outside that fingerprint.
Only an explicitly selected, bounded CLI recipe file is read; evidence files
remain unopened. See the [review checkpoint](rust-shell.md#source-funds-review-and-input-checkpoint-r5-partial).
Native CLI and daemon coverage classify historical inbound observations through
those report gates, including journal-backed receipts and verified transfers
without a manually saved source link. Rejected links still prevent automatic
attribution. Totals retain each inbound hop and already-spent inflows;
they are not a current-holdings calculation. The six buckets remain exhaustive,
and capped rows stay visible as `not_classified`. Shared report inputs live
only for that request. The truncated text includes skipped rows in its
claimed "classified" count, a display bug kept for parity with the Python
reference. See the historical [coverage checkpoint](rust-shell.md#source-funds-coverage-checkpoint-r5-partial).
Native `source-funds suggest --dry-run` previews local privacy-boundary,
current stored custody, structural-input and provider-hint candidates. It
retains the reference ordering, reviewed/rejected-link vetoes, confidence
supersession, target frontier and 500-row ceiling. Its preview savepoint
rolls back every temporary edit before returning the preview, including on
failure. Suggestions remain heuristic provenance requiring review; they grant
no ownership or tax authority. Evidence files and backends are not opened.
An older reviewed `utxo_spend` link may include change returned to the
same wallet. When the current evidence reproduces the original gross and
net exactly, `stale_structural_lineage` offers the corrected debit as
`suggested_from_allocation_amount_msat`. Open the link, fill in the
amount without change, check the debit and accept it. Filling the form
alone saves nothing. CLI users can review the link with `source-funds
links review` and `--from-amount` in BTC. A changed net, uncertain change
or stale journal requires a fresh investigation. The export stays blocked
until the reviewed amounts agree with the current evidence.

Persisted suggestions and assembly run natively through CLI and daemon.
Assembly loads inputs once, then commits each suggestion pass and each review
pass separately, retaining completed stages if a later stage fails. The CLI and desktop request up to sixteen passes.
A daemon call without a pass limit defaults to eight. The cap is sixteen. There is no assembly dry-run
contract. See the
[suggestion checkpoint](rust-shell.md#source-funds-suggestion-preview-checkpoint-r5-partial).

Uncaught failures on the source-funds daemon reads include an empty debug
string; typed refusals retain null. No traceback frames or stderr are
fabricated.

The AI tool executor calls the connection-scoped source-funds services
directly. It does not invoke the CLI or daemon transport. Its advertised
schemas, explicit consent, duplicate-call suppression, frozen book/input
binding and redacted projections cover source admission and case saving.
Direct CLI and desktop requests retain their own validation and case-review
fingerprint barriers; they do not enter the AI consent loop.

Recipient mutations preserve exact, profile-scoped references and frozen case
recipient fields. A duplicate-recipient constraint failure is a validation
error on plaintext books, but SQLCipher books keep a distinct, untranslated
error; this envelope difference is kept from the Python reference. No
recipient mutation tools are exposed to the in-product AI.

CLI and daemon source-funds failures follow plan 21's honest-native contract:
requested debug text is empty. CLI debug is null without `--debug`, while
daemon debug is null for typed refusals and an empty string for unhandled
service failures. Daemon errors retain the existing secret redaction floor.

Source/link evidence association keeps its write and response projection in
one transaction, so a malformed stored amount that fails the projection rolls
the association back. (The Python reference committed first, then failed.)
Batch review does the same for all of its updates. Persisted suggestion and
assembly passes keep each pass's write and response projection atomic while
retaining earlier committed assembly stages. These corrupt-record paths have
their own rollback tests.
