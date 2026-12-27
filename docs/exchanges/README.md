# Exchange specs

One spec per exchange/broker/custodial platform Kassiber can ingest. Each spec
is the intake artifact captured before an importer is built, and the durable
record of how that provider's rows are interpreted.

Try the [CSV examples by provider](samples/README.md) in a disposable book.

- **Template:** [TEMPLATE.md](TEMPLATE.md)
- **Worked example:** [strike.md](strike.md) — the shipped Strike importer
  written up as a filled spec (illustrative reference; the code is the source of
  truth).
- **Implemented specs:** [binance.md](binance.md), [bisq.md](bisq.md),
  [coinosv3.md](coinosv3.md),
  [bitcoinde.md](bitcoinde.md), [bitfinex.md](bitfinex.md), [bitpanda.md](bitpanda.md), [bitstamp.md](bitstamp.md),
  [bitvavo.md](bitvavo.md), [coinbase.md](coinbase.md), [coinos.md](coinos.md),
  [history.md](history.md), [kraken.md](kraken.md), [ledger-live.md](ledger-live.md),
  [relai.md](relai.md), and [traderepublic.md](traderepublic.md).
- **How to add one:** copy [TEMPLATE.md](TEMPLATE.md) to
  `docs/exchanges/<slug>.md`, fill the intake sections, and use the closest
  implemented importer as the code reference.
- **Implemented importers** and their CLI/behavior live in
  [docs/reference/imports.md](../reference/imports.md).

Smart Import reads the [CSV signatures](../../crates/wallets/src/file_import/signatures.rs)
declared by the dedicated importers and the [history readers](history.md#adding-a-history-reader).
Keep the columns in the provider module alongside the parser. The shared
detector handles file safety, screening and ambiguous matches.

Keep specs free of secrets and personal data. Sample exports under
`samples/<slug>/` must be scrubbed of account numbers, names, and balances, or
kept out of the repo entirely.
