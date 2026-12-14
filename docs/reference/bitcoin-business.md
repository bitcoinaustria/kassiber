# Private Bitcoin invoicing and bookkeeping

A workshop agrees to supply €1,000 of work plus €200 of VAT for 0.012 BTC.
The owner wants to send an invoice, record partial receipts and give a
bookkeeper just the financial entries. Two independent [SDK](extensions.md)
guests implement this workflow. Neither can open a wallet, send an invoice,
fetch an exchange rate, spend, sign, broadcast or change the tax book.

* [Invoicing](../../extensions/invoicing/) knows the parties, terms and lines.
  It ages receivables. The host prints invoices and exports selected sales.
* [Accounting](../../extensions/accounting/) accepts just that sale or your
  own balanced journal entries. It reports separately in each currency.
* The [exchange contract](../../crates/commerce/src/lib.rs) carries a
  random local key, dates, currency, net and VAT amounts, agreed msat, receipt
  dates and msat, and an optional cancellation date. No names, invoice number,
  items, payment instructions, wallet identifiers or receipt references.
  **Amounts and dates can still identify people.** Use a fresh opaque key
  per sale and inspect the handoff before sharing. There is no automatic sync.

These are working examples for a small private register. Check local invoice,
VAT, valuation, retention and reporting rules before relying on them. The
examples assume accrual at issue, a fixed BTC amount, and no exchange
difference, fees or withholding. They make no legal or tax determination.

## Desktop invoice handoff

In **Settings → Extensions → Manage history**, choose the invoice or sale,
open the encrypted invoicing history and enter the sale key (the example
uses `E7WY9QN3`). Choose a new destination. Preview and check the exact file.
To save an invoice, select independently prepared terms matching the current
balance. The [example confirmation](../../extensions/invoicing/confirm-terms.json)
applies only before the first receipt. To pass a sale to accounting, use
the reviewed JSON as the accounting input below. Nothing is sent automatically.

**Erase records** removes an invoice and all its receipts from that history.
Check retention obligations first. Older backups and previously posted
ledger entries survive. Keep identifiers unique even after erasure.

## Run the example

In a trusted checkout, build with the pinned Rust compiler and the
`wasm32-unknown-unknown` target. Run these Bash snippets in the same terminal
with `jq`. Keep shell tracing off. Use the fictional data
here first. The demo uses a temporary private directory **outside book
backups** and one temporary passphrase held in the shell. For real data use
a durable private directory, separate strong passphrases via protected
descriptors, and separate backups of each encrypted file and its exact module.

```bash
cargo build --locked -p kassiber
cargo build --locked --release --target wasm32-unknown-unknown \
  -p kassiber-invoicing -p kassiber-accounting
umask 077
set -o pipefail
business=$(mktemp -d)
k=target/debug/kassiber
for app in invoicing accounting
do
  wasm="target/wasm32-unknown-unknown/release/kassiber_$app.wasm"
  pin=$("$k" --machine ext validate --file "$wasm" | jq -er .data.sha256)
  "$k" --machine ext install --directory "$business/modules" --file "$wasm" --sha256 "$pin"
  printf '%s\n' "$pin" > "$business/$app.pin"
done
read -rsp 'Temporary demo passphrase: ' demo_secret
printf '\n'
business_action() {
  local operation=$1 app=$2 action=$3
  shift 3
  "$k" --machine ext "$operation" --directory "$business/modules" \
    --sha256 "$(<"$business/$app.pin")" --state "$business/$app.age" \
    --action "$action" --passphrase-fd 3 "$@" 3< <(printf '%s' "$demo_secret")
}
```

First inspect [issue.json](../../extensions/invoicing/issue.json), especially
the payment instructions. They are literal, unverified text. Arrange a fresh
destination with your receiving wallet through a trusted channel. Confirm the
destination independently before sharing it. Do not put keys in an extension.

The following helper previews an append, displays the proposed rows and
requires you to type `yes` for that exact change. A missing history starts
empty and the first approved append creates it. A preview never creates it.
Check the path and event count before approving.

```bash
review_business_event() {
  local proposed token answer
  proposed=$(business_action preview "$@") || return 1
  printf '%s\n' "$proposed" | jq '.data | {destination, events, action, proposed, tables: .result.tables}'
  token=$(printf '%s\n' "$proposed" | jq -er .data.approval) || return 1
  read -rp "Append to $business/$1.age? Type yes to confirm. " answer || return 1
  [[ $answer == yes ]] || return 1
  business_action apply "$@" --approval "$token" | jq -e '.data | {applied, events}'
}
review_business_event invoicing issue --input extensions/invoicing/issue.json
```

### Print one invoice

Kassiber reads the selected invoice and its receipts without loading any
extension. Inspect the complete HTML, amount, payment instructions and output
path. For the demo, [confirm-terms.json](../../extensions/invoicing/confirm-terms.json)
contains the independently agreed amount and instructions. In real use
prepare that file separately from your agreement and receiving wallet.
Never copy terms out of an unverified preview. The check compares exact
values. It cannot prove who controls a payment destination. A settled or
voided invoice uses `"due_msat":"0"` and `"payment_instructions":null`.

```bash
review_delivery() {
  local document=$1 destination=$2 proposed answer token
  shift 2
  local -a args=(--state "$business/invoicing.age" --record-key E7WY9QN3
    --document "$document" --destination "$destination" --passphrase-fd 3)
  proposed=$("$k" --machine ext share "${args[@]}" 3< <(printf '%s' "$demo_secret")) || return 1
  printf '%s\n' "$proposed" | jq -r '.data | .destination, .terms, .document'
  token=$(printf '%s\n' "$proposed" | jq -er .data.approval) || return 1
  read -rp "Write this plaintext file? Type yes to confirm. " answer || return 1
  [[ $answer == yes ]] || return 1
  "$k" --machine ext share "${args[@]}" --approval "$token" "$@" \
    3< <(printf '%s' "$demo_secret") | jq -e .data.exported
}
review_delivery invoice "$business/invoice.html" --confirm-terms extensions/invoicing/confirm-terms.json
```

Print the self-contained HTML locally. It contains customer details. The
renderer escapes text and rejects markup and common URL forms. Nothing is
sent. Each destination must be new.

### Record receipts

Check the incoming payment in your own wallet, including finality, allocation
and fees. Do this for **each** receipt. Only then author a receipt with
`reviewed: true` and a stable unique local reference. There is no matching by
amount. The examples represent two already-reviewed fictional payments.

```bash
fields='issue.key,issue.number,issue.issued,issue.due,issue.currency,issue.lines,issue.due_msat,receive.key,receive.reference,receive.date,receive.msat,receive.reviewed,void.key,void.date'
business_action preview invoicing status --input extensions/invoicing/select.json --grant "selected:$fields"
review_business_event invoicing receive --grant "selected:$fields" --input extensions/invoicing/partial.json
review_business_event invoicing receive --grant "selected:$fields" --input extensions/invoicing/final.json
business_action preview invoicing list --grant "all:$fields" | jq '.data.result.tables'
business_action preview invoicing list --grant "all:$fields" --input extensions/commerce/as-of.json \
  | jq '.data.result.tables'
```

Review these field names before running the commands. The selected grant
shares the invoice and its related records. The all-records grant also shares
other invoices for the aging report. Neither includes customer, seller or
payment instruction fields. Descriptions and references can still identify people.

The first 300,000,000 msat clear €300. The next 900,000,000 clear €900.
At December 3 the same invoice still has €900 outstanding. Supply
`{"as_of":"YYYY-MM-DD"}` for an inclusive cutoff and days overdue. Without
a cutoff all events count. To cancel an unpaid invoice use `void` with
[void.json](../../extensions/invoicing/void.json) and the same selected grant before any receipts.
Refunds and credit notes need their own accounting treatment.

### Give the ledger one sale

Inspect the sale and its destination before approving the new plaintext
handoff. Check the proposed double-entry postings separately. Only an
approved ledger command persists them in the accounting history.

```bash
review_delivery sale "$business/sale.json"
review_business_event accounting import --input "$business/sale.json"
business_action preview accounting journal | jq '.data.result.tables'
business_action preview accounting statements | jq '.data.result.tables'
business_action preview accounting statements --input extensions/commerce/as-of.json \
  | jq '.data.result.tables'
```

| Event | Debit | Credit |
| --- | --- | --- |
| Issue | Receivable €1,200 | Sales €1,000 and VAT payable €200 |
| First receipt | Bitcoin €300 | Receivable €300 |
| Final receipt | Bitcoin €900 | Receivable €900 |

The balance sheet shows €1,200 in assets, €200 in liabilities and €1,000
in equity including the current result. The Bitcoin debit is a contractual
book value. The journal separately preserves actual msat. You can import the
open invoice first and repeat the handoff after a receipt or cancellation.
A new snapshot must preserve the terms and every earlier receipt in order.
Identical, older or conflicting snapshots fail. The file is untrusted input.
Verify its source and the actual amounts, even if it balances.

### Post other business events

```bash
review_business_event accounting post --input extensions/accounting/expense.json
review_business_event accounting reverse --input extensions/accounting/reverse.json
unset demo_secret
```

The account name sets its class. Use `asset.`, `liability.`, `equity.`,
`income.` or `expense.` followed by a local identifier. A manual entry takes
a unique ID, date, one currency and 2–128 distinct accounts. Each line has
one positive decimal debit or credit. The two sides must balance exactly.
Reverse a manual entry once on or after its date. The original remains.
Reports are cumulative through the selected date, without FX consolidation,
period closing or automatic tax filings.

## Amounts and limits

* Dates use real Gregorian calendar days in YYYY-MM-DD. Identifiers use
  1–64 ASCII letters, digits, underscores or hyphens. The private invoice
  number and opaque exchange key must each be unique in the register.
* Use canonical integer strings for invoice `due_msat` and receipt `msat`.
  Use decimal strings for prices and manual journal amounts. BTC has 11
  decimal places. EUR, USD, GBP and CHF have two. The contract stores integer
  strings in these units. Each amount must fit an unsigned 64-bit integer.
* Each invoice has 1–100 lines with positive integer quantities. Enter VAT in
  basis points per line, e.g. 2000 for 20%. Fractional minor units fail.
  A BTC invoice's agreed BTC must equal gross. A fiat invoice's Bitcoin
  consideration is explicitly agreed. Partial receipts are allocated at that
  ratio and must convert exactly. Excess payments or pre-issue, out-of-order
  and duplicate references fail. A different reference cannot establish that
  an actual payment is new.
* Accounting still replays its entire legacy journal. Invoicing uses typed
  records. Keep a backup before updating
  any package. See [history limits and recovery](extensions.md#private-application-history).
