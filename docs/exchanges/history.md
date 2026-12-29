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

Use the [sample index](samples/README.md) for the layouts available in this build.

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
  IANA zone. Ambiguous or nonexistent local times need review. Explicit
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
