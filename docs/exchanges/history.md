# File histories in Smart Import

- The [registry](../../crates/wallets/src/file_import/history.rs) maps each
  source to a module. Its module name supplies the stable suffix of the
  stored `history_*` format. Each module declares the display name and
  accepted layouts. These file imports need no connection or credentials.
- Spec status is implemented for the layouts below, 2026-12-26.

## Adding a history reader

1. Add a module in [history](../../crates/wallets/src/file_import/history)
   and register it once in the `histories!` list. Keep the module name stable
   across export revisions so old transactions keep their source identities.
2. Keep the headers, field mapping and any provider-specific checks together.
   [KuCoin](../../crates/wallets/src/file_import/history/kucoin.rs) shows
   two layouts with different execution price fields.
   [Electrum](../../crates/wallets/src/file_import/history/electrum.rs)
   shows how to obtain a unit from the filename. Use the shared helpers for
   amounts, settlement, fees and evidence. Return an `Event` with the
   original reference. The common mapper handles bookings and swaps.
3. Put a synthetic CSV for each layout in the [samples](samples/README.md)
   directory, link it in the index and add its expected event to the
   [test cases](../../tests/fixtures/history_samples.rs). Exercise conflicting
   data as well as clean rows. The daemon test expects no user decisions on
   the clean history samples and no additional bookings on replay.

## 1. Custodial model

These are static transaction histories from custodians, wallets and migration
tools. Use a named file wallet, check other sources for overlap, and never
infer control of addresses or initiate a sync. Mirror the two-sided Blockpit
reader for Bitcoin and other crypto amounts, fees and swaps. A generic mapping
cannot determine which totals include fees or distinguish an execution from
a historical estimate.

## 2. Austrian tax notes

Only explicit cash consideration can price an execution. Preserve foreign
cash as evidence. Ignore prior tax costs, reported gains and estimated market
values. No withholding or tax elections inferred.

## 3. Row types

| Provider family | Explicit event | Interpretation | Action |
| --- | --- | --- | --- |
| BittyTax and migration tools | Trade, exchange, buy, sell | incoming and outgoing assets | import both sides together |
| Exchanges | spot fill | base and quote, side and fee | import completed fills only |
| Wallets and exchanges | receive, deposit, send, withdrawal | inbound or outbound movement | import without inferring the other wallet |
| Reward histories | staking rewards, mining, interest, airdrop, income | inbound matching kind | import |
| BittyTax | gifts, charity, spend, loss | directional event | import |
| All | fiat only | no crypto movement | count separately |
| All | conflicting legs, unknown events, ambiguous units, derivatives, loans, missing status evidence | unresolved | hold for review |

The source-specific allowlists and examples specify accepted spellings.
All variants are documentation-based until verified with independently
obtained exports.

## 4. Samples

Use synthetic rows in wallet tests and disposable CLI books. No account data.
Real-world localized layouts, legacy files and unusual actions need samples.

## 5. Formats

Public format reference [BittyTax](https://github.com/BittyTax/BittyTax/tree/69dff8dfe114c482d9eba2388838650f96268e7b).
Use the inbox CSV and spreadsheet decoder. Respect offsets and declared epoch
units. Use UTC for UTC exports. Read dot decimals exactly. Reject inconsistent
directions. Fees are additional to the outgoing principal and deducted from
the gross incoming quantity. Inclusive totals must be normalized first.
Keep provider references distinct from chain hashes. Namespace identities
by source and leg, retaining multiplicity for records without a unique ID.

Zerion’s buy and sell columns and Circle’s from and to columns already
specify the direction. A negative quantity in either column needs review.
For BnkToTheFuture rewards and deposits, the outgoing amount must be
empty or numerically zero, including decimal forms such as `0.00000000`.

### Execution evidence

A provider may report both a price per unit and a gross amount. For
example, a KuCoin fill uses size times execution price. For an order
summary use the average fill price, never the limit. Coinbase Pro reports
a signed net total, so remove the effect of the fee before comparing.
For cash totals expressed in cents the shared check allows normal rounding
by half a cent. For whole JPY, KRW, CLP and HUF amounts this allowance
is half a unit. Outside that rounding allowance the difference must fit
within 0.1% of the gross amount and either 0.01 fiat units or 0.00000001
crypto units. For a price printed with 2 to 40 decimal places, half of
its last decimal place times quantity can replace that absolute limit.
These checks do not change the booked amounts.
A market value or prior tax valuation is never an execution cross-check.
For qTrade, a matching price cannot override a negative Market Amount or
Base Amount. The order type already specifies the direction.
Cash App allows signed cash flows but rejects negative fees. CoinCorner
checks that the gross and net quantities have the same sign before comparing
their magnitudes. For Nexo receipts, a reported output amount must be
nonnegative and match the input. A blank or a lone dash means the
output amount was omitted.

Legacy Trezor exports use an unsigned `Value` and a signed `TX total`.
For `IN` the total must be positive and equal to the value. For `OUT`
the total must be negative and its magnitude includes the fee.

Poloniex withdrawals require a transaction hash after `COMPLETE:` in
the status column. Different hashes distinguish withdrawals even when
their dates, amounts and fees match across exports.

BlockFi trade rows require a supported trade type. A contradictory type
or an additional non-final status sends the file to review. Where an
export states gross, net and fees in the same unit, SwissBorg, CoinCorner
and Poloniex check the arithmetic before booking. OKX checks the balance
change after fees. An incoming fee deducted by the provider reduces the
quantity acquired, including BTC. The entire cash cost belongs to that
net quantity. For Trezor Suite, Coinomi, Volt and FatStx the sender pays
the network fee, so it leaves the wallet receipt unchanged. FatStx receipts
and incoming trades require a nonnegative incoming quantity. Deribit’s
change in balance already includes the fee. Check any nonzero cash flow
against the movement before the fee and reject derivatives funding.

## 6. API connection

Local files only. No added endpoints or access grants.

## 7. Follow-up

Keep unsupported variants in review until verified. A BittyTax transaction
file is a separate format from the original provider exports.

## 8. Implemented coverage

These are specific layouts, not blanket support for everything a provider
has ever exported. The [CSV examples](samples/README.md)
show the exact headings and one synthetic event per history layout. Wallet
and daemon tests share the [expected events](../../tests/fixtures/history_samples.rs).
The daemon imports each file twice to check that replay adds no transactions.

| Export | Accepted examples and limits |
| --- | --- |
| BittyTax transaction records | Trade, deposit, withdrawal, income, mining, staking rewards, interest, fork, airdrop, referrals, gifts, charity, spend and loss. Prior valuations and raw-data columns have no pricing authority. StakeTax files in this layout share the reader. |
| Koinly, CoinTracker, Accointing, StakeTax | Paired quantities, directional movements and supported income tags. Koinly accepts both the history and bulk-edit headings. Internal transfers with two wallets need review. |
| BitcoinTaxes, DeFi Taxes, Zerion | Selected non-margin spending and income, explicitly directed transfers, or simple confirmed two-leg records. Complex changes stay in review. |
| Coinbase, Coinbase Pro, Coinbase Prime | Retail activity with inclusive cash totals, Pro fills with explicit size and price units, Prime completed movements. Excludes free-text conversions and split Pro account records. |
| Crypto.com, Revolut, Cash App, PayPal, Easy Crypto, Bittylicious, Circle, Uphold, Paxful | Explicit purchases and supported sales or movements. Crypto.com purchases require a cash debit and a crypto receipt. Native Amount is only a reporting value. No balance or tax value substitutes for a missing execution leg. |
| Binance.US, KuCoin, FTX, Coinfloor, qTrade, Cryptsy, Liquid, Hotbit, Kinesis, sFOX, Poloniex | Selected fills with distinct currencies and explicit fee conventions. Binance.US spot buys require a positive base and negative quote amount. Sales reverse both signs. Spot only. No guessed split of concatenated symbols. |
| Changelly | Completed exchanges with both currencies, the amount sent, the net amount received and fees in the received asset. |
| Gemini, Blockchain.com and Blockchain.com Exchange | Gemini uses signed asset columns and distinguishes deposits by transaction hash and output index when both are present. Blockchain.com reports the received currency first even on sales. Its exchange has separate transfer records. |
| Bybit, Bittrex, HitBTC, MEXC, OKX, LBank, WhiteBIT, BloFin, TradeOgre, TradeSatoshi, Cryptopia, Gate.io, Mercatox, Gravity, Coinmetro, CoinCorner, CEX.IO | Selected funding and movement layouts. Some have only a deposit or only a withdrawal layout. No order book or derivatives inference. |
| BlockFi, Nexo, Celsius, SwissBorg, CoinList, Voyager, BnkToTheFuture | Selected rewards, interest and movement types. BlockFi and Nexo also have explicit two-sided trades. Loan or collateral events need review. |
| Robinhood, Wirex, Volt, GateHub, ChangeTip | Crypto transfers only. Wirex has a positional direction column. GateHub handles XRP payments. A ChangeTip report requires the exact username as described below. |
| AdaLite, Eternl, Yoroi, Exodus, Coinomi, Trezor Suite, Trezor, Electrum, Bitcoin Core, HandCash, Nault, Neon Wallet, MyMonero, FatStx, Zelcore, Helium | Wallet histories with explicit units or the documented filename context. Bitcoin Core requires Amount (BTC). HandCash satoshis are BSV. Helium accepts mining rewards. |
| Blockchair, Etherscan, Snowtrace, Blockscout, Aptoscan, Subscan | Signed effects or explicit report-relative direction. Etherscan handles plain ETH transfers. Snowtrace uses AVAX on chain 43114. Blockscout is limited to inbound DAI and WETH at the recognized 18-decimal contracts. Aptoscan handles APT coin transfers. |
| Deribit | Deposits and withdrawals with the currency in the transaction log filename. No derivatives P&L. |

### Provider-specific checks

- Gemini credits for different numbered outputs of one transaction are
  separate deposits. If one export omits the output number, a changed
  amount under the same hash and asset needs review in that wallet.
  Confirming the import keeps the amount already in the book.
- CEX.IO deposits need a numeric balance and a confirmation or completion
  in the comment. HitBTC transfers need a transaction hash. Gravity funding
  must cross the system account in the stated direction. Bybit's QTY layout
  uses Description and leaves derivatives-account transfers for review.
- Coinbase Prime deposit titles identify staking rewards. Withdrawals whose
  titles identify a payment or adjustment count as spending. Fee refunds and
  Hotbit maker rebates need review. Cryptsy limit orders include fees in
  purchase costs and deduct them from sale proceeds.
- Coinfloor, qTrade, Liquid, Kinesis and sFOX orders and Paxful purchases
  state the direction separately. A negative quantity on either side of
  these trades requires review.
- Kinesis and Paxful accept unambiguous thousands groups such as
  `20,000.00`. A lone `1,234` needs review. Paxful currency symbols and
  LBank quantity suffixes must match their currency columns.
- sFOX uses the numeric GMT offset in OrderDate. Its independently rounded
  order total may differ from the principal adjusted for fees by one unit
  of the total's last decimal place, capped at 0.00000001 quote units and
  0.1% of the calculated total. The principal and fees determine the booking.
- WhiteBIT accepts UTC between the date and time in Updated At.

### Other recognized statements

Barclays Smart Investor, CGTCalculator and Interactive Investor identify
securities. Jupiter Futures reports leveraged contracts. Smart Import
identifies those four layouts and explains why it cannot book them. It
offers no crypto column mapping for them.

### File context

- Older Trezor and Electrum histories need a filename ending in the exact
  unit, such as `history_BTC.csv`. Use that suffix only for whole-coin
  units. Satoshis and mBTC are different units. Deribit uses
  `transaction_log-<number>-<asset>-…`.
- Aptoscan and Subscan need a single exported address in the base name.
  Exactly one endpoint must match in every row. ChangeTip omits the
  reporting username. The local convention `changetip_user=<handle>.csv`
  supplies it explicitly and the match is case-sensitive. Kassiber uses a
  digest of the matching endpoint to distinguish accounts. Identical file
  contents alone cannot identify the wallet for these reports.
- Revolut, Bitcoin Core, Electrum, legacy Trezor, Neon Wallet and Volt use
  the system zone for local wall clocks. On Unix a copied `/etc/localtime` also works.
  If the zone is unavailable, Smart Import asks for the exporting computer's
  IANA zone. Cryptsy uses America/New_York for local times and honors an
  explicit UTC suffix. Easy Crypto uses Pacific/Auckland.
  Ambiguous or nonexistent local times need review. Explicit
  offsets take precedence. Other naive dates use the shared UTC table
  convention. The original row keeps its offset for later highlighting.
- All history readers operate on the selected file. A swap and its fees
  belong to the account named in the export. Equal trades at the same
  instant in different named accounts remain separate. BittyTax's Wallet
  also distinguishes deposits and withdrawals. Distinct references from
  the same provider keep equal fills or movements separate at one instant.
  The original reference survives later price updates. Repeated explicit
  references within an account need review. Identical rows without references
  keep their occurrence counts. Changed quantities, unknown actions and
  ambiguous headers cannot cause a partial file to be committed on drop.
- Koinly and CoinTracker require a single wallet for each transaction.
  Receipts use the receiving wallet and withdrawals use the sending wallet.
  Coinomi requires the account name. Native StakeTax rows require a
  nonempty `wallet_address`. A batch transaction can pay several distinct
  wallets under the same transaction ID. Kassiber uses a digest of the
  name, ID or address for matching and shows the provider as the counterparty.
- Helium mining rewards use a digest of the reported payee to distinguish
  recipients of the same transaction. An export can omit the payee, but
  mixing named and unnamed recipients for one hash requires review.
- When a Blockchair file includes `Affected address/xpub`, each row needs
  a value. Kassiber uses its digest to distinguish recipients of the same
  transaction. Exports with only a direction in `Type` still work without
  an account column.
