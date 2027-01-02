# Exchange spec: Relai

- **Display name:** Relai
- **Slug:** `relai`
- **Logo:** `assets/logos/integrations/relai.svg`
- **Spec status:** implemented
- **Date:** 2026-12-24. Written from public sources; no real export was seen.

## 1. Custodial model

- **Non-custodial.** Purchases are paid out to the user's own wallet
  (`Destination`), sales are paid from it.
- **Integration shape:** match-existing-only evidence, `full` as excluded rows.
- **Mirror importer:** Pocket Bitcoin.
- **What it adds:** exact price and fee per order.
- **Assets:** BTC only.

## 2. Austrian tax notes

- A supplied BTC price must agree with the amount before fees under the
  [execution rounding limits](history.md#execution-evidence). The fee
  increases the cost of a purchase or reduces sale proceeds.
- Swiss provider. No Austrian KESt in the export.

## 3. Row types

| Transaction Type | Meaning | `kind` | `direction` | Action | Source |
|---|---|---|---|---|---|
| `Buy` | purchase, savings plans included | `buy` | inbound | price a match | sample |
| `Sell` | sale | `sell` | outbound | price a match | sample |
| other | unknown | none | none | refuse, naming the row | none |

## 4. Sample exports

- Public sample with two purchases and a sale:
  [Export-To-Ghostfolio](https://github.com/dickwolff/Export-To-Ghostfolio/blob/main/samples/relai-export.csv).
  Its values look made up. The columns agree with a PDF export read by
  [Portfolio Performance](https://github.com/portfolio-performance/portfolio/blob/master/name.abuchen.portfolio.tests/src/name/abuchen/portfolio/datatransfer/pdf/relai/Buy01.txt),
  where amount times price is the fiat amount before the fee.
- Test rows in this repository are synthetic.

## 5. Export format details

- **Documentation:** <https://support.relai.app/en/articles/194348-how-do-i-export-my-purchase-and-sales-overview>.
  CSV, XLSX or PDF. Payments the user makes from the wallet are left out.
- **Columns:** `Date`, `Transaction Type`, `BTC Amount`, `BTC Price`,
  `Currency Pair`, `Fiat Amount (excl. fees)`, `Fiat Currency`, `Fee`,
  `Fee Currency`, `Destination`, `Operation ID`, `Counterparty`.
- **Delimiter, numbers, time:** comma, decimal point, ISO time with `Z`.
- **Row id:** `Operation ID`. No txid.

## 6. API connection

None.

## 7. Open questions

- How long a payout can follow its order. The importer allows 48 hours.
- Whether a Lightning payout or a network fee makes the received amount differ
  from `BTC Amount`. Such an order stays unmatched.
