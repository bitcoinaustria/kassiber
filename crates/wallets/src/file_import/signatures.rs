//! Smart Import dispatch. The provider modules own their column signatures.
use super::*;

pub(super) type Layouts = &'static [&'static [&'static str]];

const NATIVE: &[(Format, Layouts)] = &[
    (Format::Kraken, exchange_api::kraken::CSV_LAYOUTS),
    (Format::Bitstamp, exchange_api::bitstamp::CSV_LAYOUTS),
    (Format::Blockpit, tax_platform::blockpit::CSV_LAYOUTS),
    (
        Format::CoinTracking,
        tax_platform::cointracking::CSV_LAYOUTS,
    ),
    (Format::Phoenix, phoenix::CSV_LAYOUTS),
    (Format::BtcpayCsv, btcpay::CSV_LAYOUTS),
    (Format::Binance, binance::CSV_LAYOUTS),
    (Format::Bitfinex, exchange_api::bitfinex::CSV_LAYOUTS),
    (Format::Strike, strike::CSV_LAYOUTS),
    (Format::LedgerLive, ledgerlive::CSV_LAYOUTS),
    (Format::Bitpanda, exchange_api::bitpanda::CSV_LAYOUTS),
    (Format::Bitvavo, exchange_api::bitvavo::CSV_LAYOUTS),
    (Format::Bisq, bisq::CSV_LAYOUTS),
    (Format::BinanceHistory, exchange_api::binance::CSV_LAYOUTS),
    (Format::River, river::CSV_LAYOUTS),
    (Format::Bull, bull::CSV_LAYOUTS),
    (Format::BullWallet, bull_wallet::CSV_LAYOUTS),
    (Format::Coinfinity, coinfinity::CSV_LAYOUTS),
    (Format::TwentyOne, twentyone::CSV_LAYOUTS),
    (Format::Relai, relai::CSV_LAYOUTS),
    (Format::TradeRepublic, traderepublic::CSV_LAYOUTS),
    (Format::Pocket, pocket::CSV_LAYOUTS),
    (Format::CoinosV3, coinosv3::CSV_LAYOUTS),
    (Format::Bitcoinde, exchange_api::bitcoinde::CSV_LAYOUTS),
];

pub(super) fn all() -> impl Iterator<Item = (Format, &'static [&'static str])> {
    NATIVE
        .iter()
        .flat_map(|&(format, layouts)| layouts.iter().map(move |&cols| (format, cols)))
        .chain(history::signatures())
}
