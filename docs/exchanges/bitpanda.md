# Exchange spec: Bitpanda

Intake decisions; the contract lives in [the reference](../reference/bitpanda.md),
open questions in TODO.md.

- **Slug:** `bitpanda` (`bitpanda_csv`, `wallets import-bitpanda`,
  `wallets sync-bitpanda`, `pricing_provider` `Bitpanda`). The API sync came
  first; the CSV was added on 2026-12-24.
- **Model:** custodial, active ledger (`full`). The API and the CSV need
  separate wallets: no sample shows whether their transaction IDs are the
  same, so a wallet takes one source only.
- **Export:** Account → Transaction history → Export → Transaction history.
- **Austrian tax:** buys and sells carry the exact cash amount. Swaps carry
  the cash value of both legs. `Tax Fiat` holds withheld KESt; no sample shows
  whether a sale's cash amount is before or after it, so such a sale refuses.
- **Samples:** one real export (2021 to 2022, supplied by the owner, kept out
  of the repository) and two public ones. Together they show `deposit`,
  `withdrawal`, `buy`, `sell` and `transfer`. `reward`, `transfer(stake)`,
  `transfer(unstake)` and `BCPEUR` are known only from other tools' tests.
  Test rows are synthetic.
- **Still needed:** an export from 2025 or later with a `Fee` on a buy, a
  sale with withheld tax, and staking rows.
