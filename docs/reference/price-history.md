# Price history

Journal processing prices a transaction from the local rates cache: the newest
sample at or before it, no older than the book's limit
(`max_rate_age_minutes`). The cache holds any coin in euro or US dollar. Live
providers (Coinbase Exchange, CoinGecko, mempool) fetch Bitcoin only; the other
coins come from Kraken's hourly history, or as approximate prices from DefiLlama.

The [Assistant](ai.md#working-with-tables-and-cached-prices) can also look
up a batch of timestamps unrelated to any transaction. It uses the same
at-or-before rule and age limit. Each timestamp needs a UTC offset. Missing
or stale observations have no usable rate. A recent quote stored only as
a floating-point number in an older cache returns `precision_unavailable`
with no rate. The lookup never fills gaps from the network or changes the book.

## Checking recorded prices

**Journals → Price check** lists each processed transaction with a recorded
unit rate in the book currency once, even when it produced several entries.
The comparison uses the stored unit rate. A positive fiat total can determine
the booked value even when it differs from quantity times rate. Transactions
with only a total have no stored rate to check and stay out of this view.
The filter narrows the list to manual and approximate prices. Select a row to
open **Pricing** on that transaction. If the journals are stale, process them
first so the transaction's price and its journal entries belong to the same
revision. Quarantined transactions without entries stay outside this list.

The comparison uses the latest positive quote for the asset and book currency
from a different, non-manual source already in the local cache. The time limit
above applies at confirmation time, or at the transaction time when there is
no confirmation. The percentage is the recorded rate minus the other quote,
divided by the other quote. A difference can reflect timing or a trade price.
When no such quote is available the difference stays blank. Opening the list
makes no requests to providers and changes no prices or journal entries.

The desktop and Assistant can call `ui.journals.events.list` with `price_check` containing
an optional nonnegative `offset` and boolean `flagged`. The top-level `limit`
defaults to 10 and is capped at 100. This view returns `summary.needsJournals`,
`hasMore` and `prices`. Rates and percentage differences are decimal strings.

## Loading missing prices

After a desktop Smart Import adds or updates transactions, Kassiber
automatically checks the open book for missing prices. It does the same
when you count a held import row. For pairs Kraken can cover, it loads
public history and recalculates the journals. No Kraken account is needed.
If another import finishes during a download, Kassiber checks the remaining
gaps again. It can fetch the same pair once more for the new dates while
the same book is open and online.
Opening a page, previewing a file, importing only duplicates and leaving
a row out do not start a download. Offline imports stay local. Going back
online does not replay them. You can load the remaining prices in Review
or Settings. DefiLlama always requires a separate action.

Settings → Market data shows **Missing prices** when the open book has
transactions without a price and without a cached one to take. A missing-price
card in Review offers the same. One press (`ui.rates.history.fetch`, CLI
`rates sync --source kraken [--pair ETH-EUR]`) loads what is missing:

1. Kraken publishes its whole history as one ZIP file of about 10 GB in several
   parts. Kassiber reads its directory (under 1 MB) with an HTTP range request
   and then only the hourly files of the coins concerned (at most a few MB each).
2. The time after the archive's last quarter comes from Kraken's public candles:
   hourly for 30 days, every four hours for 120 days, daily for 720 days. The
   last two are marked as approximate prices.
3. The prices are stored from the coin's first transaction on. The desktop then
   recalculates the journals; `rates sync` leaves that to `journals process`.

The download runs beside the app and holds no part of the book. Only the
finished prices are written, in one transaction. A failure keeps the coins read
before it and names the reason. Switching the book, locking, going offline or
stopping the chat that started it stops it.

`ui.rates.history.status` lists the coins from the book alone. Opening the page
or Review contacts nobody; offline mode and `KASSIBER_NO_EGRESS` refuse the
download before any connection.

The assistant and external agents have the same download as
`ui_rates_history_fetch` (MCP `rates_history_fetch`, from the `operator` grant).
It writes and egresses, so it needs the same consent as the other networked
writes: a card, unless the user allowed the tool for the chat or gave full
access. The chat waits for the answer while the app stays usable.

**What Kraken learns:** the IP address and which coins are asked for. No date,
amount or identifier is part of a request, since a coin's whole file is read.

**Codes that name different coins** (LUNA, REP, BTT and their variants) are
never asked for. A price of the wrong coin is worse than none, so the owner
enters it.

## Coins Kraken has no price for

Some coins never traded at Kraken (BEST, CRO), others left it, and some
transactions are older than Kraken's first price. Once Kraken has nothing more,
the same places offer **Load approximate prices** (`ui.rates.history.fetch` with
`provider: "defillama"`, CLI `rates sync --source defillama`). It is a second
press that names its source: Kassiber never asks DefiLlama on its own.

- **Two prices a day** for each coin, in US dollars, from
  `coins.llama.fi`, without an account.
- **Euro:** the dollar price is divided by the euro rate of that time. It comes
  from the bundled Bitcoin prices in both currencies, after their end from a euro
  token at DefiLlama. Without a euro rate from the same days the price stays out.
- **Marked approximate:** they are stored as `coarse`, so a book that reviews
  approximate prices asks before it books them.
- **Never instead of a better price:** one is stored only where no other source
  has a price in the half day before. When Kraken's arrive, transactions priced
  approximately are priced again, except those whose price the owner accepted.
- **Which coin a code means** stands in a table in the program
  (`crates/rates/data/coin_ids.csv`, 705 codes). It holds a code only when no
  other coin of that code comes near it in size, and for about 30 coins that
  exchanges have delisted or renamed, by hand. Current prices were compared with
  CoinGecko's on 2026-12-23; delisted coins have none to compare. Other codes stay
  with the owner.

DefiLlama learns the IP address and which coins are asked for. Every request
covers a fixed span since 2017, so none tells when the book first held a coin.

## A downloaded archive

`rates sync --source kraken-csv --path …` and Settings → Market data →
Advanced import a downloaded archive, an update or single CSV files. Without
`--pair`, Kassiber takes Bitcoin and the coins in this database's books, and
ignores the rest. Bitcoin takes the finest candles there are; other coins take
hourly ones before minute ones. Prices from the download above and from a local
archive are the same rows (`kraken-csv`, `ohlcvt_csv`), so either can complete
the other; a download never replaces a finer candle. Public candles say `ohlc_api`.

## Swaps have one value

A swap is one trade, so both legs carry one value
(`crates/journals/src/prebuild/pricing.rs`):

- With a Bitcoin leg, its cached price decides, also when the cache knows the
  other coin.
- Between two other coins, the one given up decides, or the only one with a
  price.
- A transfer of one coin between own wallets is no swap; each side keeps the
  price of its own time.
- A price that did not come from the cache is never replaced, and lends nothing.

The value is derived again on every run, so unpairing a swap leaves nothing
stale behind.
