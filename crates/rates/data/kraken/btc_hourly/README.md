# Kraken Offline History: BTC Hourly Values

This directory contains a Bitcoin-only offline history subset in Kraken OHLCVT
hourly-row format for `BTC-EUR` and `BTC-USD`.

Files are plain CSVs, not compressed or obfuscated. They use Kraken's original
seven-column OHLCVT row format:

```text
timestamp,open,high,low,close,volume,trades
```

The first build read:

- `Pre Incremental Updates till 2015/XBTEUR_60.csv`
- `Pre Incremental Updates till 2015/XBTUSD_60.csv`
- `Kraken_OHLCVT_Q1_2023.zip` through `Kraken_OHLCVT_Q1_2026.zip`, plus the
  available Q2-Q4 archives for 2023, 2024, and 2025
- the existing documented daily bundle in `../btc_daily` for the earliest
  pre-Kraken hourly prefix

Kraken's `Kraken_OHLCVT_2026Q2.zip` and `Kraken_OHLCVT_2026Q3.zip` (both
published 2026-11-11) were then appended with the update tool below. Kraken
re-published `Kraken_OHLCVT_2026Q1.zip` on the same day; its BTC rows match the
bundled Q1 rows exactly.

Rows copied from Kraken's hourly archives keep Kraken's OHLCVT values as-is.
Rows before Kraken's own hourly BTC coverage are expanded from the bundled
daily cache into hourly fallback rows where `open=high=low=close` and
`volume=trades=0`. The daily cache provenance is documented in
`../btc_daily/README.md` and is based on Coin Metrics BTC history plus official
ECB USD/EUR fixings.

Coverage:

- `XBTEUR_60.csv`: 136794 rows, cached close timestamps from `2011-01-01`
  through `2026-10-01`.
- `XBTUSD_60.csv`: 127171 rows, cached close timestamps from `2011-01-01`
  through `2026-10-01`.

## Updating

Kraken publishes quarterly incremental archives on its
[downloadable OHLCVT data page](https://support.kraken.com/articles/360047124832-downloadable-historical-ohlcvt-open-high-low-close-volume-trades-data)
(`https://assets.kraken.com/marketing/institutions/Kraken_OHLCVT_<YYYY>Q<N>.zip`).
Download the new quarter, then run:

```bash
cargo run -p kassiber-rates --example update-bundled-kraken -- --dry-run Kraken_OHLCVT_2026Q4.zip
cargo run -p kassiber-rates --example update-bundled-kraken -- Kraken_OHLCVT_2026Q4.zip
```

The tool updates this directory and `../btc_daily` together. The bundled
files are the base; each archive, in argument order, overlays its
`XBTEUR_60.csv`, `XBTUSD_60.csv`, `XBTEUR_1440.csv` and `XBTUSD_1440.csv`
rows, so a later archive wins for a timestamp both carry. Rows are validated
the way `rates sync` accepts them. The report lists new rows, changed existing
rows (a re-published quarter that rewrites history shows up here) and missing
steps inside the archives' range. Update the coverage lines in both READMEs and
the bundled-seed count in `crates/rates/src/tests.rs`.

Import with:

```bash
kassiber rates sync --source kraken-csv --path crates/rates/data/kraken/btc_hourly
```

Kassiber stores Kraken candles at their close timestamp. For hourly values, a
row whose source timestamp is `H:00:00Z` is stored at `H+1:00:00Z`.
