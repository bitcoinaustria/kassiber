# Exchange spec: Trade Republic

- **Display name:** Trade Republic
- **Slug:** `traderepublic`
- **Logo:** none bundled; a monogram stands in.
- **Spec status:** implemented
- **Date:** 2026-12-24. Written from public sources; no real export was seen.

## 1. Custodial model

- **Custodial.** Coins stay at Trade Republic until the user sends them out.
- **Integration shape:** active custodial ledger.
- **Mirror importer:** 21bitcoin.
- **Assets:** Only rows with `asset_class` `CRYPTO` enter the ledger. The ticker
  comes from `symbol`. The wallet's `asset_scope` determines which coins it
  keeps. Cash and securities (including Bitcoin ETPs) stay out.

## 2. Austrian tax notes

- Price, amount and fee are exact per trade.
- Whether Trade Republic withholds Austrian KESt on crypto is unclear:
  published sources disagree (checked 2026-12-24). A `tax` on a sale stays in
  the raw row and is not booked as tax paid.

## 3. Row types

| category / type | Meaning | `kind` | `direction` | Action | Source |
|---|---|---|---|---|---|
| `TRADING` / `BUY` | purchase or savings plan | `buy` | inbound | import | sample |
| `TRADING` / `SELL` | sale | `sell` | outbound | import | sample (other coins) |
| `DELIVERY` / `FREE_DELIVERY` | sent to another wallet | `withdrawal` | outbound | import | docs |
| `DELIVERY` / `FREE_RECEIPT` | received | `deposit` | inbound | import | docs |
| other, on an admitted crypto row | unknown | none | none | refuse, naming the line | none |

`DELIVERY` / `MIGRATION` is said to be an internal move in two opposite rows.
It is refused until a real file shows it.

## 4. Sample exports

- [Portfolio Performance's test files](https://github.com/portfolio-performance/portfolio/tree/master/name.abuchen.portfolio.tests/src/name/abuchen/portfolio/datatransfer/traderepublic)
  `TransactionExport01` to `06`: Bitcoin purchases, sales of other coins.
- The two `DELIVERY` types come from another open-source importer
  ([crypto-plusvalue](https://github.com/maxence-svensson/crypto-plusvalue/pull/3)),
  which had not seen them in a real file either.
- Test rows in this repository are synthetic.

## 5. Export format details

- **Where:** in the app, profile, export transactions. Since April 2026.
- **Columns:** `datetime`, `date`, `account_type`, `category`, `type`,
  `asset_class`, `name`, `symbol`, `shares`, `price`, `amount`, `fee`, `tax`,
  `currency`, `original_amount`, `original_currency`, `fx_rate`, `description`,
  `transaction_id`, `counterparty_name`, `counterparty_iban`,
  `payment_reference`, `mcc_code`. One revision has `value_date` instead of
  `mcc_code`.
- **Delimiter:** comma, plain or quoted; one revision uses semicolons.
- **Numbers:** decimal point. Purchases have positive `shares` and a negative
  `amount`, sales the reverse. `fee` is negative.
- **`amount`** is `shares` times `price`, rounded to cents. `fee` and `tax` are
  not part of it.
- **Time:** UTC (`Z`). Older rows carry only the day, at midnight sharp.
- **Row id:** `transaction_id` (a UUID). No txid.

## 6. API connection

No public API.

## 7. Open questions

- Bitcoin transfers, card payments in Bitcoin and Saveback in Bitcoin in a real
  file. An unknown type stops the import. A reward booked as `FREE_RECEIPT`
  would come in as an unpriced deposit.
- Whether a transfer fee is ever charged in Bitcoin.
- Other crypto assets, with the wallet's asset scope.
