//! Shared expectations for the wallet parser and the Smart Import daemon tests.
pub struct Sample {
    pub source: &'static str,
    pub filename: &'static str,
    pub kind: &'static str,
    pub asset: &'static str,
    pub csv: &'static str,
}

macro_rules! sample {
    ($source:literal, $file:literal, $kind:literal, $asset:literal) => {
        Sample {
            source: $source,
            filename: $file,
            kind: $kind,
            asset: $asset,
            csv: include_str!(concat!(
                "../../docs/exchanges/samples/",
                $source,
                "/",
                $file
            )),
        }
    };
}

pub const SAMPLES: &[Sample] = &[
    sample!("accointing", "accointing-buy.csv", "buy", "BTC"),
    sample!("adalite", "adalite-deposit.csv", "deposit", "ADA"),
    sample!(
        "aptoscan",
        "transfers-0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.csv",
        "deposit",
        "APT"
    ),
    sample!("bitcointaxes", "bitcointaxes-mining.csv", "mining", "BTC"),
    sample!("bittytax", "bittytax-deposit.csv", "deposit", "BTC"),
    sample!("blockchain", "blockchain-buy.csv", "buy", "BTC"),
    sample!("blockchair", "blockchair-deposit.csv", "deposit", "BTC"),
    sample!("blockfi", "blockfi-buy.csv", "buy", "BTC"),
    sample!("blockfi", "blockfi-interest.csv", "interest", "ETH"),
    sample!("blockscout", "blockscout-deposit.csv", "deposit", "DAI"),
    sample!(
        "bnktothefuture",
        "bnktothefuture-income.csv",
        "income",
        "BTC"
    ),
    sample!("cashapp", "cashapp-buy.csv", "buy", "BTC"),
    sample!("celsius", "celsius-deposit.csv", "deposit", "BTC"),
    sample!("changelly", "changelly-buy.csv", "buy", "BTC"),
    sample!("changetip", "changetip_user=example.csv", "deposit", "BTC"),
    sample!("circle", "circle-buy.csv", "buy", "BTC"),
    sample!("coinbase", "coinbase-buy.csv", "buy", "BTC"),
    sample!("coinbase", "coinbase-sell.csv", "sell", "BTC"),
    sample!("coinbasepro", "coinbasepro-buy.csv", "buy", "BTC"),
    sample!("coincorner", "coincorner-deposit.csv", "deposit", "BTC"),
    sample!("coinlist", "coinlist-deposit.csv", "deposit", "BTC"),
    sample!("coinmetro", "coinmetro-deposit.csv", "deposit", "BTC"),
    sample!("coinomi", "coinomi-deposit.csv", "deposit", "BTC"),
    sample!("cointracker", "cointracker-deposit.csv", "deposit", "BTC"),
    sample!("defitaxes", "defitaxes-deposit.csv", "deposit", "ETH"),
    sample!(
        "deribit",
        "transaction_log-123-BTC-history.csv",
        "deposit",
        "BTC"
    ),
    sample!("electrum", "electrum_BTC.csv", "withdrawal", "BTC"),
    sample!("eternl", "eternl-deposit.csv", "deposit", "ADA"),
    sample!("etherscan", "etherscan-deposit.csv", "deposit", "ETH"),
    sample!("exodus", "exodus-withdrawal.csv", "withdrawal", "ETH"),
    sample!("fatstx", "fatstx-deposit.csv", "deposit", "STX"),
    sample!("gatehub", "gatehub-deposit.csv", "deposit", "XRP"),
    sample!("gateio", "gateio-deposit.csv", "deposit", "BTC"),
    sample!("handcash", "handcash-withdrawal.csv", "withdrawal", "BSV"),
    sample!("helium", "helium-mining.csv", "mining", "HNT"),
    sample!("koinly", "koinly-deposit.csv", "deposit", "BTC"),
    sample!("koinly", "koinly-income.csv", "income", "ETH"),
    sample!("kucoin", "kucoin-buy.csv", "buy", "BTC"),
    sample!("kucoin", "kucoin-sell.csv", "sell", "BTC"),
    sample!("mymonero", "mymonero-deposit.csv", "deposit", "XMR"),
    sample!("nault", "nault-deposit.csv", "deposit", "XNO"),
    sample!("neonwallet", "neonwallet-deposit.csv", "deposit", "NEO"),
    sample!("nexo", "nexo-interest.csv", "interest", "ETH"),
    sample!("okx", "okx-deposit.csv", "deposit", "BTC"),
    sample!("paypal", "paypal-buy.csv", "buy", "BTC"),
    sample!("poloniex", "poloniex-buy.csv", "buy", "BTC"),
    sample!("poloniex", "poloniex-withdrawal.csv", "withdrawal", "BTC"),
    sample!("qtrade", "qtrade-sell.csv", "sell", "BTC"),
    sample!("qtwallet", "qtwallet-deposit.csv", "deposit", "BTC"),
    sample!("revolut", "revolut-buy.csv", "buy", "BTC"),
    sample!("robinhood", "robinhood-withdrawal.csv", "withdrawal", "BTC"),
    sample!(
        "snowtrace",
        "snowtrace-withdrawal.csv",
        "withdrawal",
        "AVAX"
    ),
    sample!("staketax", "staketax-deposit.csv", "deposit", "ATOM"),
    sample!(
        "subscan",
        "polkadot-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.csv",
        "withdrawal",
        "DOT"
    ),
    sample!("swissborg", "swissborg-deposit.csv", "deposit", "BTC"),
    sample!("trezor", "history_BTC.csv", "withdrawal", "BTC"),
    sample!("trezorsuite", "trezorsuite-deposit.csv", "deposit", "BTC"),
    sample!("uphold", "uphold-deposit.csv", "deposit", "BTC"),
    sample!("volt", "volt-withdrawal.csv", "withdrawal", "BTC"),
    sample!("voyager", "voyager-deposit.csv", "deposit", "BTC"),
    sample!("wirex", "wirex-deposit.csv", "deposit", "BTC"),
    sample!("yoroi", "yoroi-withdrawal.csv", "withdrawal", "ADA"),
    sample!("zelcore", "zelcore-deposit.csv", "deposit", "KDA"),
    sample!("zerion", "zerion-income.csv", "income", "ETH"),
];
