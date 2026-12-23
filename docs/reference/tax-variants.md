# Planning sales and comparing tax policies

Two separate tools read the processed journals and change nothing.
**Plan a sale** estimates what a future sale would cost in tax. Open it from
the optional Overview widget, under **Extras** or in search. **Reports → Tax Optimisation** compares accounting rules over the past.

## Planning a sale

The page is laid out like a wallet's: a card with the figure and one bar, then
the sales behind it. The bar is everything the book could sell; in Austria its
tax-free part, the Altbestand, comes first, and the page opens on selling that
part. Drag the marker, or type over the amount or the price beside the figure,
which is what remains after tax, or the gain where Kassiber has no estimate.
Typing more than there is selects everything. **What to sell** lists the sales,
largest first; a row opens its wallet. The **Plan a sale** widget shows how much
sells tax-free. It is off until you add it on Overview (**Add widget**), and it
starts no calculation.

Kassiber raises the amount from all wallets together (`best`). In Austria it
compares the orders in which Altbestand and the Neubestand of each asset can go,
since Neubestand that sells at a loss can save tax, and keeps the way with the
least tax and the fewest sales. Each sale draws on one of the two, so that its
designation can be booked as shown.
Elsewhere it empties the largest wallets first. The page says so when the same
sale would cost more tax a year later, for example because this year's losses
would no longer count. `options` lists each single wallet that holds enough,
cheapest first.

Each answer is a separate run of the filing engine over the finalized rows plus
the hypothetical sales, under the book's saved policy. The sale must follow the
last booked transaction, so no booked result changes. Nothing is stored, and
network or exchange fees are not included.

- **Tax** is available for Austrian books in EUR. It is the difference between
  the year's indicative tax with and without the sale: the reported E 1kv
  base at 27.5 %, never below zero. Earlier losses in the same year reduce it,
  as in **Reports**. Where part of the year falls under the progressive rate
  (KZ 801), no figure is given. Other countries show the gain and holding
  period without a tax figure.
- **Altbestand or Neubestand, if you choose it** repeats the sale with the
  other holdings of the same wallet designated for it, when they cover the
  whole amount. This is the reviewed `alt`/`neu` regime on a transaction. After
  the real sale is booked, set the same choice there, or the book's disposal
  order applies. Confirm the designation under § 3 KryptowährungsVO first.
- **Two sales.** When a wallet's Altbestand covers only part of the amount, the
  plan offers all of it as one sale and the rest as another (`sales: 2`),
  because a transaction has one designation.
- Coins pledged for a loan keep their basis in the wallet but cannot be sold,
  so a wallet offers the smaller of its tax holdings and its actual balance. A
  pledge designates neither Altbestand nor Neubestand, so the coins left can be
  sold as either, up to what the wallet holds of it.

```sh
kassiber profiles settings --compare '{"sell":{"amount":"0.1","price":"90000","at":"2027-01-15"}}'
```

| Field | Meaning |
| --- | --- |
| `amount` | BTC as plain decimal text with at most eleven decimals. When absent, all Altbestand, or everything where the rules know no tax-free part. |
| `price` | Price of one BTC in the book's currency, at most two decimals. |
| `at` | A day (noon UTC), an instant, or `next_tax_year` for the first day of the book's next tax year. Now when absent. |
| `wallet` | One wallet ID. Every wallet that holds Bitcoin or Liquid Bitcoin when absent. |

The assistant and MCP plan sales with `ui_reports_plan_sale`, which takes the
same fields and names wallets by label ([details](ai.md#planning-a-sale)).

`planned_sale.stack` splits what could be sold into `tax_free_msat` and
`rest_msat`. `best` has the same figures as an option plus its `legs`, one sale
each with wallet, `regime` and `msat`; it is null when the book holds less than
the amount. `tax_next_year_eur_cents` is the tax of the same sale one tax year
later. `planned_sale.options` gives each wallet's label, `proceeds`, `basis`, `gain`,
`tax_eur_cents`, `net`, `election` (`alt`, `neu` or null for the book's rules)
and `parts` by category and holding period. `tax_before` is the year's estimate
without the sale, and `holdings` states what each wallet could sell.

### Large books

The engine runs once per different outcome, not once per wallet. Wallets under
one shared pool that sell the same mix of holdings realize the same amounts, and
separate pools do not affect each other, so one run covers all of them. A test
compares the answer for forty wallets with each wallet's own run. The open book
keeps what the first plan loaded in memory until it changes, closes or locks.

Measured on synthetic Austrian books (optimised build, 48-thread workstation):

| Wallets | Entries | First plan | Each further plan |
| --- | --- | --- | --- |
| 1 | 3 | under 0.01 s | under 0.01 s |
| 15 | 1,500 | 0.2 s | 0.02 s |
| 200 | 5,000 | 0.9 s | 0.1 s |
| 200 | 20,000 | 6.4 s | 0.4 s |
| 500 | 50,000 | 29 s | 1.3 s |

The first plan loads and checks the whole book, as journal processing does (13 s
for the largest). The assistant receives the twelve best options and a count of the rest.

## Comparing rules

**Tax Optimisation** automatically compares the saved profile with the other
wallet scope across all tax years. It shows changes in gains and cost basis.
It does not calculate tax due or determine filing eligibility.

To start with one sale, select a tax year in **Reports** and
click **How is this calculated?** on the realized gain or loss. The
dialog explains one sale at a time. Use **Previous** and **Next** to
step through sales in that tax year. This includes withdrawals the
engine classified as sales. It excludes gifts, donations and transactions
marked non-taxable. Retry requests the same position in the year, reloading
the book settings first if the snapshot changed. The annual figure can include
other entries, such as income and fees.

For lot methods, the highlighted rows show which acquisition portions
count toward this sale. Switch between the active allocation and the
preview to see the effect of pooling wallets differently. Both use the
same method and journal inputs. Averages and matching rules are
explained without assigning a fictitious purchase. Where the other
scope cannot be calculated, the active result remains visible.
The remaining basis covers the entire book after all entries.
Lower gains on one sale can mean higher gains on a later one.

You can also open **Tax Optimisation** from this dialog and return
to the selected sale afterwards.
Try **Per wallet** and **Whole book** with the same method. To combine
some of the wallets, choose **Wallet group** and select two or more
wallets by name. When there are more than six wallets, search by name
or use the page controls. Selections persist across searches and pages.
Select a member again to remove it. Use custom rules for
several disjoint groups. In Austria you can change the order for old and
new holdings in the comparison without editing the saved election.

The default method comes from the saved book. Open **More options** to name the
scenario, change the method or try different fee treatment. Choose
**Try other rules** there to compare saved scenarios together or enter
custom rules. The overview compares net gains by tax year and across
all years. When two years offset each other, the headline names both
years and the amount that shifts. Remaining basis and income appear
when either side has a balance. You can save the scenario from here.

Expand **Changed entries** below the totals to inspect the transaction
date, time when known, wallet, quantity and change in gain or income.
The list starts collapsed even for a single change. Browse ten entries
at a time in chronological order. Use the outer arrows to jump to the
beginning or end. With more than 100 changes, you can also enter a
page number and press Return. The desktop keeps the first 100 entries
per scenario ready to view. Crossing a block boundary repeats the local
calculation against the same snapshot. Totals include all entries.

Open an entry to see the amounts and any matched acquisition portions
on each side. When there is only one entry, expanding the list also
opens its calculation. A portion's quantity and cost cover only the
part used in this calculation.
For averages and matching windows, the detail names the calculation
instead of attributing a pooled cost to an individual purchase. A loss can
change deductibility even when the gain is unchanged.
Edit the rules on the left and choose **Compare** to recalculate.
In narrow windows choose **Edit rules** to see the controls once the
page has loaded. Expand **Changed entries** or **More options** to
access **Lots and technical IDs** for the lot, wallet and row references.
Hiding amounts also hides the list and references.
**Save scenario** records a revision only after the comparison succeeds.
**History** lists saved scenarios ten at a time and recent profile changes.
Choose **Compare with current book** to apply one saved rule to current
inputs, even if another saved scenario is stale. Choose **Replay** to
verify a historical result with its original policy and inputs. Switching between
views keeps the simulation draft until you return to Reports or leave the page.
Use the separate [book settings preview](tax.md#book-settings) to change
a filing choice the registry supports.

For example, buy one BTC for EUR 20,000 in wallet A and another for EUR
80,000 in B, then sell B's BTC for EUR 100,000. Global FIFO realizes EUR
80,000 and leaves EUR 80,000 of basis. Wallet FIFO realizes EUR 20,000
and leaves EUR 20,000 of basis. The difference of EUR −60,000 is a change
in realized gain. It says nothing about the applicable tax rate.
If you also sell A's BTC the next year for EUR 110,000, global FIFO
realizes EUR 30,000 on that sale and wallet FIFO realizes EUR 90,000.
EUR 60,000 of gain shifts into the later year. Both methods give the
same EUR 110,000 gain across the two years.

```sh
kassiber profiles settings
kassiber profiles settings --compare '[{"name":"Book","pool":"global","method":"fifo"},{"name":"Wallet","pool":"wallet","method":"fifo"}]'
kassiber profiles configure --save-variant '{"name":"Wallet","pool":"wallet","method":"fifo"}' --dry-run
kassiber profiles configure --save-variant '{"name":"Wallet","pool":"wallet","method":"fifo"}'
kassiber profiles settings --compare saved
kassiber profiles settings --compare saved:1
kassiber profiles settings --compare revision:1
```

All calculations are local and use one finalized projection. Process the
book again after changing its inputs. Resolve outstanding valuation,
quantity and custody issues before comparing (`comparison_blocked`). A loan
or channel movement is no tax event, so its coins stay in the wallet they left
for tax. That difference from the observed balance does not block when it
equals those movements to the msat. A collateral return that differs from its
pledge blocks, as in the reports. The service refuses a
scenario that leaves quarantines (`scenario_blocked`). Every result carries `planning_only=true`
and `report_ready=false`. Filing rules, readiness, custody, valuations and
stored journals remain unchanged.

## Custom rules

The CLI accepts one to twelve uniquely named objects in a JSON array
(up to 64 KiB). The desktop custom field takes one object and supplies
the name from the separate field. Omitted choices inherit the saved
policy. The shared engine refuses incompatible combinations.

| Field | Meaning |
| --- | --- |
| `pool` | `global` pools each asset across the book. `wallet` carries the selected lots or average on transfers. A US transition requires the recorded allocation order of a transition book. |
| `method` | Common choices are `fifo`, `lifo`, `hifo`, `lofo` and `moving_average`. Country-specific methods retain their engine constraints. |
| `groups` | Arrays of at least two wallet IDs in the wallet scope. Ungrouped wallets remain separate. IDs must be known, labels distinct and groups disjoint. Only the tax inventory is combined. |
| `specific` | A sale row ID maps to an array of `{"lot":"acquisition-row-id","msat":1000}`. Each positive integer amount must be available at sale time. Include any fee units consumed with the sale. The sum must cover the whole sale. |
| `from_year` | For example, `{"2024":"fifo","2025":"hifo"}` changes the order from each tax year's start. Unsold portions continue with their original dates and costs. |
| `minimize_tax` | For example, `{"short":4000,"long":1500}` ranks each sale's lots by unit gain after sale expenses times the applicable assumed marginal rate in basis points (0–10000). It assumes losses receive the same rate. Exact picks take precedence. No future-price, allowance, loss-limit or multi-year optimization is implied. |
| `periodic_average` | `true` uses the full tax year's acquisitions and opening inventory, with a global pool. |
| `matching_days` | 0–365. Match the same day first, then purchases in the following window, then pooled inventory. Dates follow the rules calendar, the configured generic calendar or UTC. Future matches only include recorded purchases. |
| `disposal_order` | Austrian `taxable_first` or `tax_free_first` for Alt/Neu holdings. |
| `fee_units` | `basis`, `disposal` or `disposal_before_sale` for fees in the asset. |
| `swap_values` | For taxable exchanges use `own`, `received_given`, `received` or `higher`. Custom fee and swap treatment requires generic or registry rules that expose those hooks. |
| `split_mixed_fees` | `true` divides a proven ownership-derived payment fee by principal. Each own transfer takes its share rounded down in msat. The one external payment takes the remainder. Missing evidence and ambiguous residuals cannot be allocated. |
| `zero_cost_receipts` | A list of supported income or gift kinds, for example `["staking","airdrop"]`, to model a zero-cost acquisition without income recognition. Existing country refusals remain in force. |
| `gift_losses` | `deductible` or `not_deductible` for rules that value outbound gifts. The flag changes deductibility. Gross gain still includes the loss. |
| `portfolio_values` | Map every sale row ID to a positive decimal string with the market value of the entire portfolio immediately before that sale, in the book's currency. |
| `defer_loss_days` | 1–365 elapsed 24-hour days for subsequent replacement purchases of the same asset. Use FIFO or LIFO. |

Use the row IDs of the finalized projection, including any synthetic
prefix. A single observed transaction can have several projected rows.
The desktop's **Lots and technical IDs** section and the CLI's `row_references`
list the first 250 rows with wallet and row IDs, event times, kinds and
integer quantities. `row_count` gives the total. For example, a comparison's `changes[].row` identifies the disposal and
`before[].lots[].lot` identifies its original source. Amounts use integer
msat or the equivalent 10⁻¹¹ asset unit. Other assets remain separate.
Custom matching excludes cross-asset carrying-value pairs.

Portfolio and forward loss calculations each require a global generic
book with distinct event times and simple fee-free purchases and sales.
The portfolio model allocates remaining overall purchase cost times
proceeds divided by pre-sale portfolio value. Subsequent purchases add
their cost. An incomplete valuation schedule is refused. The loss model
allocates losses by quantity to subsequent purchases in time order.
Each replacement unit can receive a loss once. A partial replacement
spreads its additional basis over that purchase. Later sales release it.
The model excludes purchases before the sale and related accounts.
Neither calculation provides a country filing implementation.

## Austria

Kassiber's active Austrian calculation still uses the book-wide pool.
Check the relevant address or wallet boundaries under
[§§ 2 and 6 KryptowährungsVO](https://www.ris.bka.gv.at/GeltendeFassung.wxe?Abfrage=Bundesnormen&Gesetzesnummer=20012106)
before filing. A technical wallet name alone cannot establish that
boundary. The wallet simulation keeps Alt and Neu separate, averages
Neu per pool and carries the source basis with transfers. A transfer
spanning both regimes carries each part in its own regime, split as the
filing path already tracks it per wallet. It is refused only when its
network fee spans both. Confirm Alt/Neu ordering separately
under § 3, including any binding withholding selection. The application's
Neu-first default is a product choice.

## Reading and reproducing results

The baseline and each scenario show realized gains before tax, income
and remaining cost in the book currency. `delta` and `year_deltas` subtract
the baseline. `changed_count` covers all changed realized rows. The
CLI's first 100 rows in ID order include the underlying lot choices where
applicable. `truncated` indicates more rows. Changes in holding period,
loss treatment or tax category can matter even with zero gross delta.
When a sale has an `adjusted_disposal`, use its basis and gain for the
entire sale. The other disposal legs show the original matches before
adjustment and must not be added to that total.

A saved revision records the policy, rules, input version, engine
version, SHA-256 digests of the projection and comparison, timestamp
and summary. Saving under the same name appends a revision. `saved`
uses the latest per name for the same policy. `saved:N` selects just
revision N under that policy for current inputs. Specific lots and
portfolio values are bound to their original inputs. `revision:N`
always checks the recorded inputs and result. A mismatch refuses replay.
Keep the original book backup and build for older inputs. A digest
cannot restore a deleted transaction. Each book can store up to 4 MiB
of scenario revisions. The settings read also provides the effective
policy changes since this feature was installed.
