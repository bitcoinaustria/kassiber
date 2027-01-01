# Tax and Journals Reference

Kassiber separates raw transaction storage from processed journal state. Reports should only be trusted after `journals process` has been run on the current data.

## Tax policies

Books carry tax defaults through the internal `profile` row:

- `tax_country`
- `tax_long_term_days` (generic policy only; Austrian Altbestand handling is wallet-specific)
- `gains_algorithm`
- `bitcoin_rail_carrying_value` (default on; controls the generic default treatment for BTC-equivalent rail changes)
- `cost_basis_pool_scope` (generic books offer `global` by default and `wallet`; the United States also offers `global_then_wallet` and defaults to `wallet`; Germany requires `wallet`; other countries require `global`)
- `disposal_order` (Austria offers `taxable_first` by default and `tax_free_first` for mixed wallet holdings)

and, beside the row, the book's own tax calendar where its country lets it
choose one ([book settings](#book-settings)).

Current policies:

- `generic` -> lot accounting in Kassiber's [tax engine](tax-engine.md)
- `at` -> Austrian accounting in the same engine (Austrian normalization, the regime tracker, and moving-average defaults for new wallets), with the report crate (`crates/reports`) keeping the current disposal-category / Kennzahl mapping

Fee units, the long-term threshold and the moving average's holding period
are policy choices other tools may make differently
([policy choices](tax-engine.md#policy-choices)).

Tax countries come from one registry ([tax countries](tax-countries.md)).
Every country other than `generic`, `at` and `none` is a selectable **preview**
country: the United States ([specification](tax-country-us.md)),
[Germany](tax-country-de.md), [Switzerland](tax-country-ch.md), the
[United Kingdom](tax-country-gb.md), [Spain](tax-country-es.md),
[Ireland](tax-country-ie.md), [Japan](tax-country-jp.md), and, with generic
rules on their legal tax years, [Australia](tax-country-au.md),
[New Zealand](tax-country-nz.md), [India](tax-country-in.md) and
[South Africa](tax-country-za.md). `none` is a book with no tax residence
and no capital gains tax ([specification](tax-country-none.md)).

## Book settings

Open **Settings → Book settings** or use **Book settings** in Reports.
Search settings by keyword (for example, FIFO) to open the corresponding
editor. Each row shows the current value. Open **Gains and losses** to choose how purchases are matched to
sales and whether wallets share cost basis. The book's country determines
which choices are available. Open **Maximum price age and review options** for the age limit on
cached prices. Review the effects of tax changes before applying them.
If you only rename the book, **Save** updates the name directly.

Use [tax scenarios](tax-variants.md) to compare methods, global and wallet
pools, groups and custom lot choices on the same journal inputs. Each
settings read includes `default_method`, `default_pool_scope`,
`journal_input_version` and `max_rate_age_minutes`. Applied policy changes
appear in `history`, and saved planning rules in `variants`, when present.

`kassiber profiles configure --max-rate-age-minutes 60 --dry-run` previews
a tighter cache limit. Choose 1–1440 minutes, with 1440 as the default.
On journal processing a cached sample must be at or before confirmation
(otherwise occurrence) and within the limit, including its endpoint.
An expired sample loses its review acceptance. A legacy cache price
without a timestamp needs a fresh lookup. A missing rate leaves the
valuation unresolved. Explicit transaction prices are preserved.

Every setting of any book, not only the open one, is read and changed in one
place:

- `kassiber profiles settings [--profile P]` and the read kind
  `ui.profiles.settings {"profile_id"}` return the book's settings and the
  choices its country allows: `tax_country` (and `tax_country_preview`),
  `fiat_currency` (`fiat_currency_locked` where the country fixes it),
  `tax_long_term_days` (`tax_long_term_days_editable` for a day-count
  holding period), `gains_algorithm` and `gains_algorithms`,
  `cost_basis_pool_scope`, `cost_basis_pool_scopes` and
  `disposal_order`, `disposal_orders`, `default_disposal_order`,
  `method_pool_scopes` (the scopes each method has), `require_coarse_review`,
  `bitcoin_rail_carrying_value`, `tax_year_start` (`MM-DD`),
  `tax_year_start_default`, `tax_year_editable`, `tax_year_presets`,
  `timezone`, `timezone_default`, `timezones` and `calendar_is_default`,
  and `calendar_invalid` when the stored calendar cannot be used
  ([tax years](#tax-years)).
- `kassiber profiles configure` and `ui.profiles.update` change any of
  `label` (CLI), `fiat_currency`, `tax_country`, `tax_long_term_days`,
  `gains_algorithm`, `cost_basis_pool_scope`, `disposal_order`, `require_coarse_review`,
  `bitcoin_rail_carrying_value`, `tax_year_start` and `timezone` (`default`
  returns either to the country's). The whole result is validated against the
  registry before anything is written. `--dry-run` / `"dry_run": true` writes
  nothing and returns the preview: `changes` (`field`, `from`, `to`),
  `journals` (`reprocess`, `processed`, `transactions`), `filed_reports`,
  `readiness` (`journals_stale_until_reprocessed`,
  `price_currency_mismatch_holds`, `filed_reports_may_be_impacted`,
  `tax_years_regrouped`), `price_currency_holds` when the currency changes,
  `tax_calendar_reset` when a region switch drops the book's own calendar,
  and `settings` (the projection above, after the change). Applying bumps the
  journal input version whenever anything the journals read changes, as
  `profiles set` does.

A day-count book's `tax_long_term_days` of `0` is not a zero-day holding
period: the journals read zero (or no value) as the country's default (365
for a generic book), a change to `0` stores that default, and every
projection and label (`profiles get`, the book settings, the desktop's
`taxPolicy` and `taxLongTermDays`, the Overview and readiness, and the
reports' settings) shows the days the book is taxed with, so a book stored
with `0` reads 365.

Refusals are typed: `method_scope_unsupported` (a method the engine has no
form of in the pool scope, refused when the setting is saved, not when the
journals run), `tax_year_start_invalid`, `tax_year_start_locked`,
`timezone_unknown` and `timezone_locked`, beside `validation` for values
the country does not offer.

### Tax years

A book's tax year starts on its country's `tax_year_start` in its
`timezone` ([registry](tax-countries.md#the-registry)). Countries with a
legal tax year Kassiber files for keep theirs: Austria, Germany,
Switzerland, Spain, Ireland, Japan and the United States the calendar year,
the United Kingdom 6 April, Australia 1 July, New Zealand and India 1 April,
South Africa 1 March. A **generic** book may choose its own start: the
presets `calendar` (1 January, the default), `uk` (6 April), `april`
(1 April), `july` (1 July) and `march` (1 March), or any `MM-DD` but
`02-29`. It may also choose any zone of the registry's calendars
(`kassiber_tax_countries::SUPPORTED_ZONES`; UTC by default), and an
Australian book the zone of its state. A tax year is named by the calendar
year of its first day and labelled `2024-25` when it does not start on
1 January.

The choice is stored only when it differs from the country's, under the
per-book setting `tax.calendar.profile.<id>` (no schema change, so existing
books, their requests and their stored rows are unchanged). A region switch
that the stored choice no longer fits drops it (`tax_calendar_reset`). A
stored choice the country no longer allows (a registry change, a
hand-edited row), or one that cannot be read, fails closed wherever the
calendar is computed with (journal processing, every reader above), but
the book's settings still open: `profiles settings`, `ui.profiles.settings`
and `profiles get` show it as stored with `calendar_invalid` (`code`,
`message`, `hint`, the stored `tax_year_start` and `timezone`) and
`calendar_is_default` false, and `profiles configure` /
`ui.profiles.update` with `tax_year_start` and `timezone` `default` resets
it and marks the journals stale. Any other change through `profiles set`
drops it, as a region switch does. A network partition export
(`networks split`, `ui.networks.partition_export`) copies the book's
calendar with it.
`kassiber_tax_countries::BookCalendar` is the one helper that says which
tax year an instant belongs to and where a year begins and ends: the tax
engine computes the yearly totals and `journal_tax_summary.year` with it
(a generic book's request names `tax_year_start` and `timezone` only when
they differ from the UTC calendar year), and the readers that cut years
themselves go through `kassiber_reports::tax_years::Cut`: the tax summary
and review figures, the desktop capital-gains view (`taxYear` with the
start, zone and `yearLabel`), the capital-gains CSV, the year handoff
(`tax_year`), the cross-check, the export ranges `this_tax_year` and
`last_tax_year`, the Overview's realized figure (tax-year to date,
`realizedTaxYearStart`, each entry by its instant, so an entry stored in
any UTC offset falls in its own year), and saved and filed report
snapshots (`period_start_year`/`period_end_year`, their classification
and gain summaries, and the filed-report impact checks that recompute
them, so a later change inside a filed tax year flags it and one outside
does not). A book on its country's calendar year keeps each reader's
established cut, so its outputs are unchanged. The summary PDF given a
`year` (`ui.reports.export_summary_pdf`, as both desktops send the Reports
page's year) covers that tax year with `BookCalendar::bounds` itself, for
every book: its first local midnight through the second before the next
year's, shown by its local first and last days and registered under that
tax year. A generic book on the UTC calendar year gets exactly the
1 January–31 December UTC range the desktops used to send; a calendar-year
book in a country's zone (Vienna, Berlin) gets that zone's calendar year,
as its Reports page counts it. The holding period is not
affected: a generic book still counts whole days.

Every **existing United Kingdom book** changes with nothing chosen. Its
engine already computed `journal_tax_summary.year` by the 6 April year,
while these readers cut the calendar year in London; they now follow the
engine's year. This is an intended alignment, and these outputs of a UK
book change: the tax summary's years, the review figures and the review's
tax-year list, the capital-gains CSV's `year` filter, the year handoff's
period and `tax_year` key ("2024" now means 2024-04-06 to 2025-04-05,
re-exported handoffs included), the cross-check year, the `this_tax_year`
and `last_tax_year` export ranges, the desktop gains view, the Overview's
realized figure (from 6 April in London instead of the UTC calendar year),
and the period a saved or filed report's summaries cover. A snapshot saved
before keeps its stored calendar-year summaries, so an impact check of it
compares those with its tax year's figures and reports the difference
(`review_required` for a filed one); a new export records the tax-year
figures. The same holds for a generic book that chose its own
start. Custody gap reviews still match the filed reports they may affect
by the calendar year of the gap's dates.

### Pool scopes

`global` pools each asset across every wallet of the book; `wallet` takes a
disposal's lots only from the wallet that disposes, and a move carries its
lots (or, under the moving average, its average cost) to the destination
([engine](tax-engine.md#countries-and-pool-scopes)). The engine computes the lot methods
(FIFO, LIFO, HIFO, LOFO) and the plain `MOVING_AVERAGE` per wallet, and
Germany's `MOVING_AVERAGE_FIFO_PERIOD` per wallet only; Austria's moving
average, the UK's share matching and Japan's averages have the global pool
only. `global_then_wallet` (United States, lot methods) is the global pool
through 2024 and the wallet pool from 2025-01-01, with the safe-harbor
allocation of the remaining basis to the wallets on that day
([the 2025 transition](tax-country-us.md#the-2025-transition)).

Generic books offer both pools for all five methods and default to `global`. An Austrian
per-wallet pool stays behind the
[plan-16 legal gate](../plan/16-cost-basis-pools-and-employment-compensation.md).

## Implementation boundary

Journal processing (`crates/journals`, with the pure custody computation in
`crates/custody`) composes imported observations, observer authority, and
authored custody evidence into canonical decisions, issues, lineage, and
finalized tax inputs. The CLI, daemon, and AI tools call this service rather
than assembling a second interpreter.

The [tax engine](tax-engine.md) (`tax-engine/core`) consumes only the
finalized tax projection. Both generic and Austrian books use it; Austrian
books select the engine's Austrian country. The journal crates send the
projection's rows as typed facts and render the engine's journal ledger. The
engine owns country defaults, normalization, the Austrian regime tracker, the
balance and quarantine gates, carry math, lot computation, and journal
composition, and reproduces the phase-3 adapter on RP2 exactly; RP2's results
survive only as frozen test fixtures. The engine owns the marker/quarantine
contract and the disposal categories; the report crate maps the categories
into report buckets. See [the Austrian handoff](../austrian-handoff.md).

Review plans, validation and apply build their journal state through the
same custody, fusion, engine and render steps as `journals process`, for
every tax country ([review builds](r4-journal-pipeline.md#review-builds-through-the-same-path)).

Under the global pool scope, engine calls pool each asset across the wallets
of a profile, so a same-asset move can carry basis between owned wallets.
Wallet identity is preserved through each entry's exchange label and
per-wallet balances. Per-wallet portfolio basis is then an allocation at the
asset's average residual basis, not a claim about which physical lots
remain in a wallet; under the wallet scope it is each wallet's own
([pool scopes](#pool-scopes)).

## Journal processing

Run:

```bash
kassiber journals process
```

Important behavior:

- both `generic` and `at` policies run through Kassiber's [tax engine](tax-engine.md), and journal entries record `"engine": "kassiber_tax"` in their calculation metadata
- Austrian books (`tax_country=at`) use the engine's Austrian country rules while Kassiber keeps the provenance, transfer-preparation, and current report-mapping layer
- cost basis is currently pooled per asset across all wallets in one set of
  books; narrower scopes fail closed unless that country policy explicitly
  advertises and implements them
- self-transfers between user-owned wallets become same-asset moves (`transfer_out`/`transfer_in` journal legs, and a `transfer_fee` entry for a fee) when Kassiber can prove the relationship; a shortfall the owner attested as network fees on a reviewed pair (a channel close the source row states without its fee) is the same `transfer_fee` as an observed fee ([custody components](custody-components.md#a-channel-close-to-your-own-wallet))
- explicit inbound `kind` values such as `income`, `interest`, `staking`, `mining`, `airdrop`, `hardfork`, `lending_interest`, and `routing_income` are promoted into earn-like receipts; valued `wages` preserve their source provenance but process as an ordinary `BUY` acquisition with the reviewed EUR value as basis, while wage-tax reporting remains outside Kassiber; [`customer_payment`](#customer-payments-and-refunds) is an acquisition too; unlabeled inbound rows stay conservative and process as `BUY`
- missing or ambiguous tax inputs quarantine instead of being silently guessed

After any transaction change, metadata change, exclusion change, transfer pair change, quarantine resolution, rate sync, or manual rate override, journals must be reprocessed before reports are trusted again.

Entry ids are stable across rebuilds. Unchanged entries and quantity postings
retain their `created_at`; changed entries rewrite their whole `occurred_at`
group so same-timestamp reads remain in id order. `processed_at` identifies every
rebuild, including a no-op, and advances by one microsecond if the clock has not
advanced. Explanation references expire on every rebuild, while list cursors
can survive one that leaves their rows unchanged. See the
[storage contract](r4-journal-pipeline.md#2-deterministic-entry-ids-and-changed-row-writes).

### Customer payments and refunds

A business that sells for bitcoin records what customers paid as
`customer_payment` and what it paid back as `refund`. Confirming a BTCPay
payment as income records `customer_payment`; confirming a refund payout
records `refund`.

- A customer payment is an acquisition at its value on receipt, in every
  country. The revenue is business income, not income from crypto. In Austria
  § 27b Abs 2 EStG covers only lending fees and coins earned by a technical
  process such as mining, so KZ 172 never contains a sale.
- An Austrian book with the moving average undoes a sale that is paid back in
  sats. A refund of at most the sats the payment brought, earlier refunds
  included, takes them out of the Neu pool at the value of the sale instead of
  the average. Revenue falls by that value and no gain arises, whatever the
  price did in between. If the pool holds less cost than that, because the
  coins already left with other sales at the average, the difference is a gain.
  Kassiber treats this as the owner's decision, not as settled law; the
  Austrian export names it for the tax adviser.
- Any other refund (more sats than came in, no known payment, another method
  or country) is a disposal at its value on the day it is paid, with its own
  gain or loss, and lowers the revenue by that value.
- The refund counts in its own year and never changes an earlier one.
- A refund names the payment it pays back. BTCPay does so through the invoice.
  For any other refund the owner chooses the payment (`refund_of`, an audited
  edit of the refund that can be undone). A refund without one still lowers the
  revenue; a
  refund of a payment that is not booked as a customer payment does not,
  because no revenue was recorded.
- `ui.reports.capital_gains` returns the year's `customers` (received,
  refunded, net), the Austrian export states both sums among its assumptions,
  and `reports commercial-subledger` lists every payment and refund.

Kassiber states revenue, not a business result: VAT, expenses and the E 1a
stay in the accounting system. The manual kind `income` keeps its meaning.
Opening a book turns the sales an earlier build stored as `income` into
`customer_payment` and asks for new journals once.

### Same-time order

Rows that share `occurred_at` are common: an exchange export holds many fills
in one second and a block holds many transactions. The lot engine keeps the
projection's order for them (FIFO and LIFO consume lots in it; HIFO and LOFO
fall back to it when unit costs tie), so the order must come from the data,
never from a random row id or from when a row was inserted. Custody
composition reads transactions in this source order
(`crates/store/src/transaction_order.rs`):

1. `occurred_at`;
2. a confirmed chain row's block height (`raw_json` `status.block_height`);
   Kassiber stores no position within a block, so rows of one block continue
   below;
3. the row's position in the file that imported it
   ([import runs](imports.md#import-runs-and-rolling-one-back));
4. the external id, then the accounting content (direction, asset, amounts,
   prices, kind and tax overrides) and the wallet label;
5. the row id.

A missing key sorts first. Rows still equal at step 5 are in one wallet with
the same time, amounts, prices, kind and overrides, so whichever the engine
takes first books the same amounts. The finalized tax projection keeps the
order: its rows sort by `occurred_at`, then their anchor transaction's place in
the source order, then the row id, which only orders the slices of one anchor.
The latest transaction rate, the fallback price reports use when no market
quote exists, is the last row of the latest time in the same order.

Every reader where same-time order reaches numbers follows the source order
(the Python backend read the same SQL, so books it wrote order the same way):

| Reader | Code | Effect |
| --- | --- | --- |
| Composition load | `journals/src/loader.rs` `TRANSACTIONS` | Interpreter and pairing order, the canonical row of identical duplicates, quarantine insertion order |
| Finalized projection | `custody/src/finalized_projection/composition.rs` | FIFO, LIFO and Austrian Alt lot order; HIFO/LOFO rank ties; which lot a same-time disposal consumes |
| Latest transaction rate | `loader.rs` `RATE_ROWS`, `reports/src/holdings.rs`, `summary_pdf.rs`, `exit_tax.rs` | Fallback prices in holdings, summaries and exit tax |
| Year-end fallback | `reports/src/year_handoff.rs` | Year-handoff valuation without a cached quote |
| Dashboard price | `workspace/src/overview.rs` | Desktop portfolio value without a cached quote |

The tax engine keeps the projection's order within a timestamp, and its
HIFO/LOFO heap breaks equal (13-place) unit costs by the row's place in that
order; moving-average methods do not depend on the order of same-time
acquisitions. Quantity arbitration (conflicting claims fail closed and outputs
sort by hash), the canonical quantity input and the same-time move order
(chain dependencies, then projection order) are order-independent. Two ties
remain: projection rows of one anchor sort by row id, which can only order two
direct payouts of one source at the same instant (they sort by payout id);
and reports, exports and desktop lists still order same-time journal entries
by `occurred_at, created_at, id`, as does the bounded custody-gap worklist's
cut on books above its input bound. Neither changes an amount; TODO "Order
the remaining same-time readers" tracks them.

Each reader has a Rust test that pins its same-time order (for example
`native_loader_orders_same_time_rows_by_source_position` in the journal
loader and `holdings_rate_is_the_last_same_time_row_in_source_order` in the
report crate). `crates/store/scripts/lot_order_mutations.json` (the `store-lot-order` suite
of `cargo run -p kassiber-mutation-check`) reverts each reader, writer,
migration step and stamp.

Calculation semantics version 8 introduced this order. The one-shot
`same-time-source-order-v1` migration requires version 8 of every processed
book, so journals built before it read as stale ("journal calculation
semantics changed") until the next rebuild; input markers, retained journals
and filed snapshots are unchanged until then.

## Loan collateral

For [BTC repayments with interest](../plan/12-collateralized-loans.md#payments-with-interest),
only the reviewed interest amount enters the ordinary BTC spending rules.
The network fee is handled separately. Borrowed principal remains neutral.
Kassiber makes no determination about deductibility.

Confirmed [collateral marks](../plan/12-collateralized-loans.md) preserve
the original basis and acquisition date. Reconciliation counts exact principal
in msat by book, asset and explicit loan link. A separately identified miner
fee is excluded from principal even when included in the outgoing amount.
An outstanding pledge by itself is allowed. A return without a matching link,
a return exceeding the earlier balance, invalid or excluded legs, or a nonzero
balance after a return raises `loan_return_unresolved` for strict reports.
The report blocker counts affected groups and links to the first invalid
entry in the first unresolved group, or its latest return for a shortfall.
Opening the entry leaves all loan marks and links unchanged.
Transaction list previews and CSV/XLSX exports remain available as drafts.
They disclose the hold and withhold cost basis and gain or loss.
Check the original marks and links and book
any further returns. Kassiber cannot infer the reason for a shortfall.

## Transfers

Cross-wallet self-transfers are auto-detected when both legs share the same
typed physical `(chain, network, txid, asset identity)` and principal. A
64-hex provider/order id is not a txid merely because it has the same shape;
the transaction graph or an explicit txid-named import field must establish
that type. Deterministic booked moves are kept out of review. A custodial
platform's movement row (any platform the amount-and-time rule knows; never a
trade or an off-chain row) that names the txid of owned
wallets' receipts, for exactly their owned outputs (also split across
several wallets), a deposit to one of them credited with everything an owned
wallet's send moved out of the book, and a BTCPay Bark on-chain send
(`send-onchain`, `offboard`, `onchain-send`) for exactly its one owned
output, book the same way with the `exchange_txid_exact` or
`bark_txid_exact` evidence ([exchange withdrawals](custody-resolution.md#exchange-withdrawals-that-name-their-txid),
[deposits](custody-resolution.md#exchange-deposits)).
A platform row that names no txid books as a transfer only when exactly one
candidate matches it within 2 hours before to 72 hours after (the whole UTC
day for a row known only to the day), and no candidate fits another platform
row (`exchange_amount_time_unique`). A candidate is one owned observed row of
exactly its amount; for a fee-inclusive withdrawal also one short of it by
at most the lower of 1 % of it and 100,000 sat, the difference booking as
its fee; for a withdrawal also one transaction's receipts in two or more
owned wallets adding up to it exactly, which book together (dismissing any
one leg removes the whole candidate). Several
candidates hold the row as `exchange_transfer_ambiguous`, and each candidate
as a dependent hold, until the owner picks one, and none leaves the presumed
disposal ([exchange movements without a txid](custody-resolution.md#exchange-movements-without-a-txid)).
Either rule refuses a counterpart whose outputs contradict the address the
platform row names. Without a txid the row then stays a presumed disposal;
with one it keeps the report-blocking authority-conflict hold, unless a
foreign output of that transaction pays the named address exactly the
row's amount, which makes it a plain presumed disposal.
Without an observed counterpart, a platform row also books as a transfer
with the `exchange_recorded_counterpart` evidence when its counterpart is
a record of the owner's (2026-12-01): an own wallet's file-imported row that
names a valid txid, or another platform wallet's movement row. Both name the
same txid and the exact principal, or the platform row names none and that
record is its only exact amount-and-time candidate, as above; several hold
the row, and a file row without a txid never counts
([recorded counterparts](custody-resolution.md#recorded-counterparts)).
A Coinbase deposit or withdrawal an earlier build stored though Coinbase had
not completed it, or as a send with its network fee inside its amount, is
held as `coinbase_movement_repair_required`: a re-sync that reads it
completed clears a status hold (unless a custody review anchors the row),
and only the owner's exclusion clears a gross-fee hold or a movement
Coinbase never completed ([Coinbase](../exchanges/coinbase.md#custody-scope)).
A platform's Lightning payout or deposit and one of the owner's Lightning
wallet rows (LND, Core Lightning, Phoenix, NWC, BTCPay Lightning ledger,
Bark), or two of the owner's Lightning wallets on one known network,
naming the same settled payment hash book as a transfer at carrying
value when the recipient's principal equals the payer's exactly, the
hash names no other row, and at least one side's hash comes from one of
Kassiber's own adapters rather than a generic file (`exchange_lightning_hash`); the payer's fee stays
the payer's fee, a hash naming more rows holds them, and a principal that
differs leaves the presumed disposal ([exchange Lightning payments](custody-resolution.md#exchange-lightning-payments)).
When the ownership graph proves a move but the journal declines to guess a
destination or split, `transfers suggest` surfaces an `ownership_graph` card
in the transfer tab instead of leaving the proof quarantine-only. It is exact
only when canonical scope and whole-row amounts close; source ambiguity and
amount-only destination reuse remain strong/manual.

### Self-transfer derivation

Same-`txid` matching alone misses the cases users hit — a destination wallet
that wasn't synced for the period (no inbound row), CSV imports whose `txid`
columns don't line up, and one spend fanning out to several owned wallets.
Kassiber closes these with a shared ownership pipeline during
`journals process`; its passes **supplement** same-`txid` matching and never overrule
a manual pair. A derived move carries its basis across with no disposal, and is
tagged `ownership_derived` in the transfer audit (its journal entry reads
"proven by address ownership").

1. **Address-ownership deriver** (valued on-chain graph). For an on-chain
   outbound whose full `vin`/`vout` are stored in `raw_json`, each output's script is
   classified against the profile-wide ownership index, restricted to the source
   wallet's `(chain, network)`. An output paying an address owned by another of
   your wallets is a self-transfer leg — proven from the graph, no heuristic. It
   reuses a recorded destination row on a shared `txid`, synthesizes the inbound
   leg for a true sync gap, and decomposes a 1→N fan-out. Anything it cannot
   prove safely (mixed-owner inputs, ambiguous N:M routing, a stale-RBF amount
   mismatch, an output owned by two wallets) is **left on its existing path and
   flagged for review** — never mis-booked. Bitcoin rows usually provide the
   whole graph. Liquid sync persists and merges only the non-secret input/output
   values each connected wallet can locally unblind; unknown/conflicting
   confidential value blocks the component instead of being guessed. Opening
   a book never rewrites a Liquid graph its observer committed to. Earlier
   versions added `asset`/`asset_id` to those graphs on every open, which
   revoked their authority and booked owned Liquid moves as disposals; such
   rows are restored on open when the committed hash proves the original,
   and the book's journals are marked for reprocessing.

2. **Multi-source consolidation deriver.** A conservative N→1 Bitcoin
   consolidation is decomposed when every input is owned, the graph has exactly
   one owned destination and no external output, and amounts conserve exactly.
   The network fee is assigned once rather than copied from every source row.

3. **Recorded fan-out decomposer** (chain-agnostic fallback). When a 1→N
   self-transfer's legs were *all* synced but no readable valued graph exists —
   for example an older Liquid record or a graphless CSV import — the rows
   themselves are enough only when they share a canonical physical
   `(chain, network, txid, consensus asset identity)` across two or more of your wallets and the
   amounts conserve (`out.amount == Σ in.amount`). Provider/import labels are
   never transaction identity. A single outbound fanning to ≥2 recorded
   destinations is decomposed into per-leg moves. Multi-source consolidations
   and any group whose amounts don't fully conserve (a destination wasn't
   synced) are left to the `owned_fanout_unresolved` quarantine. The custody
   interpreter applies that hold to the whole group before arbitration, so no
   leg books as a disposal or a fresh acquisition. A clean one-outbound,
   one-inbound transfer is never held this way; its unmatched remainder stays a
   presumed external disposal.

**Scope.** Graph-based ownership derivation covers Bitcoin and sufficiently
valued local Liquid evidence. A Liquid leg that remains confidential or has
conflicting asset/value observations stays on the review path. BTC↔L-BTC pegs,
Boltz swaps, and submarine swaps are still Bitcoin movements for accounting,
but the ledger keeps `BTC` and `LBTC` separate for rail visibility; pair those
with `transfers pair` or an atomic custody component.
For multi-leg wallet migrations, consolidations, or missing historical wallets,
use the atomic [custody-component workflow](custody-components.md) instead of
forcing independent pairs.

Every carrying-value pair is also checked at the write boundary and again when
journals are rebuilt. If both legs have known Bitcoin network domains, they must
agree: mainnet, testnet3, testnet4, signet, and regtest basis can never be carried into one
another. This physical guard is country-neutral and also protects historical or
legacy pair rows created before the current command validation.

The pipeline is only as complete as the ownership index and recorded rows.
Kassiber keeps prior descriptor, xpub script-type, and address-list ownership
material privately inside the encrypted wallet config when a wallet migrates,
so old receive/change scripts continue to resolve. The default derivation depth
is 500 per branch and follows observed inventory floors. A wallet with deeper
history can raise it (hard cap: 20,000):

```bash
kassiber wallets update --wallet treasury \
  --config '{"ownership_scan_to_index":1000}'
```

Higher values make journal/graph index construction more expensive. Derived
scripts are a pure function of the descriptor and the depth, so a process
keeps each wallet's batch (public scripts and addresses only) for later
builds, review cases and plans, and drops it when the book closes. Truly
unknown address-list change or a script beyond the configured ceiling remains a
known review edge; Kassiber does not classify an unexplained residual as change
from amount alone because that would hide legitimate partial payments.

**Caveat — unique wallet labels.** Reports key holdings by wallet *label*. Two
wallets in one profile sharing a label merge their balances, and a derived move
routed by label can be attributed to the wrong one (totals stay correct).
`journals process` surfaces a `duplicate_wallet_label` warning; rename them.

Reports do not auto-detect or auto-pair reviewed Bitcoin swaps or other
cross-asset swaps. If you have BTC ↔ LBTC peg-ins / peg-outs, Boltz swaps, or
submarine swaps where both legs are yours, pair those legs before trusting
`journals process` and downstream reports. Swap rails can also route ordinary
payments or receipts; leave those one-sided or counterparty-owned flows unpaired
so they keep their normal payment/receipt treatment.

`transfers suggest` marks evidence exact only behind explicit gates: a
source-qualified canonical Lightning hash with compatible whole-row semantics;
a unique provider key with canonical route txids and explicit full-row integer
msat principals; or a witness-proven unique HTLC funding outpoint with amount
coverage. Provider send/receive msat amounts accept nonnegative JSON integers
or strings of ASCII decimal digits with optional surrounding whitespace.
Booleans, fractional numbers, signs, separators, superscripts and other
non-ASCII digits do not establish amount evidence. Malformed values supply no
principal claim and never abort matching or establish exactness.
Everything else stays strong/manual, except same-asset legs already
observed inside two *different* on-chain transactions: one movement between two
of your wallets is one physical transaction, so distinct txids are never paired
from time/amount proximity (use `transfers pair` if a multi-hop route really
links them). Legs sharing a txid, and legs whose transaction is unknown, stay
heuristic/manual candidates. A blocked ownership proof
(`method=ownership_graph`) is always manual-confirm-only. Ownership-graph cards carry
only wallet ids/labels, transaction ids, amounts, and stable reason codes. They
are manual-confirm-only: rules and bulk-pair operations never apply them.
Boltz v2 cooperative Taproot key-path spends are intentionally not identifiable
from chain data alone; without metadata they remain heuristic/manual candidates.
Review blocking should stay scoped to swap-shaped unresolved flows, not ordinary
unpaired outbounds that are real payments or disposals.

When that signal is missing, you can pair them manually:

```bash
kassiber transfers pair \
  --tx-out <OUT_TRANSACTION_ID> \
  --tx-in <IN_TRANSACTION_ID> \
  --kind manual \
  --policy carrying-value

kassiber transfers list
kassiber transfers unpair --pair-id <PAIR_ID>
```

Current rules:

- same-asset manual pairs support `--policy carrying-value`, including
  same-wallet failed-swap refunds where the send and refund have different
  transaction ids
- a reviewed same-asset link can reuse one side across multiple active pairs:
  one outbound can be manually linked to several owned inbound legs, and several
  outbound legs can be manually linked to one owned inbound leg. Kassiber books
  those reused-leg links as one grouped carrying-value movement so the total
  source quantity, destination quantity, and fee are counted once.
- reviewed `coinjoin` / `whirlpool` pairs are same-asset carrying-value links
  for manually accepted ownership hops when descriptor history is incomplete;
  they preserve basis but do not prove the full privacy graph or counterparty set
- same-asset `--policy taxable` is rejected; leave those legs unpaired if you want normal SELL + BUY treatment
- cross-asset and layer-transition pairs stay one-to-one: a transaction leg
  cannot belong to multiple active BTC↔LBTC / Lightning swap links until
  explicit multi-leg swap accounting exists
- cross-asset pairs are always stored for audit
- cross-asset `--policy carrying-value` is supported for BTC ↔ LBTC rail changes on every profile, because both assets represent the same Bitcoin exposure; Austrian books (`tax_country=at`) additionally use the engine's Austrian multi-asset hook for reviewed carrying-value swaps
- generic books default BTC ↔ LBTC suggestions, omitted-policy manual pairs, and omitted-policy asset-specific auto-pair rules to `carrying-value` while `bitcoin_rail_carrying_value` is enabled (default); turn it off with `profiles set --no-bitcoin-rail-carrying-value` when an adviser wants taxable-by-default rail changes
- explicit per-pair policy still wins: `--policy taxable` keeps SELL + BUY treatment, and `--policy carrying-value` remains available for BTC ↔ LBTC rail changes
- cross-asset `--policy taxable` keeps the normal SELL + BUY treatment
- non-Austrian books still reject `--policy carrying-value` for other cross-asset swaps
- cross-asset swaps are never auto-paired from time / amount heuristics during report generation; use `transfers pair` when those links matter for tax treatment
- swap-routed payments or receipts should stay unpaired unless both legs are known owned-wallet legs of the same user

Manual pairs override auto-detection. `transfers suggest` still suppresses
transactions that already have an active reviewed link. Use
`transfers components plan --action create` for 1:N, N:1, N:M, multi-hop
migrations, or missing intermediate wallets. Model a missing owned hop with an
`untracked_wallet`, author explicit allocations for genuine N:M, and activate
the complete component atomically after anchor coverage and conservation pass.

## Quarantines

Inspect quarantined transactions:

```bash
kassiber journals quarantined
kassiber journals quarantine show --transaction <TRANSACTION_ID>
kassiber journals quarantine explain --transaction <TRANSACTION_ID>
```

`explain` adds the causal chain: the row's msat effect left out of its wallet's
book balance, its pair and components, unresolved msat and any component
compile failure, the rows waiting on it, and the review steps that would
resolve it ([explaining one quarantined row](custody-resolution.md#explaining-one-quarantined-row)).

Typed resolution paths:

```bash
kassiber journals quarantine resolve price-override \
  --transaction <TRANSACTION_ID> --fiat-rate 50000

kassiber journals quarantine resolve exclude \
  --transaction <TRANSACTION_ID>

kassiber journals quarantine clear \
  --transaction <TRANSACTION_ID>
```

A price override, from the CLI or a review plan's `price_override`, is in
the book's currency and is stored as exact with that currency, whatever
currency an unpriced row was imported with. A review plan can also replace
an existing quote with the actual amount paid on a transaction outside
quarantine. The quarantine requirement for exclusions remains in force.

A typed price applies to the amount sold, without the network fee, in the CLI,
a review plan and the transaction editor. Enter the rate or the proceeds;
Kassiber derives the other one. For a debit of 0.0101 BTC that includes a
0.0001 BTC fee, proceeds of EUR 650 mean 0.0100 BTC at EUR 65,000. The fee
still leaves the holdings with its cost basis. If the wallet does not say how
much of the debit was fee, the whole debit counts as sold. If a debit only
paid a fee, the price applies to that fee. Prices saved earlier stay as they
are: for a sale whose proceeds you typed before this rule, type them again.

Each row explains itself: `category`, `blocks_reports`, the `root` for rows
that only follow from another transaction, `evidence` and the next `actions`
(see [why a transaction is quarantined](custody-resolution.md#why-a-transaction-is-quarantined)).

Quarantine causes typically include:

- missing spot price
- `price_currency_mismatch` — the row's stored price is in another currency
  than the book's. A book's currency can change after its rows were priced
  (`profiles set --fiat-currency`, or a country that requires its own
  currency, such as `at`); stored prices keep the currency they were stored
  in and are never read as the new one. The row is held like a conflicting
  spend: a move with a held leg is not a move, and later disposals of the
  asset wait behind it (`basis_provenance_incomplete`). Its detail names
  `price_currency` and `book_currency`. A price override in the book's
  currency releases it; Kassiber does not convert prices. Rows without a
  price or without a recorded currency are unaffected. The transaction-price
  fallbacks for holdings values, balance history, the year handoff's closing
  rate and the summary PDF's flows read such a price as no price. The
  `profiles set` (and desktop) update that changes the currency answers with
  `price_currency_holds`: the reason, the new `book_currency`, how many
  `transactions` the next run holds, and their count `by_currency`.
- missing cost basis
- insufficient lots
- ambiguous or unsupported tax semantics
- `owned_fanout_unresolved` — one canonical `(chain, network, txid, asset)`
  moves coins between owned wallets with more than one leg on either side
  (fan-out, consolidation, N:M), and no derivation pass or reviewed component
  resolved every positive leg (e.g. a destination wasn't synced, or several
  sources lack a readable graph). Every leg of the group is held. When a leg
  carries a readable graph, the address-ownership deriver remains the authority
  and flags what it cannot prove; the group is then held only when some legs
  were resolved and others were not, so an unsupported same-`txid` receipt
  cannot hold a graph-proven external payment.
- `bisq_trade_review_required` — the [Bisq](../exchanges/bisq.md) import held a trade it
  cannot shape (mediated, arbitrated, or inconsistent with the wallet's
  observations). Every live
  transaction its exports name is held until a custody review covers it or it
  is excluded, so a security deposit never books as a disposal.
- `unscoped_transfer_review` — outbound and inbound rows in different own
  wallets share a non-blank import/provider id but have no canonical Bitcoin
  `(chain, network, txid)` scope, and no pair or component covers them. Import
  labels alone cannot carry basis, so the rows are held instead of booking a
  disposal plus a fresh acquisition; connect the missing wallet evidence or
  pair/resolve the custody component explicitly.
- `ownership_transfer_*` — the address-ownership deriver proved a self-transfer
  but could not split it safely; review and pair manually, sync the destination,
  or review the consolidation:
  - `_destination_ambiguous` — a recorded inbound could be this leg or an
    unrelated same-value receipt (no shared `txid`)
  - `_source_ambiguous` — more than one wallet funded the spend (the per-wallet
    fee is unreliable)
  - `_amount_mismatch` — the parsed graph and the recorded amount disagree
    (stale RBF / re-org `raw_json`)
  - `_ambiguous_output` — an output is owned by two different wallets
  - `_destination_missing_ref` — the destination wallet has no account ref
- `pending_onchain_confirmation` — a chain sync payload explicitly reports the
  transaction as mempool/unconfirmed. It is held out of tax booking, and out of
  verified custody movements, until a synced leg proves confirmation; graphless
  CSV/provider rows are unaffected. The other endpoint of a candidate movement
  recorded under a different transaction (for example the funding leg of an
  HTLC route whose claim is pending) is held as
  `transfer_pair_dependency_blocked` rather than booked as a disposal.
  Esplora and Electrum payloads currently carry this explicit boolean. Bitcoin
  Core RPC wallet rows do not yet stamp it, so Core mempool activity remains on
  the prior journal path because Kassiber cannot distinguish those rows from
  graphless imports using `confirmed_at` alone.
  When these pending rows are the only holds and booked prices and custody
  are resolved, the overview shows booked cost basis and gains excluding
  pending amounts and fees. A fresh journal is required. The observed balance
  may already reflect those payments. Report checks still use all holds.
- `conflicting_spend` — transactions share a prevout and current chain
  evidence has not settled which one won: none of them is confirmed, two or
  more claim to be (contradictory chain data, including an imported claim),
  or the winner or a loser lacks the current observation described below. Every
  such txid is held from tax booking and cannot become a verified custody
  movement. Sync and verify which txid won; this is not a normal
  carrying-value pairing or bulk-pair action.
- A transaction that a confirmed conflicting spend replaced (an RBF fee bump
  or a double spend that confirmed) is not a quarantine. Each journal run
  derives it from the stored chain facts, only on current chain-observer
  evidence: both rows are chain observations whose graph and quantities still
  match what the observer recorded, both of their observed graphs spend the
  shared prevout, the winner is the only confirmed spend of it and its latest
  observations agree it is confirmed at a positive block height (the Electrum
  observers record a confirmation only for a positive history height), and the
  replaced transaction's latest observations agree it is unconfirmed. Imported
  rows, a bare `confirmed_at`, a confirmation without a height, and latest
  observations that disagree at the same timestamp settle nothing and stay
  `conflicting_spend`. A replaced row stays in the transaction list as
  observed, is kept out of tax booking and custody movements like a hold,
  needs no price, and blocks no report. Nothing is stored, so a reorg that
  leaves the winner unconfirmed makes the next run hold the whole group as
  `conflicting_spend` again. A transfer pair that names the replaced row is
  held as `transfer_pair_dependency_blocked`; pair the confirmed txid instead.
  Journals that an older build processed keep its `conflicting_spend`
  quarantine for such a row (it fails closed: the row stays held and no
  figures change). The automatic refresh after a sync skips the rebuild while
  inputs are unchanged, so the quarantine clears on the next input change or
  on an explicit rebuild: `kassiber journals process` (`ui.journals.process`
  in the desktop).
- Pending and conflicting holds (and the dependency holds they cause) are
  transient: they keep rows out of booking and custody moves, but they are not
  persisted as custody quantity issues, so they neither freeze later basis nor
  block report generation. Report readiness still lists them.
  Conflict detection requires stored input outpoints. Graphless CSV/provider
  rows without `vin`/prevout evidence cannot be recognized as stale RBF or
  double-spend siblings; verify or resync them from a chain-backed wallet before
  treating competing histories as settled.

The full-report XLSX `Verify!B2` banner caches the verdict of the same cached
Control and Disposals checks written to the workbook. A cached failing check
therefore displays a mismatch even in viewers that do not recalculate formulas;
the live formula remains available for later spreadsheet edits.

Exit-tax previews and PDF/XLSX estimates report the book's selected accounting
method. They reconstruct global inventory and wallet quantities from journal
entries before the next civil midnight (exclusive): Europe/Vienna for Austrian
books, UTC for generic books. This includes fractional seconds and compares
exact instants even for legacy offset timestamps. Internal transfers move wallet context without
changing global inventory; income recognition is not counted twice.
Dashboard wallet tax-free hints retain the journal's transfer-regime flows,
but are cleared per asset when the shared consumed-lot inventory has no
Altbestand left, including when another wallet's sale consumed those lots.
They do not identify physical tax lots within a globally pooled book.
FMV chooses the closest cached or transaction quote strictly before that same
cutoff. Either source must be at most 24 hours old relative to the cutoff;
exactly 24 hours is allowed. At equal instants the cache wins, retaining manual
priority over provider rows. This is the current owner-selected policy, open to
owner revision. Older, future or undated quotes cannot fill a valuation.
The source and actual quote timestamp, rendered in UTC with a `Z` suffix,
are shown in the PDF, XLSX and desktop FMV card. Missing FMV sets incomplete readiness
(`status.missingFmvAssets`): the desktop shows a top banner above Export,
affected values remain null, and PDF/XLSX handoffs are labelled incomplete
drafts. Preview and export remain available for review; missing prices prevent
a complete estimate. Wallet-context assets use the same lookup,
and the XLSX assumptions sheet discloses quarantines and incomplete estimates.
Missing FMV for any held asset, including a wallet-only rail without an
acquisition bucket, keeps market-value, gain and estimated-tax totals null;
known quantities and basis remain available for review.
Exit-tax exports remain valuation drafts outside the ordinary realized-report
snapshot system; see [saved and filed report impact](custody-components.md#saved-and-filed-report-impact).
PDF/XLSX drafts stamp the journal input version alongside the FMV quotes for
manual comparison after changes; this does not register a saved/filed snapshot.

### Exit-tax departure day and timezone

Austrian books use the Europe/Vienna civil departure day, including DST,
consistent with the Alt/Neu cutoff and realized capital-gains tax year.
Generic books use the UTC day. A date-only departure names that civil day;
a departure supplied with a time and offset is converted to the jurisdiction's
civil day first. The exclusive cutoff is the next midnight in that timezone,
converted to UTC for inventory, cached quotes and transaction quotes together.
Timed departures require an explicit offset (`Z` or, for example, `+01:00`).
A date-time without an offset is rejected with a typed `validation` error;
use a date alone to name a civil day without specifying an instant.
PDF and XLSX drafts stamp `departureTimezone` as well as the departure date.
Managed desktop and AI export filenames use that resolved civil date
(`YYYY-MM-DD`), so timed inputs cannot put offset punctuation in filenames.
The desktop takes its default departure date from the core and displays that
timezone. The calendar's today outline uses the core's default civil day,
including after a different departure date is selected.
This replaces the earlier open timezone question with the owner's decision.

For departure 2024-12-31, a receipt at 2025-01-01 00:30 Europe/Vienna
(2024-12-31 23:30Z) is excluded from an Austrian book. In summer,
2024-04-01 00:30 Europe/Vienna (2024-03-31 22:30Z) is likewise excluded
from departure 2024-03-31. The FMV age limit remains 24 elapsed hours;
it does not expand to cover a 25-hour autumn departure day.

### Exit-tax what-if price

The preview (`reports exit-tax --assumed-btc-price`,
`ui.reports.exit_tax_preview` and its AI/MCP tool `assumed_btc_price`) takes an
optional what-if price for one BTC in the book's currency: a positive amount in
plain notation with at most two decimals (a string; the daemon also takes an
integer). Every BTC and Liquid BTC holding is then valued at it instead of a
market quote. The inventory, cost basis, Alt/Neu split, rate and every other
rule stay the core's; other crypto assets keep their market quotes. The answer
says it is a what-if: a top-level `assumedBtcPrice`, `fmvSource` rows with
source `assumed` and no `asOf`, and the EXIT-012 assumption line. Without the
argument the preview and its shape are unchanged.

The price is a planning figure only. The PDF and XLSX handoffs always rest on
market quotes: their models ignore the argument, and
`ui.reports.export_exit_tax_pdf`/`_xlsx` refuse it with a `validation` error.
CSV output (`--format csv`, the bare lots table, which could not say its
values are assumed) refuses it too, so a file for the Steuerberater never
carries an assumed price.

## Rates and tax input quality

CSV exports stage ordinary files in the destination directory, preserve file
modes, flush and fsync before replacement, and fsync the directory where
supported. Symlinks are written through. Devices and pipes are written directly;
report exports to these non-regular targets succeed and explicitly report that
saved-artifact registration was skipped. No saved report snapshot is created.
Hard-linked files and existing writable files whose directory cannot hold a
staged sibling are written in place. These compatibility paths are not atomic:
an interrupted write can leave partial output, as with `open("w")`.
Storage exhaustion (`ENOSPC` or `EDQUOT`) during staging raises without opening
the existing destination for writing, so the previous complete report survives.
CSV storage failures return `export_write_failed` with only the requested
destination and OS error number, including staging failures and when the target
becomes a directory during writing; random staging filenames are not exposed.

If transactions do not already include usable fiat pricing, Kassiber first tries to fill them from the local rates cache during journal processing. When a transaction has a known `confirmed_at` timestamp, Kassiber prices from that confirmation time; otherwise it falls back to `occurred_at`. `LBTC` / `L-BTC` transactions use the BTC fiat rate because Liquid Bitcoin is pegged one-to-one with BTC.

A swap between Bitcoin and another crypto asset (an active transaction pair
whose legs hold different assets) is one trade, so once the rates cache
prices its Bitcoin leg, the same pass gives the other, unpriced leg that
value: rate = value / quantity, the Bitcoin leg's source kind, provider,
pair, timestamp and quality, and `pricing_method` `swap_counter_leg`.
Repricing that rate pair clears both legs. The counter-leg price is derived,
not stored as a fact: every pass clears it and prices again only from the
pairs that exist then. Unpairing or re-pairing the swap, excluding its
Bitcoin leg, or pricing that leg by hand leaves the other leg unpriced and
back in review (or valued from its new pair), never at a stale value. A swap with no Bitcoin leg, or
whose Bitcoin leg has no cached rate or another currency, stays unpriced and
held in review. A Bitcoin row, such as one leg of a transfer between own
wallets, is never priced from its pair. Kassiber never prices another asset
from a rate of its own
([plan 24](../plan/24-crypto-assets.md)).

All price write paths use shared finite decimal validation, including overrides,
history reverts, manual/cached rates, BTCPay, imports, documents and source-of-funds sources. Values must
fit finite numeric output, use exponents between -308 and 308, and have zero or
magnitude at least 1e-13 and below 1e19. The upper bound reserves the engine's
13 decimal places within its 32-digit precision; numeric mirrors must also stay
below that limit after float conversion. The lower bound prevents the engine
from comparing a positive price as zero.
Negative zero normalizes to zero. Derived totals (`rate * amount`) and unit
rates (`value / amount`) obey the same limits at write time. Invalid stored
transaction pricing is quarantined as `invalid_transaction_price`, with the
transaction and cause, while the rest of the rebuild completes. An unusable
cached valuation stores no derived price and receives the same quarantine.
These holds block dependent basis through the existing exposure-pool barriers.
Raw transaction exports leave invalid prices blank. Invalid legacy payouts remain listable and deletable;
correct the source price or delete and recreate the invalid review before
rebuilding journals. Split payout allocations quarantine their whole source as
`split_payout_requires_review` until reviewed, without pricing a residual or
aborting other transactions. Legacy payout migration records a blocking migration issue
when its stored price is invalid.

Pricing now carries provenance alongside the legacy numeric fields: source kind,
provider, pair, source timestamp, fetched timestamp, granularity, method, and
quality. Imported source prices can outrank cache-derived FMV.

Daily or otherwise coarse provider fallback is **accepted by default**: the event
is booked at the coarse spot price (and flagged non-blockingly in the UI), so it
flows into the capital-gains / E1kv numbers without manual intervention. The
coarse provenance is kept on the transaction for audit context. Coarse pricing is
only held back with `pricing_review_required` when a book opts into strict review:

```bash
# require manual review of coarse-priced events for this book (default: accept)
kassiber profiles set --profile main --require-coarse-review
# return to accepting coarse prices
kassiber profiles set --profile main --no-require-coarse-review
```

Useful commands:

```bash
kassiber rates pairs
kassiber rates sync --pair BTC-USD --days 30
kassiber rates set BTC-EUR 2026-01-01T00:00:00Z 95000
kassiber rates set BTC-EUR 2026-01-01T12:34:00Z 95000 --granularity exact
kassiber rates latest BTC-EUR
```

Reports still use stored transaction and journal pricing rather than querying the rates cache live.

## Austrian notes

Current Austrian status:

- Austrian books process through the tax engine's Austrian country on the same `KassiberTaxEngine` path as generic books
- Kassiber keeps provenance capture, transfer preparation, the reviewed swap pairs, and current disposal-category / Kennzahl mapping; the engine normalizes the rows and writes the swap markers
- BTC ↔ LBTC `--policy carrying-value` pairs are supported on every profile; Austrian cross-asset carrying-value pairs feed the engine's Austrian multi-asset carry path
- Austrian E 1kv export is available through `reports austrian-e1kv`,
  `reports export-austrian-e1kv-pdf`, `reports export-austrian-e1kv-xlsx`,
  and `reports export-austrian-e1kv-csv`; `reports austrian-tax-summary` and
  `reports export-austrian` are friendlier aliases for the same annual Austrian
  handoff, including outside-E-1kv rows such as KZ 801 when present
- The new rules took effect on 1 March 2022, but a taxpayer could opt to
  apply them to income and realisations from January and February 2022 as
  well (§ 124b Z 384 lit. c EStG). Kassiber assumes that option, as Blockpit
  does, so the E 1kv's crypto Kennzahlen 172, 174 and 176 and their 27.5 %
  rate cover all of 2022 and later, Vienna time
  (`calendar::before_crypto_kennzahlen` in `kassiber-reports`). The E 1kv
  report (assumption `AT-2022-OPTION`) and the indicative tax for 2022 say
  so. A classified row dated before 2022 is stated in no field by Reports,
  the Kennzahl summary, the exports and the year handoff; KZ 801 is
  unaffected. Audit packages and the swap review show the journal's stored
  field as it is. The E 1kv export refuses a year before 2022, and the
  indicative tax is `not_applicable` there. Kassiber does not restate those
  rows under the old rules (the tax engine owns the classification); a
  Steuerberater does
- The exit tax keeps 1 March 2022: a departure before it has no rate,
  estimate or KZ 174/176, because assuming the option there would create a
  tax the old rules did not have
- Austrian output should remain review-gated; Kassiber is not tax advice

The E 1kv export is annual and review-oriented:

```bash
kassiber --machine reports austrian-e1kv --year 2024
kassiber --machine reports austrian-tax-summary --year 2024
kassiber --format csv --output e1kv-2024.csv reports austrian-e1kv --year 2024
kassiber reports export-austrian-e1kv-pdf --year 2024 --file e1kv-2024.pdf
kassiber reports export-austrian --year 2024 --file austria-2024.pdf
kassiber reports export-austrian-e1kv-xlsx --year 2024 --file e1kv-2024.xlsx
kassiber reports export-austrian-e1kv-csv --year 2024 --dir e1kv-2024-csv
```

Kassiber currently maps crypto rows to the ausländisch / self-custody
Kennzahlen 172, 174, and 176. Domestic-provider and withheld-KESt rows such as
171, 173, or 175 need structured provider metadata before Kassiber can populate
them. The structured JSON report includes active Steuerbericht-style handoff sections
across 1.x-4.x so unsupported areas such as margin/derivatives, gifts, lost coins,
commercial mining, and minting are visible as zero-value placeholders instead
of disappearing from the handoff. The PDF, XLSX and CSV exports render one
document in the [shared report design](report-design.md#austrian-sections), in
German: the Kennzahl page with its section index, disposals and income with a
`section` column, the year's movements, a landscape transaction appendix,
explanations and FAQ. The workbook and the CSV bundle also list the holdings on
the day of the export. The PDF covers the tax year alone; add
`--include-snapshot` if it should show today's holdings too. The workbook has one sheet per table; the CSV bundle has one machine-format
file per table plus `summary.csv` and `manifest.json`.

See [../plan/06-austrian-tax-engine.md](../plan/06-austrian-tax-engine.md) for the broader design and remaining Austrian backlog, plus [../austrian-handoff.md](../austrian-handoff.md) for the current marker / carry-basis contract.
