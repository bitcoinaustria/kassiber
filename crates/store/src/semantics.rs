//! One-shot projection invalidation. Authored evidence and retained journals
//! are untouched; audit insertion and invalidation commit together.
use crate::{layout::python_value, map_sqlite_error, Error, ErrorKind, Result};
use kassiber_pyjson::{dumps, Key, Options, Value as PyValue};
use rusqlite::{Connection, TransactionBehavior};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const WAGES: &str = "lower(trim(coalesce(kind, ''))) = 'wages'";
const PARTIAL_PAYOUT: &str = "custody-partial-payout-pricing-v1";
const ADOPTION: &str = "journal-calculation-semantics-adoption-v1";
pub(crate) const WALLET_DISPOSAL_SLICES: &str = "at-wallet-disposal-slices-v1";
const OUTFLOW: &str = "at-outflow-consumed-regime-v2";
const LEGACY_PAIR_FEE: &str = "custody-legacy-pair-fee-review-v1";
const SAME_TIME_ORDER: &str = "same-time-source-order-v1";
const PRICE_CURRENCY: &str = "price-currency-mismatch-hold-v1";
const BARK_ONCHAIN_SETTLEMENT: &str = "bark-onchain-settlement-v1";
const BINANCE_ONCHAIN_SCOPE: &str = "binance-onchain-scope-v1";
/// An active Binance BTC deposit or withdrawal of profile `?1` on the `BTC`
/// rail (`network` `BTC`): `kassiber_custody::evidence::binance_bitcoin_rail`
/// scopes it to mainnet since 2026-11-30, and a 64-character `txId` outside
/// an internal `transferType` gives it a chain identity. Earlier builds
/// booked one naming its txid as a disposal and a new buy and held every
/// other one for its unscoped network.
const BINANCE_ONCHAIN_ROW_SQL: &str = "(EXISTS (SELECT 1 FROM wallets w \
    WHERE lower(trim(coalesce(w.kind, ''))) = 'binance') \
    AND EXISTS (SELECT 1 FROM transactions t \
    WHERE t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND t.wallet_id IN (SELECT w.id FROM wallets w WHERE lower(trim(coalesce(w.kind, ''))) = 'binance') \
      AND upper(trim(coalesce(t.asset, ''))) = 'BTC' \
      AND json_valid(t.raw_json) \
      AND json_type(t.raw_json) = 'object' \
      AND json_extract(t.raw_json, '$.network') = 'BTC'))";
const BINANCE_BITCOIN_RAILS: &str = "binance-bitcoin-rails-v1";
/// An active Binance BTC deposit or withdrawal of profile `?1` on the
/// `SEGWITBTC` or `LIGHTNING` rail, or naming a `txId` but no rail, since
/// 2026-12-01:
/// `SEGWITBTC` books like `BTC` (`BINANCE_ONCHAIN_ROW_SQL`), `LIGHTNING` on
/// mainnet without a chain identity, and a row naming no rail never gets a
/// chain identity (`kassiber_custody::evidence::binance_chain_rail`).
/// Earlier builds held the first two for their unscoped network and gave
/// the last a chain identity from its txid. A book `binance-onchain-scope-v1`
/// already rebuilt is selected again by this name.
const BINANCE_BITCOIN_RAILS_ROW_SQL: &str = "(EXISTS (SELECT 1 FROM wallets w \
    WHERE lower(trim(coalesce(w.kind, ''))) = 'binance') \
    AND EXISTS (SELECT 1 FROM transactions t \
    WHERE t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND t.wallet_id IN (SELECT w.id FROM wallets w WHERE lower(trim(coalesce(w.kind, ''))) = 'binance') \
      AND upper(trim(coalesce(t.asset, ''))) = 'BTC' \
      AND json_valid(t.raw_json) \
      AND json_type(t.raw_json) = 'object' \
      AND (json_extract(t.raw_json, '$.network') IN ('SEGWITBTC', 'LIGHTNING') \
        OR (coalesce(json_extract(t.raw_json, '$.network'), '') = '' \
          AND json_type(t.raw_json, '$.txId') IS NOT NULL))))";
const EXCHANGE_AMOUNT_TIME: &str = "exchange-amount-time-v1";
const COINBASE_NETWORK_SCOPE: &str = "coinbase-network-scope-v1";
/// An active Coinbase BTC row of profile `?1` keeping Coinbase's `network`
/// object, or naming a Coinbase user, account or email address as its
/// counterparty. Since 2026-12-01 custody scopes a row whose object names
/// the `bitcoin` network to mainnet
/// (`kassiber_custody::evidence::coinbase_bitcoin_rail`), reads its chain
/// transaction from `network.hash` (`coinbase_on_chain`), and treats a move
/// inside Coinbase as off chain (`coinbase_internal`). Earlier builds held
/// every row keeping the object for its unscoped network and let a send to
/// another Coinbase user match a chain receipt by amount and time. It also
/// selects every active Coinbase deposit or withdrawal (any asset) whose
/// stored `status` is not `completed` or that states a network fee: custody
/// holds a row an earlier build stored unsettled or with its fee inside the
/// amount (`coinbase_movement_repair_required`) until a re-sync or an
/// exclusion, where those builds booked it.
const COINBASE_NETWORK_ROW_SQL: &str = "(EXISTS (SELECT 1 FROM wallets w \
    WHERE lower(trim(coalesce(w.kind, ''))) = 'coinbase') \
    AND EXISTS (SELECT 1 FROM transactions t \
    WHERE t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND t.wallet_id IN (SELECT w.id FROM wallets w WHERE lower(trim(coalesce(w.kind, ''))) = 'coinbase') \
      AND json_valid(t.raw_json) \
      AND json_type(t.raw_json) = 'object' \
      AND ((upper(trim(coalesce(t.asset, ''))) = 'BTC' \
          AND (json_type(t.raw_json, '$.network') = 'object' \
            OR lower(trim(coalesce(json_extract(t.raw_json, '$.to.resource'), ''))) IN ('user', 'account', 'email') \
            OR lower(trim(coalesce(json_extract(t.raw_json, '$.from.resource'), ''))) IN ('user', 'account', 'email'))) \
        OR (lower(trim(coalesce(json_extract(t.raw_json, '$.type'), ''))) IN ('send', 'receive', 'exchange_deposit', 'exchange_withdrawal', 'pro_deposit', 'pro_withdrawal', 'prime_withdrawal') \
          AND (lower(trim(coalesce(json_extract(t.raw_json, '$.status'), ''))) != 'completed' \
            OR json_type(t.raw_json, '$.network.transaction_fee') = 'object')))))";
/// Custodial platform kinds whose movement rows custody links to the
/// owner's wallets (`kassiber_custody::interpretation::platforms::KINDS`; a
/// journals test fails when the lists drift apart).
macro_rules! platform_kinds {
    () => {
        "('21bitcoin','binance','bitcoinde','bitfinex','bitpanda','bitstamp','bitvavo','bullbitcoin','coinbase','coinfinity','coinos','kraken','pocketbitcoin','river','strike','traderepublic')"
    };
}
/// Movement row kinds (`platforms::MOVEMENT_KINDS`), drift-tested the same
/// way.
macro_rules! movement_kinds {
    () => {
        "('', 'deposit', 'receive', 'received', 'send', 'sent', 'transfer', 'transfer_in', 'transfer_out', 'withdraw', 'withdrawal')"
    };
}
/// The SQL list of platform kinds `exchange-amount-time-v1` selects.
#[doc(hidden)]
pub const EXCHANGE_PLATFORM_KINDS_SQL: &str = platform_kinds!();
/// The SQL list of movement kinds `exchange-amount-time-v1` selects.
#[doc(hidden)]
pub const EXCHANGE_MOVEMENT_KINDS_SQL: &str = movement_kinds!();
/// An active BTC row of any wallet of profile `?1` that its own backend
/// observed.
macro_rules! observed_btc_row {
    () => {
        "EXISTS (SELECT 1 FROM chain_observation_provenance c \
    JOIN transactions o ON o.id = c.transaction_id \
    WHERE c.profile_id = ?1 \
      AND o.profile_id = ?1 \
      AND o.excluded = 0 \
      AND upper(trim(coalesce(o.asset, ''))) = 'BTC')"
    };
}
/// Profile `?1` holds an active BTC movement row (deposit, withdrawal, send,
/// receive, transfer, or no kind) of a custodial platform without a txid (no
/// typed txid, no 64-character `txid` or `txId` in its raw JSON; custody's
/// `amount_time::names_txid` refuses every row naming one, well-formed or
/// not, so this selection stays at least as wide as the matcher) and an
/// active BTC row of any wallet that its wallet's own backend observed:
/// since 2026-12-01 custody may link the two by exact amount and
/// time, where earlier builds booked a disposal and a new acquisition.
const EXCHANGE_AMOUNT_TIME_ROW_SQL: &str = concat!(
    "(EXISTS (SELECT 1 FROM transactions t \
    WHERE t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND t.wallet_id IN (SELECT w.id FROM wallets w WHERE lower(trim(coalesce(w.kind, ''))) IN ",
    platform_kinds!(),
    ") AND upper(trim(coalesce(t.asset, ''))) = 'BTC' \
      AND lower(trim(coalesce(t.kind, ''))) IN ",
    movement_kinds!(),
    " AND lower(trim(coalesce(t.external_id_kind, ''))) != 'txid' \
      AND (NOT json_valid(t.raw_json) \
        OR json_type(t.raw_json) != 'object' \
        OR (length(trim(coalesce(json_extract(t.raw_json, '$.txid'), ''))) != 64 \
          AND length(trim(coalesce(json_extract(t.raw_json, '$.txId'), ''))) != 64))) \
    AND ",
    observed_btc_row!(),
    ")"
);
const EXCHANGE_LINK_HARDENING: &str = "exchange-link-hardening-v1";
/// Profile `?1` holds an active BTC row of a custodial platform wallet, of
/// any kind and with or without a txid, beside an observed BTC row (as
/// above). Since 2026-12-01 both automatic exchange rules use one platform
/// registry (a txid row of every platform kind may link exactly), gate
/// exact links by movement kind and typed rail, veto a counterpart the
/// named address contradicts (a payout a foreign output of the batch
/// provably received is a plain disposal), never pair a replaced receipt,
/// widen the window of a row known only to the day, and link fee-inclusive
/// and split withdrawals. Books `exchange-amount-time-v1` already rebuilt
/// rebuild once more. The selection is wider than the matchers (a sale row
/// that a former exact link now refuses is selected too).
const EXCHANGE_LINK_HARDENING_ROW_SQL: &str = concat!(
    "(EXISTS (SELECT 1 FROM transactions t \
    WHERE t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND t.wallet_id IN (SELECT w.id FROM wallets w WHERE lower(trim(coalesce(w.kind, ''))) IN ",
    platform_kinds!(),
    ") AND upper(trim(coalesce(t.asset, ''))) = 'BTC') \
    AND ",
    observed_btc_row!(),
    ")"
);
const EXCHANGE_RECORDED_COUNTERPART: &str = "exchange-recorded-counterpart-v1";
/// Profile `?1` holds an active BTC movement row of a custodial platform,
/// with or without a txid, beside an active BTC row of another wallet that
/// no backend observed and that could be its recorded counterpart: of the
/// other direction and the same principal, another platform's row or a row
/// that names a txid (typed, or a raw field that mentions a txid, hash or
/// transaction), never a CoinTracking or Blockpit row. Since 2026-12-01 custody links such a record as the platform row's
/// counterpart (`exchange_recorded_counterpart`) where earlier builds
/// booked a disposal and a new acquisition. The selection is wider than the
/// matcher (the actual txids and times are not compared).
///
/// A correlated scan of the other wallets for every row is quadratic even
/// on a book with just one imported wallet. Count candidates of matching
/// principal once per partition. Subtract the same direction and the same
/// wallet, adding their intersection back since we subtracted it twice.
/// Keep all rows until after the windows, including non-platform receipts.
const EXCHANGE_RECORDED_COUNTERPART_ROW_SQL: &str = concat!(
    "(EXISTS (SELECT 1 FROM wallets w WHERE lower(trim(coalesce(w.kind, ''))) IN ",
    platform_kinds!(),
    ") AND EXISTS (WITH active AS (\
       SELECT t.wallet_id, lower(trim(coalesce(t.direction, ''))) AS direction, \
              CASE WHEN lower(trim(coalesce(t.direction, ''))) = 'outbound' \
                  AND coalesce(t.amount_includes_fee, 0) != 0 \
                THEN t.amount - coalesce(t.fee, 0) ELSE t.amount END AS principal, \
              lower(trim(coalesce(w.kind, ''))) IN ",
    platform_kinds!(),
    " AND lower(trim(coalesce(t.kind, ''))) IN ",
    movement_kinds!(),
    " AS movement, \
       CASE WHEN lower(trim(coalesce(w.kind, ''))) NOT IN ('cointracking', 'blockpit') \
         AND (lower(trim(coalesce(w.kind, ''))) IN ",
    platform_kinds!(),
    " OR lower(trim(coalesce(t.external_id_kind, ''))) = 'txid' \
           OR instr(lower(coalesce(t.raw_json, '')), 'tx') > 0 \
           OR instr(lower(coalesce(t.raw_json, '')), 'transaction') > 0 \
           OR instr(lower(coalesce(t.raw_json, '')), 'hash') > 0) \
         AND NOT EXISTS (SELECT 1 FROM chain_observation_provenance c \
           WHERE c.transaction_id = t.id) THEN 1 ELSE 0 END AS candidate \
       FROM transactions t JOIN wallets w ON w.id = t.wallet_id \
       WHERE t.profile_id = ?1 AND t.excluded = 0 \
         AND upper(trim(coalesce(t.asset, ''))) = 'BTC'\
     ), paired AS (\
       SELECT movement, \
           sum(candidate) OVER (PARTITION BY principal) \
         - sum(candidate) OVER (PARTITION BY principal, direction) \
         - sum(candidate) OVER (PARTITION BY principal, wallet_id) \
         + sum(candidate) OVER (PARTITION BY principal, direction, wallet_id) AS others \
       FROM active WHERE principal IS NOT NULL\
     ) SELECT 1 FROM paired WHERE movement AND others > 0))"
);
const EXCHANGE_LIGHTNING_HASH: &str = "exchange-lightning-hash-v1";
/// Since 2026-12-05 the Bark sync's on-chain rows link under the exchange
/// rules (`kassiber_custody::interpretation::bark`, `counterpart`): an own
/// wallet funding the Bark `onchain-receive`, a Bark send split across own
/// wallets or paying several outputs of one, and Bark to or from a platform
/// or a file-imported own wallet. Earlier builds held them all.
pub(crate) const SAME_WALLET_HISTORY: &str = "same-wallet-history-v1";
/// An active row of a wallet filled from a file in profile `?1` whose txid,
/// direction and asset another on-chain wallet of the book holds too. The
/// journal processing compares the amounts and whole histories
/// (`kassiber_journals::prebuild::same_wallet`).
const SAME_WALLET_ROW_SQL: &str = "EXISTS (SELECT 1 FROM transactions t \
    JOIN wallets w ON w.id = t.wallet_id AND w.kind IN ('wasabi','custom','ledgerlive') \
    JOIN transactions o ON o.profile_id = t.profile_id AND o.external_id = t.external_id \
      AND o.direction = t.direction AND o.asset = t.asset AND o.wallet_id <> t.wallet_id AND o.excluded = 0 \
    JOIN wallets v ON v.id = o.wallet_id AND v.kind IN \
      ('wasabi','custom','ledgerlive','descriptor','xpub','address','silent-payment','samourai') \
    WHERE t.profile_id = ?1 AND t.excluded = 0 AND length(t.external_id) = 64)";
const BARK_CUSTODY_PARITY: &str = "bark-custody-parity-v1";
/// Profile `?1` holds an active BTC row of a custodial platform naming a
/// 64-character payment hash that an active row of another wallet names
/// too: since 2026-12-01 custody links a platform's Lightning payout or
/// deposit to the owner's Lightning wallet by that hash
/// (`kassiber_custody` `exchange_lightning`), where earlier builds booked a
/// disposal and a new acquisition. Wider than the matcher (any hash source,
/// kind or amount), never narrower.
const EXCHANGE_LIGHTNING_HASH_ROW_SQL: &str = concat!(
    "EXISTS (SELECT 1 FROM transactions t \
    WHERE t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND t.wallet_id IN (SELECT w.id FROM wallets w WHERE lower(trim(coalesce(w.kind, ''))) IN ",
    platform_kinds!(),
    ") AND upper(trim(coalesce(t.asset, ''))) = 'BTC' \
      AND length(trim(coalesce(t.payment_hash, ''))) = 64 \
      AND EXISTS (SELECT 1 FROM transactions o \
        WHERE o.profile_id = ?1 \
          AND o.excluded = 0 \
          AND o.wallet_id != t.wallet_id \
          AND lower(trim(coalesce(o.payment_hash, ''))) = lower(trim(t.payment_hash))))"
);
pub(crate) const OWN_LIGHTNING_HASH: &str = "own-lightning-hash-v1";
/// Profile `?1` holds active BTC rows of two wallets naming one 64-character
/// payment hash: since 2026-12-05 custody links one of the owner's Lightning
/// wallets paying another's invoice by that hash (`kassiber_custody`
/// `exchange_lightning`), where earlier builds booked a disposal and a new
/// acquisition, and a BTCPay ledger or Bark row lends the hash an adapter's
/// authority only when the loader binds it to the sync's own records. Wider
/// than the matcher (any wallet kind, hash source, direction or amount),
/// never narrower; grouped so a book with many hashes is read once.
const OWN_LIGHTNING_HASH_ROW_SQL: &str = "EXISTS (SELECT 1 FROM transactions t \
    WHERE t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND upper(trim(coalesce(t.asset, ''))) = 'BTC' \
      AND length(trim(coalesce(t.payment_hash, ''))) = 64 \
    GROUP BY lower(trim(t.payment_hash)) \
    HAVING COUNT(DISTINCT t.wallet_id) > 1)";
const PLATFORM_LIGHTNING_OFF_CHAIN: &str = "platform-lightning-off-chain-v1";
/// Profile `?1` holds an active BTC row of a custodial platform (or a
/// `custom` wallet, which an exchange binding can make River) whose raw
/// object mentions Lightning or an internal move, or that names a payment
/// hash: since 2026-12-06 custody keeps Strike and River Lightning rows and
/// platform rows on a `lightning` or `internal` network without a typed
/// txid off chain (`kassiber_custody` `evidence::off_chain_rail`), where
/// earlier builds gave them a chain identity from their hash column. Wider
/// than the rule (any direction, amount or hash), never narrower.
const PLATFORM_LIGHTNING_OFF_CHAIN_ROW_SQL: &str = concat!(
    "EXISTS (SELECT 1 FROM transactions t \
    WHERE t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND t.wallet_id IN (SELECT w.id FROM wallets w WHERE lower(trim(coalesce(w.kind, ''))) = 'custom' \
        OR lower(trim(coalesce(w.kind, ''))) IN ",
    platform_kinds!(),
    ") AND upper(trim(coalesce(t.asset, ''))) = 'BTC' \
      AND (instr(lower(coalesce(t.raw_json, '')), 'lightning') > 0 \
        OR instr(lower(coalesce(t.raw_json, '')), 'internal') > 0 \
        OR length(trim(coalesce(t.payment_hash, ''))) > 0))"
);
const BTCPAY_CHAIN_LINKS: &str = "btcpay-chain-links-v1";
/// Profile `?1` holds an active row of a BTCPay on-chain wallet source (a
/// `custom` wallet whose config names `sync_source = btcpay`, not the Bark
/// wallet) naming a 64-character txid that an active row of another wallet
/// names too, as its external id or anywhere in its raw object. Since
/// 2026-12-05 custody holds such a send no rule links
/// (`kassiber_custody` `btcpay_chain`), where earlier builds booked a
/// disposal beside the other wallets' receipts. Wider than the rule (either
/// direction, any fee, txids compared as text), never narrower.
const BTCPAY_CHAIN_LINKS_ROW_SQL: &str = "(EXISTS (SELECT 1 FROM wallets w \
    WHERE lower(trim(coalesce(w.kind, ''))) = 'custom' \
      AND (CASE WHEN json_valid(w.config_json) AND json_type(w.config_json) = 'object' \
        THEN lower(trim(coalesce(json_extract(w.config_json, '$.sync_source'), ''))) = 'btcpay' \
          AND upper(replace(trim(coalesce(json_extract(w.config_json, '$.payment_method_id'), '')), '_', '-')) != 'BTC-ARK' \
        ELSE 0 END)) \
    AND EXISTS (SELECT 1 FROM transactions t \
    WHERE t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND t.wallet_id IN (SELECT w.id FROM wallets w \
        WHERE lower(trim(coalesce(w.kind, ''))) = 'custom' \
          AND (CASE WHEN json_valid(w.config_json) AND json_type(w.config_json) = 'object' \
            THEN lower(trim(coalesce(json_extract(w.config_json, '$.sync_source'), ''))) = 'btcpay' \
              AND upper(replace(trim(coalesce(json_extract(w.config_json, '$.payment_method_id'), '')), '_', '-')) != 'BTC-ARK' \
            ELSE 0 END)) \
      AND upper(trim(coalesce(t.asset, ''))) = 'BTC' \
      AND length(trim(coalesce(t.external_id, ''))) = 64 \
      AND EXISTS (SELECT 1 FROM transactions o \
        WHERE o.profile_id = ?1 \
          AND o.excluded = 0 \
          AND o.wallet_id != t.wallet_id \
          AND (lower(trim(coalesce(o.external_id, ''))) = lower(trim(t.external_id)) \
            OR instr(lower(coalesce(o.raw_json, '')), lower(trim(t.external_id))) > 0))))";
const BARK_ACTIVE_ONCHAIN_ROW_SQL: &str = "EXISTS (SELECT 1 FROM transactions t \
    WHERE t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND json_valid(t.raw_json) \
      AND json_type(t.raw_json) = 'object' \
      AND lower(trim(coalesce(json_extract(t.raw_json, '$.source'), ''))) = 'btcpay_bark_wallet' \
      AND lower(trim(coalesce(json_extract(t.raw_json, '$.part'), ''))) = 'principal' \
      AND lower(trim(coalesce(json_extract(t.raw_json, '$.kind'), ''))) IN ('send-onchain', 'offboard', 'onchain-send', 'onchain-receive') \
      AND length(trim(coalesce(json_extract(t.raw_json, '$.transaction_hash'), ''))) = 64)";
const RESIDUAL_NETWORK_FEE: &str = "reviewed-residual-network-fee-v1";
/// Profile `?1` holds an active custody component with a fee leg the owner
/// attested (`reviewed_residual:network_fee`: a guided gap bridge's
/// `classify_residual network_fee`, or a pair's attested shortfall) beside a
/// source leg anchored to an active row that records a miner fee. Since
/// 2026-12-07 the tax projection books that attested fee in addition to the
/// row's own miner fee, where earlier builds booked it in place of the miner
/// fee and left the miner fee in the source wallet. Wider than the rule (any
/// asset, fee amount or component state of the legs), never narrower.
const RESIDUAL_NETWORK_FEE_ROW_SQL: &str = "EXISTS (SELECT 1 FROM custody_components c \
    JOIN custody_component_legs f ON f.component_id = c.id \
    JOIN custody_component_legs s ON s.component_id = c.id \
    JOIN transactions t ON t.id = coalesce(s.transaction_id, s.anchor_transaction_id) \
    WHERE c.profile_id = ?1 \
      AND c.state = 'active' \
      AND f.role = 'fee' \
      AND f.notes = 'reviewed_residual:network_fee' \
      AND s.role = 'source' \
      AND t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND coalesce(t.fee, 0) != 0)";
const STORED_TOTAL_PRICES: &str = "stored-total-prices-v1";
/// Profile `?1` holds an active row whose stored total sets another price than
/// earlier builds took. Since 2026-12-25 a total alone is the value of what a
/// send moved, where they divided it by the whole debit; and an exchange's
/// execution takes its total, which holds the fee, where they took the market
/// rate stored beside it. Both price the amount without the fee, or the fee of
/// a row that is only a fee.
const STORED_TOTAL_PRICES_ROW_SQL: &str = "EXISTS (SELECT 1 FROM transactions t \
    WHERE t.profile_id = ?1 \
      AND t.excluded = 0 \
      AND (t.fiat_value IS NOT NULL OR coalesce(t.fiat_value_exact, '') != '') \
      AND ((lower(trim(coalesce(t.direction, ''))) = 'outbound' \
          AND coalesce(t.fee, 0) != 0 \
          AND coalesce(t.amount_includes_fee, 0) != 0 \
          AND t.amount != t.fee \
          AND t.fiat_rate IS NULL \
          AND coalesce(t.fiat_rate_exact, '') = '') \
        OR (t.pricing_source_kind = 'exchange_execution' \
          AND t.fiat_rate IS NOT NULL \
          AND abs(t.fiat_value - t.fiat_rate * (CASE \
            WHEN lower(trim(coalesce(t.direction, ''))) != 'outbound' THEN t.amount \
            WHEN t.amount = 0 THEN coalesce(t.fee, 0) \
            WHEN coalesce(t.amount_includes_fee, 0) != 0 AND t.amount != coalesce(t.fee, 0) \
              THEN t.amount - coalesce(t.fee, 0) \
            ELSE t.amount END) / 100000000000.0) >= 0.005)))";
const EXCHANGE_TXID_DECISION_SQL: &str = "EXISTS (SELECT 1 FROM journal_custody_decisions d \
    WHERE d.profile_id = ?1 \
      AND d.state = 'internal_verified' \
      AND d.reason = 'exchange_txid_exact')";
/// The semantics version that holds a price stored in another currency than
/// the book's.
const PRICE_CURRENCY_REQUIRED: i64 = 10;
/// The semantics version that orders same-time rows by their source order.
const SAME_TIME_ORDER_REQUIRED: i64 = 8;
/// The semantics version that includes the legacy pair fee blocker; an
/// older writer stamping the Austrian version 2 lacks it.
const LEGACY_PAIR_FEE_REQUIRED: i64 = 7;
const RATE_AGE_REQUIRED: i64 = 11;
/// Python's `JOURNAL_CALCULATION_SEMANTICS_VERSION`: main's Austrian outflow
/// regime (2), 8f's import identities and legacy pair fee blocker (3 to 7),
/// the same-time source order (8), the price-currency hold (10) and the
/// cached-rate age limit (11). Retained journals are current only when
/// stamped with exactly this.
pub const JOURNAL_CALCULATION_SEMANTICS_VERSION: i64 = 11;

/// Compatibility shared by all retained-journal readers.
pub fn compatible(required: i64, built: i64) -> bool {
    required == 0 || (built == JOURNAL_CALCULATION_SEMANTICS_VERSION && built >= required)
}

/// SQL equivalent for internal profile aliases, never user-supplied SQL.
pub fn current_sql(profile: &str) -> String {
    format!("({profile}.required_journal_semantics_version=0 OR ({profile}.journal_semantics_version={JOURNAL_CALCULATION_SEMANTICS_VERSION} AND {profile}.journal_semantics_version>={profile}.required_journal_semantics_version))")
}

pub fn journal_current(conn: &Connection, profile: &str) -> Result<bool> {
    conn.query_row(
        &format!("SELECT {} FROM profiles p WHERE id=?", current_sql("p")),
        [profile],
        |r| r.get(0),
    )
    .map_err(map_sqlite_error)
}

pub(crate) fn adopt(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    migrate_selected(conn, "adoption", observer)
}

/// Run only after the compatibility pass has established the referenced
/// columns. The order is the order in Python ensure_schema_compat, with the
/// valuation marker after transaction shape normalization.
pub fn migrate(conn: &mut Connection) -> Result<()> {
    migrate_with_observer(conn, &mut |_| Ok(()))
}

pub(crate) fn migrate_with_observer(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    adopt(conn, observer)?;
    migrate_stage(conn, false, observer)?;
    same_time_order(conn, observer)?;
    migrate_stage(conn, true, observer)?;
    partial_payout(conn, observer)?;
    // Python's ensure_schema_compat order: partial payouts, legacy pair
    // fee reviews, then the stored-error credential scrub.
    legacy_pair_fee(conn, observer)?;
    price_currency(conn, observer)?;
    bark_onchain_settlement(conn, observer)?;
    binance_onchain_scope(conn, observer)?;
    binance_bitcoin_rails(conn, observer)?;
    rate_window(conn, observer)?;
    exchange_amount_time(conn, observer)?;
    exchange_link_hardening(conn, observer)?;
    exchange_recorded_counterpart(conn, observer)?;
    crate::fee_reading::migrate(conn, observer)?;
    coinbase_network_scope(conn, observer)?;
    exchange_lightning_hash(conn, observer)?;
    btcpay_chain_links(conn, observer)?;
    platform_lightning_off_chain(conn, observer)?;
    own_lightning_hash(conn, observer)?;
    bark_custody_parity(conn, observer)?;
    residual_network_fee(conn, observer)?;
    stored_total_prices(conn, observer)?;
    shared_transactions(conn, observer)?;
    same_wallets(conn, observer)?;
    customer_payments(conn, observer)?;
    crate::stored_errors::migrate(conn, observer)
}

/// The valuation migration belongs after the msat/transaction shape repair;
/// the other four markers precede it in Python's compatibility pass.
pub(crate) fn migrate_stage(
    conn: &mut Connection,
    valuation_stage: bool,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    migrate_selected(
        conn,
        if valuation_stage {
            "valuation"
        } else {
            "ordinary"
        },
        observer,
    )
}

fn migrate_selected(
    conn: &mut Connection,
    stage: &str,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let migrations: Vec<Value> = serde_json::from_str(include_str!("../fixtures/semantics.json"))
        .expect("semantic manifest");
    for migration in migrations {
        let name = migration["name"].as_str().expect("migration name");
        if name == PARTIAL_PAYOUT {
            continue;
        }
        let selected_stage = if name == ADOPTION {
            "adoption"
        } else if name == "at-acquisition-valuation-support-v1" {
            "valuation"
        } else {
            "ordinary"
        };
        if stage != selected_stage {
            continue;
        }
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(map_sqlite_error)?;
        let applied: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM schema_migration_audits WHERE migration_name=?)",
                [name],
                |r| r.get(0),
            )
            .map_err(map_sqlite_error)?;
        if applied {
            continue;
        }
        let affected = migration["affected"].as_str().map(str::to_owned).unwrap_or_else(|| format!("EXISTS(SELECT 1 FROM transactions transaction_row WHERE transaction_row.profile_id=profiles.id AND {WAGES})"));
        let count: i64 = tx
            .query_row(
                &format!("SELECT COUNT(*) FROM profiles WHERE {affected}"),
                [],
                |r| r.get(0),
            )
            .map_err(map_sqlite_error)?;
        if name == WALLET_DISPOSAL_SLICES
            && count == 0
            && !tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM profiles WHERE lower(trim(tax_country)) = 'at')",
                    [],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(map_sqlite_error)?
        {
            continue;
        }
        let mut impact = migration["impact"].clone();
        let valuation = name == "at-acquisition-valuation-support-v1";
        let impact_json = if valuation {
            // This migration uses json.dumps defaults, including dict order.
            let fields = vec![
                (Key::Str("schema_version".into()), PyValue::Int(1.into())),
                (
                    Key::Str("affected_profile_count".into()),
                    PyValue::Int(count.into()),
                ),
                (
                    Key::Str("explanation".into()),
                    python_value(&impact["explanation"]),
                ),
            ];
            dumps(&PyValue::Dict(fields), &Options::default())
        } else if name == ADOPTION || name == OUTFLOW {
            impact["affected_profile_count"] = count.into();
            dumps(
                &python_value(&impact),
                &if name == OUTFLOW {
                    Options::default().sort_keys(true)
                } else {
                    Options::default().sort_keys(true).compact()
                },
            )
        } else {
            impact["changes"][0]["affected_profile_count"] = count.into();
            if name == "wages-acquisition-semantics-v1" {
                let transactions: i64 = tx
                    .query_row(
                        &format!("SELECT COUNT(*) FROM transactions WHERE {WAGES}"),
                        [],
                        |r| r.get(0),
                    )
                    .map_err(map_sqlite_error)?;
                impact["changes"][0]["affected_transaction_count"] = transactions.into();
            }
            dumps(
                &python_value(&impact),
                &Options::default().sort_keys(true).compact(),
            )
        }
        .map_err(|_| Error::new(ErrorKind::Validation, "invalid migration audit JSON"))?;
        observer(&format!("{name}.before_audit"))?;
        let inserted = tx.execute("INSERT OR IGNORE INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES(?1,?1,1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'))", [name, &impact_json]).map_err(map_sqlite_error)?;
        observer(&format!("{name}.after_audit"))?;
        if inserted != 0 {
            let required = if name == OUTFLOW { 2 } else { 1 };
            let invalidate = if name == ADOPTION {
                ""
            } else {
                "last_processed_at=NULL,last_processed_tx_count=0,journal_input_version=journal_input_version+1,ownership_review_counts_json=NULL,"
            };
            tx.execute(&format!("UPDATE profiles SET {invalidate}required_journal_semantics_version=MAX(required_journal_semantics_version,{required}) WHERE {affected}"), []).map_err(map_sqlite_error)?;
        }
        observer(&format!("{name}.before_commit"))?;
        tx.commit().map_err(map_sqlite_error)?;
        observer(&format!("{name}.after_commit"))?;
    }
    Ok(())
}

/// Python runs this after authored memberships and transaction shapes are ready.
pub(crate) fn partial_payout(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sqlite_error)?;
    if tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM schema_migration_audits WHERE migration_name=?)",
            [PARTIAL_PAYOUT],
            |r| r.get::<_, bool>(0),
        )
        .map_err(map_sqlite_error)?
    {
        return Ok(());
    }
    // Match list_payout_review_records: effective memberships, both legs, then
    // last term in Python's order per legacy review identity. A source anchor
    // is evidence, so a missing transaction must not silently disappear.
    let mut reviews = BTreeMap::new();
    {
        let mut statement = tx.prepare("SELECT term.profile_id,term.legacy_source_id,
            term.reviewed_source_amount_msat,t.amount,t.fee,t.direction,t.amount_includes_fee
            FROM custody_component_economic_terms term
            JOIN custody_components c ON c.id=term.component_id
            JOIN custody_component_legs source ON source.id=term.source_leg_id
            JOIN custody_component_legs target ON target.id=term.target_leg_id
            LEFT JOIN transactions t ON t.id=COALESCE(source.anchor_transaction_id,source.transaction_id)
            WHERE term.term_kind='direct_swap_payout' AND term.component_id IN
              (SELECT component_id FROM custody_component_transaction_memberships WHERE profile_id=term.profile_id)
            ORDER BY term.created_at DESC,term.component_id,term.ordinal").map_err(map_sqlite_error)?;
        let rows = statement
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                    r.get::<_, String>(5)?,
                    r.get::<_, bool>(6)?,
                ))
            })
            .map_err(map_sqlite_error)?;
        for row in rows {
            let (profile, review, reviewed, amount, fee, direction, included) =
                row.map_err(map_sqlite_error)?;
            let principal = i128::from(amount)
                - if included && direction.trim().eq_ignore_ascii_case("outbound") {
                    i128::from(fee)
                } else {
                    0
                };
            let reviewed = i128::from(reviewed.unwrap_or(amount));
            reviews.insert((profile, review), reviewed > 0 && reviewed < principal);
        }
    }
    let affected: BTreeSet<_> = reviews
        .into_iter()
        .filter_map(|((profile, _), partial)| partial.then_some(profile))
        .collect();
    let impact = crate::layout::python_value(&serde_json::json!({
        "schema_version":1, "migration":PARTIAL_PAYOUT, "affected_profile_count":affected.len(),
    }));
    let impact = dumps(&impact, &Options::default().sort_keys(true))
        .map_err(|_| Error::new(ErrorKind::Validation, "invalid migration audit JSON"))?;
    observer(&format!("{PARTIAL_PAYOUT}.before_audit"))?;
    tx.execute("INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES(?1,?1,1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'))", [PARTIAL_PAYOUT, &impact]).map_err(map_sqlite_error)?;
    observer(&format!("{PARTIAL_PAYOUT}.after_audit"))?;
    for profile in affected {
        tx.execute("UPDATE profiles SET last_processed_at=NULL,last_processed_tx_count=0,journal_input_version=journal_input_version+1,ownership_review_counts_json=NULL,required_journal_semantics_version=MAX(required_journal_semantics_version,1) WHERE id=?", [profile]).map_err(map_sqlite_error)?;
    }
    observer(&format!("{PARTIAL_PAYOUT}.before_commit"))?;
    tx.commit().map_err(map_sqlite_error)?;
    observer(&format!("{PARTIAL_PAYOUT}.after_commit"))
}

/// `_migrate_same_time_order_semantics`: require the source-order version of
/// every processed book, once, keeping its input markers.
pub(crate) fn same_time_order(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    const AFFECTED: &str = "last_processed_at IS NOT NULL OR EXISTS (\n        SELECT 1 FROM journal_entries WHERE profile_id = profiles.id)";
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sqlite_error)?;
    if tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM schema_migration_audits WHERE migration_name=?)",
            [SAME_TIME_ORDER],
            |r| r.get::<_, bool>(0),
        )
        .map_err(map_sqlite_error)?
    {
        return Ok(());
    }
    let count: i64 = tx
        .query_row(
            &format!("SELECT COUNT(*) FROM profiles WHERE {AFFECTED}"),
            [],
            |r| r.get(0),
        )
        .map_err(map_sqlite_error)?;
    let impact = python_value(&serde_json::json!({
        "schema_version": 1, "migration": SAME_TIME_ORDER,
        "affected_profile_count": count,
        "required_journal_semantics_version": SAME_TIME_ORDER_REQUIRED,
    }));
    let impact = dumps(&impact, &Options::default().sort_keys(true))
        .map_err(|_| Error::new(ErrorKind::Validation, "invalid migration audit JSON"))?;
    observer(&format!("{SAME_TIME_ORDER}.before_audit"))?;
    let inserted = tx.execute("INSERT OR IGNORE INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES(?1,?1,1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'))", [SAME_TIME_ORDER, &impact]).map_err(map_sqlite_error)?;
    if inserted != 0 {
        tx.execute(&format!("UPDATE profiles\n        SET required_journal_semantics_version = MAX(required_journal_semantics_version, {SAME_TIME_ORDER_REQUIRED})\n        WHERE {AFFECTED}"), []).map_err(map_sqlite_error)?;
    }
    observer(&format!("{SAME_TIME_ORDER}.before_commit"))?;
    tx.commit().map_err(map_sqlite_error)?;
    observer(&format!("{SAME_TIME_ORDER}.after_commit"))
}

/// `_migrate_price_currency_semantics`: invalidate, once, every processed
/// book with an active priced transaction whose currency is not the book's,
/// and require the version that holds those rows.
pub(crate) fn price_currency(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sqlite_error)?;
    if tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM schema_migration_audits WHERE migration_name=?)",
            [PRICE_CURRENCY],
            |r| r.get::<_, bool>(0),
        )
        .map_err(map_sqlite_error)?
    {
        return Ok(());
    }
    let priced = [
        "fiat_rate_exact",
        "fiat_rate",
        "fiat_value_exact",
        "fiat_value",
    ]
    .map(|column| format!("COALESCE(CAST(t.{column} AS TEXT), '') <> ''"))
    .join(" OR ");
    let affected = format!(
        "(last_processed_at IS NOT NULL OR EXISTS (\n        SELECT 1 FROM journal_entries WHERE profile_id = profiles.id))\n        AND EXISTS (SELECT 1 FROM transactions t WHERE t.profile_id = profiles.id\n            AND t.excluded = 0 AND ({priced}) AND NOT {})",
        crate::price_currency::price_in_book_currency_sql("t")
    );
    let count: i64 = tx
        .query_row(
            &format!("SELECT COUNT(*) FROM profiles WHERE {affected}"),
            [],
            |r| r.get(0),
        )
        .map_err(map_sqlite_error)?;
    let impact = python_value(&serde_json::json!({
        "schema_version": 1, "migration": PRICE_CURRENCY,
        "affected_profile_count": count,
        "required_journal_semantics_version": PRICE_CURRENCY_REQUIRED,
    }));
    let impact = dumps(&impact, &Options::default().sort_keys(true))
        .map_err(|_| Error::new(ErrorKind::Validation, "invalid migration audit JSON"))?;
    observer(&format!("{PRICE_CURRENCY}.before_audit"))?;
    let inserted = tx.execute("INSERT OR IGNORE INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES(?1,?1,1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'))", [PRICE_CURRENCY, &impact]).map_err(map_sqlite_error)?;
    if inserted != 0 {
        tx.execute(&format!("UPDATE profiles SET last_processed_at = NULL,\n        last_processed_tx_count = 0, journal_input_version = journal_input_version + 1,\n        ownership_review_counts_json = NULL,\n        required_journal_semantics_version = MAX(required_journal_semantics_version, {PRICE_CURRENCY_REQUIRED})\n        WHERE {affected}"), []).map_err(map_sqlite_error)?;
    }
    observer(&format!("{PRICE_CURRENCY}.before_commit"))?;
    tx.commit().map_err(map_sqlite_error)?;
    observer(&format!("{PRICE_CURRENCY}.after_commit"))
}

/// One-time invalidation for previously processed books holding active BTCPay
/// Bark on-chain principal rows (`send-onchain`, `offboard`, `onchain-send`,
/// `onchain-receive` with a 64-hex `transaction_hash`). Earlier builds gave
/// those rows no on-chain scope, so they could book without holds and pass
/// freshness checks with double-counted incoming BTC or standalone disposals.
/// Unaffected books are left untouched (no audit row written).
pub(crate) fn bark_onchain_settlement(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let already: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM schema_migration_audits WHERE migration_name=?)",
            [BARK_ONCHAIN_SETTLEMENT],
            |r| r.get(0),
        )
        .map_err(map_sqlite_error)?;
    if already {
        return Ok(());
    }
    let affected = "(last_processed_at IS NOT NULL OR EXISTS (\n        SELECT 1 FROM journal_entries WHERE profile_id = profiles.id))\n        AND (EXISTS (SELECT 1 FROM transactions t WHERE t.profile_id = profiles.id\n            AND t.excluded = 0\n            AND json_valid(t.raw_json)\n            AND json_type(t.raw_json) = 'object'\n            AND lower(trim(coalesce(json_extract(t.raw_json, '$.source'), ''))) = 'btcpay_bark_wallet'\n            AND lower(trim(coalesce(json_extract(t.raw_json, '$.part'), ''))) = 'principal'\n            AND lower(trim(coalesce(json_extract(t.raw_json, '$.kind'), ''))) IN ('send-onchain', 'offboard', 'onchain-send', 'onchain-receive')\n            AND length(trim(coalesce(json_extract(t.raw_json, '$.transaction_hash'), ''))) = 64)\n        OR EXISTS (SELECT 1 FROM journal_custody_decisions d WHERE d.profile_id = profiles.id\n            AND d.state = 'internal_verified'\n            AND d.reason = 'exchange_txid_exact'))";
    let pending: i64 = conn
        .query_row(
            &format!("SELECT COUNT(*) FROM profiles WHERE {affected}"),
            [],
            |r| r.get(0),
        )
        .map_err(map_sqlite_error)?;
    if pending == 0 {
        return Ok(());
    }
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sqlite_error)?;
    if tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM schema_migration_audits WHERE migration_name=?)",
            [BARK_ONCHAIN_SETTLEMENT],
            |r| r.get::<_, bool>(0),
        )
        .map_err(map_sqlite_error)?
    {
        return Ok(());
    }
    let count: i64 = tx
        .query_row(
            &format!("SELECT COUNT(*) FROM profiles WHERE {affected}"),
            [],
            |r| r.get(0),
        )
        .map_err(map_sqlite_error)?;
    if count == 0 {
        return Ok(());
    }
    let impact = python_value(&serde_json::json!({
        "schema_version": 1,
        "migration": BARK_ONCHAIN_SETTLEMENT,
        "affected_profile_count": count,
        "explanation": "Marks previously processed books with active BTCPay Bark on-chain rows stale so journals rebuild with Bark on-chain settlement linking and holds.",
    }));
    let impact = dumps(&impact, &Options::default().sort_keys(true))
        .map_err(|_| Error::new(ErrorKind::Validation, "invalid migration audit JSON"))?;
    observer(&format!("{BARK_ONCHAIN_SETTLEMENT}.before_audit"))?;
    let inserted = tx.execute(
        "INSERT OR IGNORE INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES(?1,?1,1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        [BARK_ONCHAIN_SETTLEMENT, &impact],
    ).map_err(map_sqlite_error)?;
    if inserted != 0 {
        tx.execute(
            &format!(
                "UPDATE profiles SET last_processed_at = NULL,\n        last_processed_tx_count = 0, journal_input_version = journal_input_version + 1,\n        ownership_review_counts_json = NULL\n        WHERE {affected}"
            ),
            [],
        )
        .map_err(map_sqlite_error)?;
    }
    observer(&format!("{BARK_ONCHAIN_SETTLEMENT}.before_commit"))?;
    tx.commit().map_err(map_sqlite_error)?;
    observer(&format!("{BARK_ONCHAIN_SETTLEMENT}.after_commit"))
}

/// Record `bark-onchain-settlement-v1` when a current build finishes processing
/// a profile containing active Bark on-chain rows, so reopening a brand-new
/// book via `Book::open_migrating` does not spuriously invalidate it once.
/// Returns `true` when the audit row was newly inserted.
pub fn mark_bark_onchain_settlement_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_migration_audits')",
            [],
            |r| r.get(0),
        )
        .map_err(map_sqlite_error)?;
    if !has_table {
        return Ok(false);
    }
    let already: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM schema_migration_audits WHERE migration_name=?)",
            [BARK_ONCHAIN_SETTLEMENT],
            |r| r.get(0),
        )
        .map_err(map_sqlite_error)?;
    if already {
        return Ok(false);
    }
    let has_bark: bool = conn
        .query_row(
            &format!("SELECT {BARK_ACTIVE_ONCHAIN_ROW_SQL}"),
            [profile_id],
            |r| r.get(0),
        )
        .map_err(map_sqlite_error)?;
    let has_exchange_txid: bool = if has_bark {
        false
    } else {
        let has_decisions: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='journal_custody_decisions')",
                [],
                |r| r.get(0),
            )
            .map_err(map_sqlite_error)?;
        if has_decisions {
            conn.query_row(
                &format!("SELECT {EXCHANGE_TXID_DECISION_SQL}"),
                [profile_id],
                |r| r.get(0),
            )
            .map_err(map_sqlite_error)?
        } else {
            false
        }
    };
    if !has_bark && !has_exchange_txid {
        return Ok(false);
    }
    let impact = python_value(&serde_json::json!({
        "schema_version": 1,
        "migration": BARK_ONCHAIN_SETTLEMENT,
        "affected_profile_count": 0,
        "explanation": "Recorded after rebuilding journals with Bark on-chain settlement linking and holds.",
    }));
    let impact = dumps(&impact, &Options::default().sort_keys(true))
        .map_err(|_| Error::new(ErrorKind::Validation, "invalid migration audit JSON"))?;
    let inserted = conn
        .execute(
            "INSERT OR IGNORE INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES(?1,?1,1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
            [BARK_ONCHAIN_SETTLEMENT, &impact],
        )
        .map_err(map_sqlite_error)?;
    Ok(inserted != 0)
}

/// A one-time invalidation of the processed books whose rows `row_sql`
/// selects (`?1` the profile id), recorded by its audit row `name`.
struct OneTime {
    name: &'static str,
    /// A table `row_sql` reads beyond `transactions` and `wallets`; a book
    /// without it has no affected rows.
    requires: Option<&'static str>,
    row_sql: &'static str,
    explanation: &'static str,
    current_explanation: &'static str,
}

const BINANCE_ONCHAIN: OneTime = OneTime {
    name: BINANCE_ONCHAIN_SCOPE,
    requires: None,
    row_sql: BINANCE_ONCHAIN_ROW_SQL,
    explanation: "Marks previously processed books with active Binance BTC rows on the BTC network stale so journals rebuild with their mainnet scope: exact payouts and deposits naming a txid become transfers, inexact ones holds, and rows without a txid are no longer held for their network.",
    current_explanation: "Recorded after rebuilding journals with the Binance BTC on-chain scope.",
};

const EXCHANGE_LIGHTNING_HASH_LINKS: OneTime = OneTime {
    name: EXCHANGE_LIGHTNING_HASH,
    requires: None,
    row_sql: EXCHANGE_LIGHTNING_HASH_ROW_SQL,
    explanation: "Marks previously processed books with an active platform BTC row naming a Lightning payment hash that another wallet's row names too stale so journals rebuild with exchange Lightning links: one exact payment to or from the owner's Lightning wallet becomes a transfer, several candidates a hold.",
    current_explanation: "Recorded after rebuilding journals with exchange Lightning payment-hash links.",
};

const OWN_LIGHTNING_HASH_LINKS: OneTime = OneTime {
    name: OWN_LIGHTNING_HASH,
    requires: None,
    row_sql: OWN_LIGHTNING_HASH_ROW_SQL,
    explanation: "Marks previously processed books with active BTC rows of two wallets naming one Lightning payment hash stale so journals rebuild with payment-hash links between the owner's own Lightning wallets: one exact payment becomes a transfer, several candidates a hold, and a BTCPay ledger or Bark hash counts as the sync's only when bound to its records.",
    current_explanation: "Recorded after rebuilding journals with payment-hash links between the owner's own Lightning wallets.",
};

const BINANCE_RAILS: OneTime = OneTime {
    name: BINANCE_BITCOIN_RAILS,
    requires: None,
    row_sql: BINANCE_BITCOIN_RAILS_ROW_SQL,
    explanation: "Marks previously processed books with active Binance BTC rows on the SEGWITBTC or LIGHTNING network, or naming no network, stale so journals rebuild: SEGWITBTC rows book like BTC rows, Lightning rows on mainnet without a chain identity, and a row naming no network never gets a chain identity from its txid.",
    current_explanation: "Recorded after rebuilding journals with the Binance SEGWITBTC and LIGHTNING rails.",
};

const EXCHANGE_LINK_HARDENING_LINKS: OneTime = OneTime {
    name: EXCHANGE_LINK_HARDENING,
    requires: Some("chain_observation_provenance"),
    row_sql: EXCHANGE_LINK_HARDENING_ROW_SQL,
    explanation: "Marks previously processed books with active platform BTC rows and an observed own wallet stale so journals rebuild with the hardened exchange links: one platform registry for exact txid links, movement and rail gates, the named-address veto, day-precision windows, fee-inclusive and split withdrawals.",
    current_explanation: "Recorded after rebuilding journals with the hardened exchange links.",
};

const EXCHANGE_RECORDED_COUNTERPART_LINKS: OneTime = OneTime {
    name: EXCHANGE_RECORDED_COUNTERPART,
    requires: Some("chain_observation_provenance"),
    row_sql: EXCHANGE_RECORDED_COUNTERPART_ROW_SQL,
    explanation: "Marks previously processed books with active platform BTC movement rows beside another wallet's unobserved BTC rows stale so journals rebuild with recorded counterparts: a file-imported own-wallet row naming its txid, or another platform's row, that matches exactly by txid or by unique amount and time becomes a transfer, several candidates a hold.",
    current_explanation: "Recorded after rebuilding journals with recorded exchange counterparts.",
};

// SQLite's Julian dates have millisecond resolution. Include both edges
// conservatively. Journal pricing checks exact instants on rebuild.
pub(crate) const RATE_WINDOW_AUDIT: &str = "cached-rate-age-v1";
const RATE_WINDOW: OneTime = OneTime {
    name: RATE_WINDOW_AUDIT,
    requires: None,
    row_sql: "EXISTS (SELECT 1 FROM transactions t WHERE t.profile_id=?1 AND t.excluded=0
        AND t.fiat_price_source='rates_cache' AND coalesce(t.pricing_method,'')!='swap_counter_leg'
        AND (t.pricing_timestamp IS NULL OR julianday(t.pricing_timestamp) IS NULL
          OR julianday(coalesce(nullif(t.confirmed_at,''),t.occurred_at)) IS NULL
          OR julianday(coalesce(nullif(t.confirmed_at,''),t.occurred_at))-julianday(t.pricing_timestamp) >=
             coalesce((SELECT CAST(value AS REAL) FROM settings WHERE key='tax.rate_age.profile.' || t.profile_id),1440) / 1440.0 - 0.00000001
          OR julianday(coalesce(nullif(t.confirmed_at,''),t.occurred_at)) <= julianday(t.pricing_timestamp)
             AND coalesce(nullif(t.confirmed_at,''),t.occurred_at) <> t.pricing_timestamp))",
    explanation: "Recheck historical cache prices against the book's maximum rate age.",
    current_explanation: "Rebuilt using the maximum rate age.",
};

pub(crate) fn rate_window(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &RATE_WINDOW)
}

pub fn mark_rate_window_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &RATE_WINDOW)
}

const EXCHANGE_AMOUNT_TIME_LINKS: OneTime = OneTime {
    name: EXCHANGE_AMOUNT_TIME,
    requires: Some("chain_observation_provenance"),
    row_sql: EXCHANGE_AMOUNT_TIME_ROW_SQL,
    explanation: "Marks previously processed books with active platform BTC movement rows without a txid and an observed own wallet stale so journals rebuild with amount-and-time exchange links: a unique match becomes a transfer, several candidates a hold.",
    current_explanation: "Recorded after rebuilding journals with amount-and-time exchange links.",
};

const BTCPAY_CHAIN: OneTime = OneTime {
    name: BTCPAY_CHAIN_LINKS,
    requires: None,
    row_sql: BTCPAY_CHAIN_LINKS_ROW_SQL,
    explanation: "Marks previously processed books with an active BTCPay on-chain wallet-source row whose txid another wallet's row names stale so journals rebuild: a BTCPay row the sync wrote that an owned wallet's observed graph proves exactly books as a move, and a BTCPay send no rule links is held, with the rows naming its transaction, instead of booking a disposal beside them.",
    current_explanation: "Recorded after rebuilding journals with the BTCPay on-chain wallet-source rule.",
};

const PLATFORM_LIGHTNING: OneTime = OneTime {
    name: PLATFORM_LIGHTNING_OFF_CHAIN,
    requires: None,
    row_sql: PLATFORM_LIGHTNING_OFF_CHAIN_ROW_SQL,
    explanation: "Marks previously processed books with an active platform BTC row that mentions Lightning or an internal move, or names a payment hash, stale so journals rebuild with Strike and River Lightning rows and off-chain platform rows kept off chain: their hash column is a payment hash, never a transaction id, so they no longer match or contradict an on-chain transaction.",
    current_explanation: "Recorded after rebuilding journals with platform Lightning rows kept off chain.",
};

const BARK_CUSTODY_PARITY_LINKS: OneTime = OneTime {
    name: BARK_CUSTODY_PARITY,
    requires: None,
    row_sql: BARK_ACTIVE_ONCHAIN_ROW_SQL,
    explanation: "Marks previously processed books with active BTCPay Bark on-chain rows stale so journals rebuild with Bark links under the exchange rules: an own wallet funding the Bark wallet, a Bark send split across own wallets, and Bark to or from an exchange or a file-imported own wallet become transfers on exact proof; anything less exact stays held.",
    current_explanation: "Recorded after rebuilding journals with Bark links under the exchange rules.",
};

const SHARED_TRANSACTIONS: OneTime = OneTime {
    name: "shared-transactions-v1",
    requires: Some("chain_observation_provenance"),
    row_sql: "EXISTS (SELECT 1 FROM transactions t \
                JOIN chain_observation_provenance o ON o.transaction_id=t.id \
                WHERE t.profile_id=?1 AND t.excluded=0 AND upper(trim(t.asset))='BTC' \
                AND (replace(lower(trim(t.privacy_boundary)), '-', '_') \
                IN ('collaborative','coinjoin','payment_in_coinjoin','payjoin') \
                OR (t.direction='outbound' AND t.amount=0 AND COALESCE(t.fee,0)=0 \
                AND o.fee_attribution='implicit_wallet_delta')))",
    explanation: "Rebuild shared Bitcoin transactions using observations across the book, including free remixes and already classified receipts.",
    current_explanation: "Shared Bitcoin transactions were checked across the book.",
};

const SAME_WALLETS: OneTime = OneTime {
    name: SAME_WALLET_HISTORY,
    requires: None,
    row_sql: SAME_WALLET_ROW_SQL,
    explanation: "Marks previously processed books in which a wallet filled from a file holds the same movement as another of the owner's on-chain wallets stale so journals rebuild with one wallet that reached the book twice counted once.",
    current_explanation: "Recorded after rebuilding journals with wallets that are in the book twice counted once.",
};

const RESIDUAL_NETWORK_FEE_LINKS: OneTime = OneTime {
    name: RESIDUAL_NETWORK_FEE,
    requires: Some("custody_component_legs"),
    row_sql: RESIDUAL_NETWORK_FEE_ROW_SQL,
    explanation: "Marks previously processed books with an active custody component whose owner-attested network fee comes from a source row that records its own miner fee stale so journals rebuild with both fees booked: the attested fee no longer replaces the miner fee, which earlier builds left in the source wallet.",
    current_explanation: "Recorded after rebuilding journals with attested network fees booked beside the source's miner fee.",
};

const STORED_TOTALS: OneTime = OneTime {
    name: STORED_TOTAL_PRICES,
    requires: None,
    row_sql: STORED_TOTAL_PRICES_ROW_SQL,
    explanation: "Marks previously processed books stale whose journals took another price than the stored total says: a send priced by a total alone whose amount includes its fee, and an exchange's trade whose total holds a fee that the market rate beside it leaves out. Earlier builds divided the first by the whole debit and left the fee out of the second's cost or proceeds.",
    current_explanation: "Recorded after rebuilding journals with the prices the stored totals set.",
};

const COINBASE_NETWORK: OneTime = OneTime {
    name: COINBASE_NETWORK_SCOPE,
    requires: None,
    row_sql: COINBASE_NETWORK_ROW_SQL,
    explanation: "Marks previously processed books with active Coinbase BTC rows keeping Coinbase's network object or naming a Coinbase user, account or email, or Coinbase movements stored unsettled or with a stated network fee, stale so journals rebuild with their mainnet scope: exact sends and receives naming their chain hash can become transfers, inexact ones holds, moves inside Coinbase never match a chain transaction, and a movement stored unsettled or with its fee inside its amount is held until a re-sync or an exclusion.",
    current_explanation: "Recorded after rebuilding journals with the Coinbase network scope.",
};

/// One-time invalidation for previously processed books holding an active
/// Binance BTC row on the `BTC` rail (`BINANCE_ONCHAIN_ROW_SQL`). Earlier
/// builds gave a row naming its txid no chain scope, so a payout to (or
/// deposit from) the owner's own wallet booked as a disposal and a new
/// acquisition and passed freshness checks, and held every other row; this
/// build books the exact case as a transfer, holds an inexact one, and lets
/// a row without a txid link by amount and time. Clearing the processing markers blocks reports until
/// `journals process` rebuilds. Unaffected books are left untouched (no audit
/// row), like `bark_onchain_settlement`.
pub(crate) fn binance_onchain_scope(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &BINANCE_ONCHAIN)
}

/// One-time invalidation for previously processed books holding an active
/// Binance BTC row on the `SEGWITBTC` or `LIGHTNING` rail or naming no rail
/// (`BINANCE_BITCOIN_RAILS_ROW_SQL`), under its own name so a book
/// `binance-onchain-scope-v1` already rebuilt rebuilds again. Like
/// `binance_onchain_scope`.
pub(crate) fn binance_bitcoin_rails(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &BINANCE_RAILS)
}

/// One-time invalidation for previously processed books holding an active
/// platform BTC movement row beside an own wallet
/// (`EXCHANGE_AMOUNT_TIME_ROW_SQL`). Earlier builds booked such a payout to
/// (or deposit from) the owner's wallet without a txid as a disposal and a
/// new acquisition, and held one naming its txid on a platform outside the
/// txid list; this build links a unique amount-and-time match or an exact
/// txid match as a transfer and holds several candidates. Like
/// `binance_onchain_scope`.
pub(crate) fn exchange_amount_time(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &EXCHANGE_AMOUNT_TIME_LINKS)
}

/// One-time invalidation for previously processed books holding an active
/// platform BTC row whose payment hash another wallet's row names
/// (`EXCHANGE_LIGHTNING_HASH_ROW_SQL`). Earlier builds booked such a
/// Lightning payout to (or deposit from) the owner's Lightning wallet as a
/// disposal and a new acquisition; this build links one exact payment as a
/// transfer and holds several candidates. Like `binance_onchain_scope`.
pub(crate) fn exchange_lightning_hash(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &EXCHANGE_LIGHTNING_HASH_LINKS)
}

/// One-time invalidation for previously processed books holding active BTC
/// rows of two wallets naming one payment hash (`OWN_LIGHTNING_HASH_ROW_SQL`),
/// run after `exchange_lightning_hash`. Earlier builds booked a payment
/// between two of the owner's Lightning wallets as a disposal and a new
/// acquisition, and read a BTCPay ledger or Bark hash as the sync's from the
/// wallet's configuration alone; this build links one exact payment as a
/// transfer, holds several candidates, and binds the sync's hash to its
/// records. Like `binance_onchain_scope`.
pub(crate) fn own_lightning_hash(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &OWN_LIGHTNING_HASH_LINKS)
}

/// One-time invalidation for previously processed books holding an active
/// BTCPay Bark on-chain principal row (`BARK_ACTIVE_ONCHAIN_ROW_SQL`), under
/// its own name so a book `bark-onchain-settlement-v1` already rebuilt
/// rebuilds again. Earlier builds held an own wallet's funding of the Bark
/// wallet, a split Bark send, and Bark to or from a platform or a
/// file-imported own wallet; this build links the exact ones. Like
/// `binance_onchain_scope`.
pub(crate) fn bark_custody_parity(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &BARK_CUSTODY_PARITY_LINKS)
}

/// Record `bark-custody-parity-v1` when a current build finishes processing
/// a profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_bark_custody_parity_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &BARK_CUSTODY_PARITY_LINKS)
}

pub(crate) const WASABI_LEGS_AUDIT: &str = "wasabi-owned-legs-v1";
const WASABI_LEGS: OneTime = OneTime {
    name: WASABI_LEGS_AUDIT,
    requires: Some("wallet_utxos"),
    row_sql: "EXISTS(SELECT 1 FROM wallets w JOIN transactions t ON t.wallet_id=w.id
        WHERE w.profile_id=?1 AND w.kind IN ('descriptor','xpub') AND t.excluded=0
        AND t.asset='BTC' AND instr(t.raw_json,'wasabi_gethistory')>0
        AND json_valid(t.raw_json) AND json_extract(t.raw_json,'$.source')='wasabi_gethistory')",
    explanation: "Recheck Wasabi history against current watch keys and owned coins.",
    current_explanation: "Processed with Wasabi ownership checks.",
};

pub fn mark_wasabi_legs_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &WASABI_LEGS)
}

pub(crate) fn shared_transactions(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &SHARED_TRANSACTIONS)?;
    invalidate_once(conn, observer, &WASABI_LEGS)
}

/// One-time invalidation for previously processed books in which a wallet
/// filled from a file holds a movement another on-chain wallet holds too
/// (`SAME_WALLET_ROW_SQL`). Earlier builds counted a history that was
/// imported and synced, or imported twice, once per wallet. Like
/// `binance_onchain_scope`.
pub(crate) fn same_wallets(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &SAME_WALLETS)
}

/// A confirmed BTCPay sale was recorded as `income`, which an Austrian report
/// stated as § 27b income. It is a customer payment. Runs whenever such a row
/// exists, so one an earlier build confirms later is corrected too.
pub(crate) fn customer_payments(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    const SALES: &str = "kind='income' AND commercial_applied_link_id IN \
        (SELECT id FROM commercial_links WHERE state='reviewed' AND commercial_kind='income')";
    let pending = format!("SELECT EXISTS(SELECT 1 FROM transactions WHERE {SALES})");
    if !conn
        .query_row(&pending, [], |row| row.get::<_, bool>(0))
        .map_err(map_sqlite_error)?
    {
        return Ok(());
    }
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sqlite_error)?;
    observer("customer-payments.before")?;
    tx.execute_batch(&format!(
        "UPDATE profiles SET last_processed_at=NULL, last_processed_tx_count=0,
           journal_input_version=journal_input_version+1, ownership_review_counts_json=NULL
         WHERE id IN (SELECT profile_id FROM transactions WHERE {SALES});
         UPDATE transactions SET kind='customer_payment' WHERE {SALES};"
    ))
    .map_err(map_sqlite_error)?;
    observer("customer-payments.before_commit")?;
    tx.commit().map_err(map_sqlite_error)?;
    observer("customer-payments.after_commit")
}

/// Record `same-wallet-history-v1` when a current build finishes processing
/// a profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_same_wallets_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &SAME_WALLETS)
}

/// Avoid invalidating journals first built with the book-wide rule.
pub fn mark_shared_transactions_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &SHARED_TRANSACTIONS)
}

/// One-time invalidation for previously processed books holding an active
/// component whose attested network fee comes from a source row with its
/// own miner fee (`RESIDUAL_NETWORK_FEE_ROW_SQL`). Earlier builds booked the
/// attested fee in place of the miner fee, so the miner fee stayed in the
/// source wallet; this build books both. Like `binance_onchain_scope`.
pub(crate) fn residual_network_fee(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &RESIDUAL_NETWORK_FEE_LINKS)
}

/// Record `reviewed-residual-network-fee-v1` when a current build finishes
/// processing a profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_residual_network_fee_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &RESIDUAL_NETWORK_FEE_LINKS)
}

/// One-time invalidation for previously processed books holding an active row
/// whose stored total sets another price than earlier builds took
/// (`STORED_TOTAL_PRICES_ROW_SQL`). Like `binance_onchain_scope`.
pub(crate) fn stored_total_prices(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &STORED_TOTALS)
}

/// Record `stored-total-prices-v1` when a current build finishes processing a
/// profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_stored_total_prices_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &STORED_TOTALS)
}

/// One-time invalidation for previously processed books holding an active
/// Coinbase BTC row keeping Coinbase's `network` object or naming a
/// Coinbase user, account or email (`COINBASE_NETWORK_ROW_SQL`). Earlier
/// builds held every row keeping the object for its unscoped network; this
/// build scopes it to mainnet, gives an on-chain one its `network.hash` as
/// chain identity, and never matches a move inside Coinbase by amount and
/// time. Like `binance_onchain_scope`.
pub(crate) fn coinbase_network_scope(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &COINBASE_NETWORK)
}

/// One-time invalidation for previously processed books holding an active
/// BTCPay on-chain wallet-source row whose txid another wallet's row names
/// (`BTCPAY_CHAIN_LINKS_ROW_SQL`). Earlier builds booked a BTCPay send to
/// the owner's own wallets or an exchange deposit as a
/// disposal beside new acquisitions; this build holds it. Like
/// `binance_onchain_scope`.
pub(crate) fn btcpay_chain_links(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &BTCPAY_CHAIN)
}

/// Record `btcpay-chain-links-v1` when a current build finishes processing
/// a profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_btcpay_chain_links_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &BTCPAY_CHAIN)
}

/// One-time invalidation for previously processed books holding an active
/// platform BTC row on a Lightning or internal rail or naming a payment hash
/// (`PLATFORM_LIGHTNING_OFF_CHAIN_ROW_SQL`), under its own name so a book
/// `exchange-lightning-hash-v1` already rebuilt rebuilds again. Earlier
/// builds gave such a row a chain identity from its hash column; this build
/// keeps it off chain. Like `binance_onchain_scope`.
pub(crate) fn platform_lightning_off_chain(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &PLATFORM_LIGHTNING)
}

/// Record `platform-lightning-off-chain-v1` when a current build finishes
/// processing a profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_platform_lightning_off_chain_current(
    conn: &Connection,
    profile_id: &str,
) -> Result<bool> {
    mark_current(conn, profile_id, &PLATFORM_LIGHTNING)
}

fn invalidate_once(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
    once: &OneTime,
) -> Result<()> {
    let name = once.name;
    let applied = "SELECT EXISTS(SELECT 1 FROM schema_migration_audits WHERE migration_name=?)";
    if conn
        .query_row(applied, [name], |r| r.get::<_, bool>(0))
        .map_err(map_sqlite_error)?
        || !has_required_table(conn, once)?
    {
        return Ok(());
    }
    let affected = format!(
        "(last_processed_at IS NOT NULL OR EXISTS (\n        SELECT 1 FROM journal_entries WHERE profile_id = profiles.id))\n        AND {}",
        once.row_sql.replace("?1", "profiles.id")
    );
    let count_sql = format!("SELECT COUNT(*) FROM profiles WHERE {affected}");
    if conn
        .query_row(&count_sql, [], |r| r.get::<_, i64>(0))
        .map_err(map_sqlite_error)?
        == 0
    {
        return Ok(());
    }
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sqlite_error)?;
    if tx
        .query_row(applied, [name], |r| r.get::<_, bool>(0))
        .map_err(map_sqlite_error)?
    {
        return Ok(());
    }
    let count: i64 = tx
        .query_row(&count_sql, [], |r| r.get(0))
        .map_err(map_sqlite_error)?;
    if count == 0 {
        return Ok(());
    }
    let impact = python_value(&serde_json::json!({
        "schema_version": 1,
        "migration": name,
        "affected_profile_count": count,
        "explanation": once.explanation,
    }));
    let impact = dumps(&impact, &Options::default().sort_keys(true))
        .map_err(|_| Error::new(ErrorKind::Validation, "invalid migration audit JSON"))?;
    observer(&format!("{name}.before_audit"))?;
    tx.execute(
        "INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES(?1,?1,1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
        [name, &impact],
    )
    .map_err(map_sqlite_error)?;
    observer(&format!("{name}.after_audit"))?;
    let requirement = if name == RATE_WINDOW.name {
        format!(", required_journal_semantics_version=MAX(required_journal_semantics_version,{RATE_AGE_REQUIRED})")
    } else {
        String::new()
    };
    tx.execute(
        &format!(
            "UPDATE profiles SET last_processed_at = NULL,\n        last_processed_tx_count = 0, journal_input_version = journal_input_version + 1,\n        ownership_review_counts_json = NULL{requirement}\n        WHERE {affected}"
        ),
        [],
    )
    .map_err(map_sqlite_error)?;
    observer(&format!("{name}.before_commit"))?;
    tx.commit().map_err(map_sqlite_error)?;
    observer(&format!("{name}.after_commit"))
}

/// Record `binance-onchain-scope-v1` when a current build finishes processing
/// a profile with an active Binance BTC on-chain row, so reopening the book
/// does not invalidate journals this build already wrote. Returns `true` when
/// the audit row was newly inserted.
pub fn mark_binance_onchain_scope_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &BINANCE_ONCHAIN)
}

/// Record `binance-bitcoin-rails-v1` when a current build finishes
/// processing a profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_binance_bitcoin_rails_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &BINANCE_RAILS)
}

/// One-time invalidation for previously processed books holding an active
/// platform BTC row beside an own wallet (`EXCHANGE_LINK_HARDENING_ROW_SQL`),
/// run after `exchange_amount_time`, so a book that build already rebuilt
/// (and audited) rebuilds once more with the hardened links. Like
/// `binance_onchain_scope`.
pub(crate) fn exchange_link_hardening(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &EXCHANGE_LINK_HARDENING_LINKS)
}

/// One-time invalidation for previously processed books holding an active
/// platform BTC movement row beside another wallet's unobserved BTC row
/// (`EXCHANGE_RECORDED_COUNTERPART_ROW_SQL`), run after
/// `exchange_link_hardening`. Like `binance_onchain_scope`.
pub(crate) fn exchange_recorded_counterpart(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    invalidate_once(conn, observer, &EXCHANGE_RECORDED_COUNTERPART_LINKS)
}

/// Record `exchange-recorded-counterpart-v1` when a current build finishes
/// processing a profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_exchange_recorded_counterpart_current(
    conn: &Connection,
    profile_id: &str,
) -> Result<bool> {
    mark_current(conn, profile_id, &EXCHANGE_RECORDED_COUNTERPART_LINKS)
}

/// Record `exchange-link-hardening-v1` when a current build finishes
/// processing a profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_exchange_link_hardening_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &EXCHANGE_LINK_HARDENING_LINKS)
}

/// Record `exchange-amount-time-v1` when a current build finishes processing
/// a profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_exchange_amount_time_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &EXCHANGE_AMOUNT_TIME_LINKS)
}

/// Record `exchange-lightning-hash-v1` when a current build finishes
/// processing a profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_exchange_lightning_hash_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &EXCHANGE_LIGHTNING_HASH_LINKS)
}

/// Record `own-lightning-hash-v1` when a current build finishes processing a
/// profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_own_lightning_hash_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &OWN_LIGHTNING_HASH_LINKS)
}

/// Record `coinbase-network-scope-v1` when a current build finishes
/// processing a profile it selects, like `mark_binance_onchain_scope_current`.
pub fn mark_coinbase_network_scope_current(conn: &Connection, profile_id: &str) -> Result<bool> {
    mark_current(conn, profile_id, &COINBASE_NETWORK)
}

fn has_required_table(conn: &Connection, once: &OneTime) -> Result<bool> {
    let Some(table) = once.requires else {
        return Ok(true);
    };
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [table],
        |r| r.get(0),
    )
    .map_err(map_sqlite_error)
}

fn mark_current(conn: &Connection, profile_id: &str, once: &OneTime) -> Result<bool> {
    let name = once.name;
    let present = |sql: &str| -> Result<bool> {
        conn.query_row(sql, [], |r| r.get(0))
            .map_err(map_sqlite_error)
    };
    if !present("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='schema_migration_audits')")?
        || !has_required_table(conn, once)?
        || present(&format!(
            "SELECT EXISTS(SELECT 1 FROM schema_migration_audits WHERE migration_name='{name}')"
        ))?
    {
        return Ok(false);
    }
    let has_rows: bool = conn
        .query_row(&format!("SELECT {}", once.row_sql), [profile_id], |r| {
            r.get(0)
        })
        .map_err(map_sqlite_error)?;
    if !has_rows {
        return Ok(false);
    }
    let impact = python_value(&serde_json::json!({
        "schema_version": 1,
        "migration": name,
        "affected_profile_count": 0,
        "explanation": once.current_explanation,
    }));
    let impact = dumps(&impact, &Options::default().sort_keys(true))
        .map_err(|_| Error::new(ErrorKind::Validation, "invalid migration audit JSON"))?;
    let inserted = conn
        .execute(
            "INSERT OR IGNORE INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES(?1,?1,1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
            [name, &impact],
        )
        .map_err(map_sqlite_error)?;
    Ok(inserted != 0)
}

pub(crate) fn legacy_pair_fee(
    conn: &mut Connection,
    observer: &mut impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_sqlite_error)?;
    if tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM schema_migration_audits WHERE migration_name=?)",
            [LEGACY_PAIR_FEE],
            |r| r.get::<_, bool>(0),
        )
        .map_err(map_sqlite_error)?
    {
        return Ok(());
    }
    // Python's candidate query in custody_authored_migration.py.
    let candidates: Vec<(String, String)> = tx
        .prepare(
            "SELECT DISTINCT component.id, component.profile_id
             FROM custody_components component
             JOIN custody_component_legs fee ON fee.component_id = component.id
             WHERE component.state = 'active'
               AND component.conservation_mode = 'quantity'
               AND fee.role = 'fee' AND fee.notes = 'reviewed_residual:network_fee'",
        )
        .and_then(|mut statement| {
            statement
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()
        })
        .map_err(map_sqlite_error)?;
    // Only components whose validation reports the blocker count; a
    // fee-inclusive source that already equals the debit is not affected.
    let mut affected = 0usize;
    let mut profiles = BTreeSet::new();
    if !candidates.is_empty() {
        let Some(custody) = crate::custody_hooks::installed() else {
            return Err(crate::custody_hooks::unavailable(
                "mark_legacy_pair_fee_reviews",
                "legacy_pair_fee_candidates",
            ));
        };
        for (component, profile) in &candidates {
            if custody.requires_legacy_pair_fee_review(&tx, component)? {
                affected += 1;
                profiles.insert(profile.clone());
            }
        }
    }
    let impact = python_value(&serde_json::json!({
        "schema_version": 1, "migration": LEGACY_PAIR_FEE,
        "affected_component_count": affected, "affected_profile_count": profiles.len(),
        "required_journal_semantics_version": LEGACY_PAIR_FEE_REQUIRED,
        "explanation": "Legacy pair fee allocations require review; authored economics and retained journals are unchanged.",
    }));
    let impact = dumps(&impact, &Options::default().sort_keys(true))
        .map_err(|_| Error::new(ErrorKind::Validation, "invalid migration audit JSON"))?;
    observer(&format!("{LEGACY_PAIR_FEE}.before_audit"))?;
    // Python stamps now_iso(): whole seconds with a Z suffix.
    tx.execute("INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES(?1,?1,1,?2,strftime('%Y-%m-%dT%H:%M:%SZ','now'))", [LEGACY_PAIR_FEE, &impact]).map_err(map_sqlite_error)?;
    for profile in &profiles {
        tx.execute(
            &format!("UPDATE profiles SET last_processed_at=NULL,last_processed_tx_count=0,journal_input_version=journal_input_version+1,ownership_review_counts_json=NULL,required_journal_semantics_version=MAX(required_journal_semantics_version,{LEGACY_PAIR_FEE_REQUIRED}) WHERE id=?"),
            [profile],
        )
        .map_err(map_sqlite_error)?;
    }
    observer(&format!("{LEGACY_PAIR_FEE}.before_commit"))?;
    tx.commit().map_err(map_sqlite_error)?;
    observer(&format!("{LEGACY_PAIR_FEE}.after_commit"))
}

/// Old writers match these legs without the Ledger account. Record this
/// compatibility boundary only when the import actually creates a sibling.
pub(crate) const LEDGER_ACCOUNT_LEGS: &str = "ledger-account-legs-v1";

pub fn mark_ledger_account_legs(conn: &Connection, batch: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at)
         SELECT ?1,?1,1,json_object('migration',?1,'schema_version',1),strftime('%Y-%m-%dT%H:%M:%fZ','now')
         WHERE NOT EXISTS (SELECT 1 FROM schema_migration_audits WHERE id=?1)
           AND EXISTS (
             SELECT 1 FROM import_batch_transactions bt
             JOIN transactions t ON t.id=bt.transaction_id
             JOIN transactions other ON other.wallet_id=t.wallet_id AND other.external_id=t.external_id
                 AND other.direction=t.direction AND other.asset=t.asset AND other.amount=t.amount
                 AND other.fee=t.fee AND other.id<>t.id
             WHERE bt.batch_id=?2 AND t.external_id<>'')",
        [LEDGER_ACCOUNT_LEGS, batch],
    )?;
    Ok(())
}

/// Older builds read only the first key of a wallet: a payment between its
/// accounts would look like money leaving it. Record this compatibility
/// boundary only when a wallet of the book has several.
pub(crate) const WALLET_KEYS: &str = "wallet-keys-v1";

pub fn mark_wallet_keys(conn: &Connection, profile: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at)
         SELECT ?1,?1,1,json_object('migration',?1,'schema_version',1),strftime('%Y-%m-%dT%H:%M:%fZ','now')
         WHERE NOT EXISTS (SELECT 1 FROM schema_migration_audits WHERE id=?1)
           AND EXISTS (SELECT 1 FROM wallets WHERE profile_id=?2 AND json_valid(config_json)
             AND json_array_length(config_json,'$.more_keys')>0)",
        [WALLET_KEYS, profile],
    )?;
    Ok(())
}

/// The stored kind of a balance change its exchange does not explain
/// (`kassiber_wallets::file_import::unclassified`).
pub const UNCLASSIFIED_MOVEMENT_KIND: &str = "unclassified_movement";

/// Older builds would book an unclassified exchange movement as a purchase or
/// a disposal. Record this compatibility boundary only when an import stores one.
pub(crate) const UNCLASSIFIED_MOVEMENTS: &str = "unclassified-movements-v1";

pub fn mark_unclassified_movements(conn: &Connection, profile: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at)
         SELECT ?1,?1,1,json_object('migration',?1,'schema_version',1),strftime('%Y-%m-%dT%H:%M:%fZ','now')
         WHERE NOT EXISTS (SELECT 1 FROM schema_migration_audits WHERE id=?1)
           AND EXISTS (
             SELECT 1 FROM transactions WHERE profile_id=?2 AND kind=?3)",
        [UNCLASSIFIED_MOVEMENTS, profile, UNCLASSIFIED_MOVEMENT_KIND],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_version_refuses_older_stamps_even_with_a_lower_requirement() {
        let conn = Connection::open_in_memory().unwrap();
        for required in [
            1,
            2,
            LEGACY_PAIR_FEE_REQUIRED,
            SAME_TIME_ORDER_REQUIRED,
            PRICE_CURRENCY_REQUIRED,
            RATE_AGE_REQUIRED,
        ] {
            assert!(!compatible(required, 0));
            assert!(!compatible(required, 1));
            // A writer stamping main's version 2 lacks 8f's semantics.
            assert!(!compatible(required, 2));
            assert!(!compatible(required, 6));
            // Version 7 ordered same-time lots by row id.
            assert!(!compatible(required, 7));
            // Version 8 read a price in another currency as the book's.
            assert!(!compatible(required, 8));
            assert!(!compatible(required, 9));
            assert!(!compatible(required, 10));
            assert!(compatible(required, 11));
            assert!(!compatible(required, 12));
        }
        assert!(compatible(0, 0));
        assert!(!compatible(12, 11));
        for required in 0..=12 {
            for built in 0..=12 {
                let sql = format!("SELECT {} FROM (SELECT ?1 AS required_journal_semantics_version, ?2 AS journal_semantics_version) p", current_sql("p"));
                let actual: bool = conn
                    .query_row(&sql, [required, built], |r| r.get(0))
                    .unwrap();
                assert_eq!(
                    actual,
                    compatible(required, built),
                    "required={required} built={built}"
                );
            }
        }
    }
    fn book() -> (tempfile::TempDir, crate::Book) {
        let root = tempfile::tempdir().unwrap();
        let book = crate::Book::create(root.path(), None).unwrap();
        (root, book)
    }
    fn seed(conn: &Connection) {
        conn.execute_batch("INSERT INTO workspaces VALUES('ws','synthetic','fixed');
            INSERT INTO profiles(id,workspace_id,label,tax_country,gains_algorithm,last_processed_at,created_at) VALUES('at','ws','AT','at','FIFO','fixed','fixed'),('pool','ws','Pool','generic','moving_average','fixed','fixed'),('fifo','ws','FIFO','generic','FIFO','fixed','fixed');
            INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('wal','ws','at','Wallet','custom','fixed');
            INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,kind,created_at) VALUES('wage','ws','at','wal','wage','fixed','inbound','BTC',1,' WAGES ','fixed'),('airdrop','ws','at','wal','airdrop','fixed','inbound','BTC',1,'airdrop','fixed');").unwrap();
    }
    #[test]
    fn short_rate_window_rejects_an_older_writer_even_after_the_audit() {
        let (_root, mut book) = book();
        seed(&book.connection);
        book.connection.execute_batch("INSERT INTO settings(key,value) VALUES('tax.rate_age.profile.at','60');
          UPDATE transactions SET fiat_price_source='rates_cache', occurred_at='2024-01-01T02:00:00Z', pricing_timestamp='2024-01-01T00:00:00Z' WHERE id='wage';
          UPDATE profiles SET journal_semantics_version=10, required_journal_semantics_version=1 WHERE id='at'").unwrap();
        assert!(!journal_current(&book.connection, "at").unwrap());
        rate_window(&mut book.connection, &mut |_| Ok(())).unwrap();
        let c = &book.connection;
        assert_eq!(
            c.query_row(
                "SELECT required_journal_semantics_version FROM profiles WHERE id='at'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            RATE_AGE_REQUIRED
        );
        c.execute_batch(
            "UPDATE profiles SET last_processed_at='again' WHERE id='at';
            UPDATE profiles SET journal_semantics_version=10 WHERE id='at'",
        )
        .unwrap();
        assert!(!journal_current(c, "at").unwrap());
    }

    #[test]
    fn stale_cached_prices_invalidate_only_affected_books_once() {
        let (_root, mut book) = book();
        seed(&book.connection);
        book.connection.execute_batch("UPDATE transactions SET fiat_price_source='rates_cache', occurred_at='2024-01-03T00:00:00Z', pricing_timestamp='2024-01-01T00:00:00Z' WHERE id='wage'").unwrap();
        rate_window(&mut book.connection, &mut |_| Ok(())).unwrap();
        let changes = book.connection.total_changes();
        rate_window(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), changes);
        let dirty:String=book.connection.query_row("SELECT group_concat(id) FROM profiles WHERE last_processed_at IS NULL AND journal_input_version=1",[],|r|r.get(0)).unwrap();
        assert_eq!(dirty, "at");
        // alpha.5 wrote this audit and then refused to reopen the book.
        crate::schema::verify(&book.connection).unwrap();
    }
    #[test]
    fn wallet_disposal_slices_invalidate_processed_austrian_outflows_once() {
        let (_root, mut book) = book();
        seed(&book.connection);
        book.connection.execute_batch("INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,entry_type,occurred_at,asset,quantity,created_at) VALUES('sale','ws','at','wal','wage','disposal','2022-05-01','BTC',-1,'fixed')").unwrap();
        let state = |conn: &Connection| {
            conn.query_row(
                "SELECT last_processed_at, journal_input_version FROM profiles WHERE id='at'",
                [],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?)),
            )
            .unwrap()
        };
        migrate(&mut book.connection).unwrap();
        assert_eq!(state(&book.connection), (None, 1));
        assert_eq!(
            book.connection
                .query_row(
                    "SELECT last_processed_at FROM profiles WHERE id='fifo'",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
            "fixed"
        );
        book.connection
            .execute(
                "UPDATE profiles SET last_processed_at='rebuilt' WHERE id='at'",
                [],
            )
            .unwrap();
        migrate(&mut book.connection).unwrap();
        assert_eq!(state(&book.connection), (Some("rebuilt".to_owned()), 1));
        assert_eq!(
            book.connection
                .query_row(
                    "SELECT quantity FROM journal_entries WHERE id='sale'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            -1
        );
    }

    #[test]
    fn outflow_v2_preserves_evidence_and_rejects_old_writer_publication() {
        for kind in ["disposal", "fee", "transfer_fee"] {
            let (_root, mut book) = book();
            seed(&book.connection);
            book.connection.execute("INSERT INTO journal_entries(id,workspace_id,profile_id,wallet_id,transaction_id,entry_type,occurred_at,asset,quantity,created_at) VALUES('out','ws','at','wal','wage',?,'2024-01-01','BTC',-1,'fixed')",[kind]).unwrap();
            book.connection.execute_batch("INSERT INTO schema_migration_audits VALUES('at-fee-consumed-regime-v1','at-fee-consumed-regime-v1',1,'{}','fixed'); DELETE FROM schema_migration_audits WHERE migration_name='at-outflow-consumed-regime-v2'; UPDATE profiles SET journal_semantics_version=1,required_journal_semantics_version=1;").unwrap();
            migrate(&mut book.connection).unwrap();
            let conn = &book.connection;
            assert_eq!(conn.query_row("SELECT required_journal_semantics_version,journal_input_version FROM profiles WHERE id='at'",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).unwrap(),(2,1));
            assert_eq!(
                conn.query_row(
                    "SELECT COUNT(*) FROM journal_entries WHERE id='out' AND quantity=-1",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
                1
            );
            assert_eq!(
                conn.query_row("SELECT COUNT(*) FROM transactions", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                2
            );
            // Python's current calculation semantics are version 7; the
            // Austrian consumed-regime writer's version 2 is no longer current.
            for writer in [0, 1, 2, 7, 1, 7, 2] {
                conn.execute_batch("UPDATE profiles SET last_processed_at='same',last_processed_input_version=journal_input_version WHERE id='at'").unwrap();
                assert!(!journal_current(conn, "at").unwrap());
                conn.execute(
                    "UPDATE profiles SET journal_semantics_version=? WHERE id='at'",
                    [writer],
                )
                .unwrap();
                assert_eq!(
                    journal_current(conn, "at").unwrap(),
                    writer == JOURNAL_CALCULATION_SEMANTICS_VERSION
                );
            }
            let changes = conn.total_changes();
            migrate(&mut book.connection).unwrap();
            assert_eq!(book.connection.total_changes(), changes);
        }
    }

    #[test]
    fn every_semantic_step_is_one_shot_and_preserves_retained_rows() {
        let (_root, mut book) = book();
        seed(&book.connection);
        book.connection
            .execute("DELETE FROM schema_migration_audits", [])
            .unwrap();
        migrate(&mut book.connection).unwrap();
        let versions: Vec<i64> = book
            .connection
            .prepare("SELECT journal_input_version FROM profiles ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(versions, [1, 1, 1]); // Earlier markers clear processed_at.
        let before = book.connection.total_changes();
        migrate(&mut book.connection).unwrap();
        assert_eq!(book.connection.total_changes(), before);
        assert_eq!(
            book.connection
                .query_row("SELECT count(*) FROM transactions", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            2
        );
        assert!(book
            .connection
            .execute("UPDATE schema_migration_audits SET impact_json='{}'", [])
            .is_err());
    }
    #[test]
    fn each_audit_and_profile_update_roll_back_together() {
        let migrations: Vec<Value> =
            serde_json::from_str(include_str!("../fixtures/semantics.json")).unwrap();
        for migration in migrations {
            for boundary in ["before_audit", "after_audit", "before_commit"] {
                let (_root, mut book) = book();
                seed(&book.connection);
                let name = migration["name"].as_str().unwrap();
                book.connection
                    .execute(
                        "DELETE FROM schema_migration_audits WHERE migration_name=?",
                        [name],
                    )
                    .unwrap();
                let target = format!("{name}.{boundary}");
                assert!(migrate_with_observer(&mut book.connection, &mut |label| {
                    if label == target {
                        Err(Error::new(ErrorKind::Io, "injected migration failure"))
                    } else {
                        Ok(())
                    }
                })
                .is_err());
                assert_eq!(
                    book.connection
                        .query_row(
                            "SELECT count(*) FROM schema_migration_audits WHERE migration_name=?",
                            [name],
                            |r| r.get::<_, i64>(0)
                        )
                        .unwrap(),
                    0
                );
                assert_eq!(
                    book.connection
                        .query_row("SELECT max(journal_input_version) FROM profiles", [], |r| r
                            .get::<_, i64>(0))
                        .unwrap(),
                    0
                );
                migrate(&mut book.connection).unwrap();
            }
        }
    }

    #[test]
    fn price_currency_invalidates_only_processed_books_holding_another_currency() {
        let (_root, mut book) = book();
        book.connection.execute_batch("INSERT INTO workspaces VALUES('ws','synthetic','fixed');
            INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,journal_semantics_version,required_journal_semantics_version,created_at) VALUES
              ('switched','ws','Switched','USD','generic','FIFO','fixed',8,8,'fixed'),
              ('austria','ws','Austria','EUR','at','FIFO','fixed',8,8,'fixed'),
              ('spelled','ws','Spelled',' usd ','generic','FIFO','fixed',8,8,'fixed'),
              ('unpriced','ws','Unpriced','USD','generic','FIFO','fixed',8,8,'fixed'),
              ('excluded','ws','Excluded','USD','generic','FIFO','fixed',8,8,'fixed'),
              ('unprocessed','ws','Unprocessed','USD','generic','FIFO',NULL,0,0,'fixed');
            INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('wal','ws','switched','Wallet','custom','fixed');
            INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fiat_currency,fiat_rate,fiat_value_exact,excluded,created_at) VALUES
              ('a','ws','switched','wal','a','fixed','inbound','BTC',1,'EUR',40000,NULL,0,'fixed'),
              ('b','ws','austria','wal','b','fixed','inbound','BTC',1,'USD',NULL,'5',0,'fixed'),
              ('c','ws','spelled','wal','c','fixed','inbound','BTC',1,'USD ',40000,NULL,0,'fixed'),
              ('d','ws','unpriced','wal','d','fixed','inbound','BTC',1,'EUR',NULL,'',0,'fixed'),
              ('e','ws','excluded','wal','e','fixed','inbound','BTC',1,'EUR',40000,NULL,1,'fixed'),
              ('f','ws','unprocessed','wal','f','fixed','inbound','BTC',1,'EUR',40000,NULL,0,'fixed');
            DELETE FROM schema_migration_audits WHERE migration_name='price-currency-mismatch-hold-v1';").unwrap();
        for _ in 0..2 {
            price_currency(&mut book.connection, &mut |_| Ok(())).unwrap();
        }
        let profiles: Vec<(String, Option<String>, i64, i64)> = book
            .connection
            .prepare("SELECT id,last_processed_at,journal_input_version,required_journal_semantics_version FROM profiles ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        let invalidated = |id: &str| (id.to_owned(), None, 1, PRICE_CURRENCY_REQUIRED);
        let kept = |id: &str| (id.to_owned(), Some("fixed".to_owned()), 0, 8);
        assert_eq!(
            profiles,
            [
                invalidated("austria"),
                kept("excluded"),
                kept("spelled"),
                invalidated("switched"),
                kept("unpriced"),
                ("unprocessed".to_owned(), None, 0, 0),
            ]
        );
        let audit: String = book
            .connection
            .query_row("SELECT impact_json FROM schema_migration_audits WHERE id='price-currency-mismatch-hold-v1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            audit,
            r#"{"affected_profile_count": 2, "migration": "price-currency-mismatch-hold-v1", "required_journal_semantics_version": 10, "schema_version": 1}"#
        );
    }

    #[test]
    fn bark_onchain_settlement_invalidates_affected_processed_books_once() {
        let txid = "1".repeat(64);
        // Unaffected processed book (only ark-receive, no Bark on-chain row):
        // stays current and writes no audit row.
        let (_root_clean, mut clean) = book();
        clean
            .connection
            .execute_batch(&format!(
                "INSERT INTO workspaces VALUES('ws','clean','fixed');
                 INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES
                   ('clean','ws','Clean','EUR','generic','FIFO','fixed',1,{JOURNAL_CALCULATION_SEMANTICS_VERSION},{JOURNAL_CALCULATION_SEMANTICS_VERSION},'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('wal','ws','clean','Bark','custom','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,excluded,created_at) VALUES
                   ('ark','ws','clean','wal','fp-ark','fixed','inbound','BTC',1000,'{{\"source\":\"btcpay_bark_wallet\",\"part\":\"principal\",\"kind\":\"ark-receive\",\"transaction_hash\":\"{txid}\"}}',0,'fixed');"
            ))
            .unwrap();
        let before = clean.connection.total_changes();
        bark_onchain_settlement(&mut clean.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(clean.connection.total_changes(), before);
        assert_eq!(
            clean
                .connection
                .query_row(
                    "SELECT COUNT(*) FROM schema_migration_audits WHERE migration_name=?",
                    [BARK_ONCHAIN_SETTLEMENT],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap(),
            0
        );
        crate::schema::verify(&clean.connection).unwrap();

        // Processed book with an active Bark send-onchain row or a retained
        // exchange_txid_exact decision is invalidated once, passes schema::verify,
        // and ignores excluded or unprocessed profiles.
        let (_root_aff, mut aff) = book();
        aff.connection
            .execute_batch(&format!(
                "INSERT INTO workspaces VALUES('ws','shop','fixed');
                 INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES
                   ('affected','ws','Affected','EUR','generic','FIFO','fixed',1,{JOURNAL_CALCULATION_SEMANTICS_VERSION},{JOURNAL_CALCULATION_SEMANTICS_VERSION},'fixed'),
                   ('exchange','ws','Exchange','EUR','generic','FIFO','fixed',2,{JOURNAL_CALCULATION_SEMANTICS_VERSION},{JOURNAL_CALCULATION_SEMANTICS_VERSION},'fixed'),
                   ('excluded','ws','Excluded','EUR','generic','FIFO','fixed',0,{JOURNAL_CALCULATION_SEMANTICS_VERSION},{JOURNAL_CALCULATION_SEMANTICS_VERSION},'fixed'),
                   ('unprocessed','ws','Unprocessed','EUR','generic','FIFO',NULL,0,0,0,'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES
                   ('w1','ws','affected','Bark','custom','fixed'),
                   ('w2','ws','excluded','Bark','custom','fixed'),
                   ('w3','ws','unprocessed','Bark','custom','fixed'),
                   ('w4','ws','exchange','River','custom','fixed'),
                   ('w5','ws','exchange','Vault','address','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,excluded,created_at) VALUES
                   ('t1','ws','affected','w1','fp1','fixed','outbound','BTC',30000000,'{{\"source\":\"btcpay_bark_wallet\",\"part\":\"principal\",\"kind\":\"send-onchain\",\"transaction_hash\":\"{txid}\"}}',0,'fixed'),
                   ('t2','ws','excluded','w2','fp2','fixed','outbound','BTC',30000000,'{{\"source\":\"btcpay_bark_wallet\",\"part\":\"principal\",\"kind\":\"offboard\",\"transaction_hash\":\"{txid}\"}}',1,'fixed'),
                   ('t3','ws','unprocessed','w3','fp3','fixed','outbound','BTC',30000000,'{{\"source\":\"btcpay_bark_wallet\",\"part\":\"principal\",\"kind\":\"onchain-send\",\"transaction_hash\":\"{txid}\"}}',0,'fixed'),
                   ('t4','ws','exchange','w4','fp4','fixed','outbound','BTC',30000000,'{{}}',0,'fixed'),
                   ('t5','ws','exchange','w5','fp5','fixed','inbound','BTC',30000000,'{{}}',0,'fixed');
                 INSERT INTO journal_custody_decisions(decision_id,workspace_id,profile_id,source_transaction_id,target_transaction_id,source_observation_hash,source_start_msat,source_end_msat,target_observation_hash,target_start_msat,target_end_msat,source_network,target_network,source_rail,target_rail,source_asset,target_asset,state,basis_state,reason,created_at) VALUES
                   ('{txid}','ws','exchange','t4','t5','{txid}',0,30000000,'{txid}',0,30000000,'main','main','onchain','onchain','BTC','BTC','internal_verified','eligible','exchange_txid_exact','fixed');"
            ))
            .unwrap();
        bark_onchain_settlement(&mut aff.connection, &mut |_| Ok(())).unwrap();
        let after_first = aff.connection.total_changes();
        bark_onchain_settlement(&mut aff.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(aff.connection.total_changes(), after_first);
        let profiles: Vec<(String, Option<String>, i64, i64)> = aff
            .connection
            .prepare("SELECT id,last_processed_at,last_processed_tx_count,journal_input_version FROM profiles ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(
            profiles,
            [
                ("affected".to_owned(), None, 0, 1),
                ("exchange".to_owned(), None, 0, 1),
                ("excluded".to_owned(), Some("fixed".to_owned()), 0, 0),
                ("unprocessed".to_owned(), None, 0, 0),
            ]
        );
        crate::schema::verify(&aff.connection).unwrap();
    }

    #[test]
    fn binance_bitcoin_rails_invalidates_books_the_btc_rail_migration_already_rebuilt() {
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let (_root, mut book) = book();
        let profiles = [
            "segwit",
            "lightning",
            "norail",
            "nullrail",
            "emptyrail",
            "buy",
            "btc",
            "token",
        ];
        let rows = [
            r#"{"coin":"BTC","network":"SEGWITBTC","txId":"t"}"#,
            r#"{"coin":"BTC","network":"LIGHTNING","txId":"t"}"#,
            r#"{"coin":"BTC","txId":"t"}"#,
            r#"{"coin":"BTC","network":null,"txId":"t"}"#,
            r#"{"coin":"BTC","network":"","txId":"t"}"#,
            r#"{"orderNo":"o"}"#,
            r#"{"coin":"BTC","network":"BTC","txId":"t"}"#,
            r#"{"coin":"BTC","network":"BSC","txId":"t"}"#,
        ];
        book.connection
            .execute_batch("INSERT INTO workspaces VALUES('ws','synthetic','fixed');")
            .unwrap();
        for (id, raw) in profiles.iter().zip(rows) {
            book.connection
                .execute_batch(&format!(
                    "INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES('{id}','ws','{id}','EUR','generic','FIFO','fixed',1,{current},{current},'fixed');
                     INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('w{id}','ws','{id}','Binance','binance','fixed');
                     INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,excluded,created_at) VALUES('t{id}','ws','{id}','w{id}','f{id}','fixed','outbound','BTC',1,'{raw}',0,'fixed');"
                ))
                .unwrap();
        }
        // The `BTC` rail migration already ran in this book.
        binance_onchain_scope(&mut book.connection, &mut |_| Ok(())).unwrap();
        book.connection
            .execute_batch("UPDATE profiles SET last_processed_at='fixed'")
            .unwrap();
        binance_bitcoin_rails(&mut book.connection, &mut |_| Ok(())).unwrap();
        let after_first = book.connection.total_changes();
        binance_bitcoin_rails(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), after_first);
        let stale: Vec<String> = book
            .connection
            .prepare("SELECT id FROM profiles WHERE last_processed_at IS NULL ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(
            stale,
            ["emptyrail", "lightning", "norail", "nullrail", "segwit"]
        );
        let audit: String = book
            .connection
            .query_row(
                "SELECT impact_json FROM schema_migration_audits WHERE id=?",
                [BINANCE_BITCOIN_RAILS],
                |r| r.get(0),
            )
            .unwrap();
        assert!(audit.contains(r#""affected_profile_count": 5"#), "{audit}");
        crate::schema::verify(&book.connection).unwrap();
        assert!(!mark_binance_bitcoin_rails_current(&book.connection, "segwit").unwrap());
    }

    #[test]
    fn binance_onchain_scope_invalidates_processed_books_with_on_chain_rows_once() {
        let txid = "a".repeat(64);
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let row = |network: &str, transfer: &str| {
            format!(
                "{{\"coin\":\"BTC\",\"network\":\"{network}\",\"transferType\":{transfer},\"txId\":\"{txid}\"}}"
            )
        };
        let (_root, mut book) = book();
        book.connection
            .execute_batch(&format!(
                "INSERT INTO workspaces VALUES('ws','synthetic','fixed');
                 INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES
                   ('affected','ws','A','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
                   ('internal','ws','I','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
                   ('notxid','ws','N','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
                   ('rail','ws','R','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
                   ('token','ws','T','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
                   ('excluded','ws','E','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
                   ('custom','ws','C','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
                   ('unprocessed','ws','U','EUR','generic','FIFO',NULL,0,0,0,'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES
                   ('wa','ws','affected','Binance','binance','fixed'),
                   ('wi','ws','internal','Binance','binance','fixed'),
                   ('wn','ws','notxid','Binance','binance','fixed'),
                   ('wr','ws','rail','Binance','binance','fixed'),
                   ('wt','ws','token','Binance','binance','fixed'),
                   ('we','ws','excluded','Binance','binance','fixed'),
                   ('wc','ws','custom','Other','custom','fixed'),
                   ('wu','ws','unprocessed','Binance','binance','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,excluded,created_at) VALUES
                   ('ta','ws','affected','wa','fa','fixed','outbound','BTC',1,'{on_chain}',0,'fixed'),
                   ('ti','ws','internal','wi','fi','fixed','outbound','BTC',1,'{internal}',0,'fixed'),
                   ('tn','ws','notxid','wn','fn','fixed','outbound','BTC',1,'{no_txid}',0,'fixed'),
                   ('tr','ws','rail','wr','fr','fixed','outbound','BTC',1,'{lightning}',0,'fixed'),
                   ('tt','ws','token','wt','ft','fixed','outbound','BTC',1,'{token}',0,'fixed'),
                   ('te','ws','excluded','we','fe','fixed','outbound','BTC',1,'{on_chain}',1,'fixed'),
                   ('tc','ws','custom','wc','fc','fixed','outbound','BTC',1,'{on_chain}',0,'fixed'),
                   ('tu','ws','unprocessed','wu','fu','fixed','outbound','BTC',1,'{on_chain}',0,'fixed');",
                on_chain = row("BTC", "0"),
                internal = row("BTC", "1"),
                no_txid = r#"{"coin":"BTC","network":"BTC","transferType":0,"id":"w-1"}"#,
                lightning = row("LIGHTNING", "0"),
                token = row("BSC", "0"),
            ))
            .unwrap();
        binance_onchain_scope(&mut book.connection, &mut |_| Ok(())).unwrap();
        let after_first = book.connection.total_changes();
        binance_onchain_scope(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), after_first);
        let profiles: Vec<(String, Option<String>, i64)> = book
            .connection
            .prepare("SELECT id,last_processed_at,journal_input_version FROM profiles ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        let kept = |id: &str| (id.to_owned(), Some("fixed".to_owned()), 0);
        assert_eq!(
            profiles,
            [
                ("affected".to_owned(), None, 1),
                kept("custom"),
                kept("excluded"),
                // Every row on the `BTC` rail gets mainnet scope, chain
                // identity or not; other rails are `binance-bitcoin-rails-v1`'s.
                ("internal".to_owned(), None, 1),
                ("notxid".to_owned(), None, 1),
                kept("rail"),
                kept("token"),
                ("unprocessed".to_owned(), None, 0),
            ]
        );
        let audit: String = book
            .connection
            .query_row(
                "SELECT impact_json FROM schema_migration_audits WHERE id=?",
                [BINANCE_ONCHAIN_SCOPE],
                |r| r.get(0),
            )
            .unwrap();
        assert!(audit.contains(r#""affected_profile_count": 3"#), "{audit}");
        crate::schema::verify(&book.connection).unwrap();
        // Recorded already: a later processing run inserts nothing.
        assert!(!mark_binance_onchain_scope_current(&book.connection, "affected").unwrap());
    }

    /// Only processed books holding an active platform BTC row without a
    /// txid beside another wallet's BTC row are invalidated, once.
    #[test]
    fn exchange_amount_time_invalidates_books_with_platform_rows_without_txid_once() {
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let txid = "b".repeat(64);
        let (_root, mut book) = book();
        let mut sql = format!(
            "INSERT INTO workspaces VALUES('ws','synthetic','fixed');
             INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES
               ('affected','ws','A','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('typed','ws','T','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('raw','ws','R','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('nonhex','ws','N','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('alone','ws','L','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('excluded','ws','E','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('sale','ws','S','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('unobserved','ws','O','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('unprocessed','ws','U','EUR','generic','FIFO',NULL,0,0,0,'fixed');"
        );
        // (profile, platform row raw_json, its external_id_kind, its kind,
        // excluded, whether the profile also has an own wallet row and
        // whether its backend observed it). A row naming a txid, typed
        // without a usable id or a 64-character `txId` that is no hex, is
        // left out: custody never matches it by amount (`names_txid`).
        for (profile, raw, kind, row_kind, excluded, own, observed) in [
            (
                "affected",
                "{\"type\":\"1\"}",
                "",
                "withdrawal",
                0,
                true,
                true,
            ),
            ("typed", "{}", "txid", "withdrawal", 0, true, true),
            (
                "raw",
                &*format!("{{\"txid\":\"{txid}\"}}"),
                "",
                "",
                0,
                true,
                true,
            ),
            (
                "nonhex",
                &*format!("{{\"txId\":\"{}\"}}", "z".repeat(64)),
                "",
                "deposit",
                0,
                true,
                true,
            ),
            ("alone", "{}", "", "", 0, false, false),
            ("excluded", "{}", "", "", 1, true, true),
            ("sale", "{}", "", "sell", 0, true, true),
            ("unobserved", "{}", "", "", 0, true, false),
            ("unprocessed", "not json", "", "", 0, true, true),
        ] {
            sql.push_str(&format!(
                "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('x-{profile}','ws','{profile}','Bitstamp','bitstamp','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,external_id_kind,kind,excluded,created_at) VALUES('tx-{profile}','ws','{profile}','x-{profile}','fx-{profile}','fixed','outbound','BTC',1,'{raw}',NULLIF('{kind}',''),NULLIF('{row_kind}',''),{excluded},'fixed');"
            ));
            if own {
                sql.push_str(&format!(
                    "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('o-{profile}','ws','{profile}','Cold','address','fixed');
                     INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,excluded,created_at) VALUES('to-{profile}','ws','{profile}','o-{profile}','fo-{profile}','fixed','inbound','BTC',1,0,'fixed');"
                ));
            }
            if observed {
                let hash = "c".repeat(64);
                sql.push_str(&format!(
                    "INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,fee_attribution,observed_at,updated_at) VALUES('to-{profile}','ws','{profile}','o-{profile}',1,'[\"o\"]','[\"esplora\"]','bitcoin','main','r','{hash}','{hash}','exact','fixed','fixed');"
                ));
            }
        }
        book.connection.execute_batch(&sql).unwrap();
        exchange_amount_time(&mut book.connection, &mut |_| Ok(())).unwrap();
        let after_first = book.connection.total_changes();
        exchange_amount_time(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), after_first);
        let profiles: Vec<(String, Option<String>, i64)> = book
            .connection
            .prepare("SELECT id,last_processed_at,journal_input_version FROM profiles ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        let kept = |id: &str| (id.to_owned(), Some("fixed".to_owned()), 0);
        assert_eq!(
            profiles,
            [
                ("affected".to_owned(), None, 1),
                kept("alone"),
                kept("excluded"),
                kept("nonhex"),
                kept("raw"),
                kept("sale"),
                kept("typed"),
                kept("unobserved"),
                ("unprocessed".to_owned(), None, 0),
            ]
        );
        crate::schema::verify(&book.connection).unwrap();
        assert!(!mark_exchange_amount_time_current(&book.connection, "affected").unwrap());
    }

    /// Only processed books holding an active platform BTC row whose
    /// payment hash an active row of another wallet names are invalidated,
    /// once.
    #[test]
    fn exchange_lightning_hash_invalidates_books_with_a_shared_platform_hash_once() {
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let hash = "a".repeat(64);
        let (_root, mut book) = book();
        let mut sql = String::from("INSERT INTO workspaces VALUES('ws','synthetic','fixed');");
        // (profile, platform row hash, the other wallet's hash, its
        // excluded flag, whether the other row sits in the platform wallet).
        let upper = hash.to_uppercase();
        for (profile, platform, other, excluded, same_wallet) in [
            ("affected", &*hash, &*upper, 0, false),
            ("lonely", &*hash, "", 0, false),
            ("other", &*hash, &*"b".repeat(64), 0, false),
            ("excluded", &*hash, &*hash, 1, false),
            ("same", &*hash, &*hash, 0, true),
            ("short", "abc", "abc", 0, false),
        ] {
            sql.push_str(&format!(
                "INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES('{profile}','ws','{profile}','EUR','generic','FIFO','fixed',1,{current},{current},'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('x-{profile}','ws','{profile}','Strike','strike','fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('o-{profile}','ws','{profile}','Phoenix','phoenix','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,payment_hash,excluded,created_at) VALUES('tx-{profile}','ws','{profile}','x-{profile}','fx-{profile}','fixed','outbound','BTC',1,'{platform}',0,'fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,payment_hash,excluded,created_at) VALUES('to-{profile}','ws','{profile}','{}-{profile}','fo-{profile}','fixed','inbound','BTC',1,NULLIF('{other}',''),{excluded},'fixed');",
                if same_wallet { "x" } else { "o" }
            ));
        }
        book.connection.execute_batch(&sql).unwrap();
        exchange_lightning_hash(&mut book.connection, &mut |_| Ok(())).unwrap();
        let after_first = book.connection.total_changes();
        exchange_lightning_hash(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), after_first);
        let stale: Vec<String> = book
            .connection
            .prepare("SELECT id FROM profiles WHERE last_processed_at IS NULL ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(stale, ["affected"]);
        crate::schema::verify(&book.connection).unwrap();
        assert!(!mark_exchange_lightning_hash_current(&book.connection, "affected").unwrap());
    }

    /// `btcpay-chain-links-v1` selects, once, a processed book whose BTCPay
    /// on-chain wallet-source row names a txid another wallet's row names
    /// (as its id or in its raw object); not a Bark wallet's, an excluded
    /// counterpart's, a row of the same wallet's, or a lone send's book.
    #[test]
    fn btcpay_chain_links_invalidates_books_sharing_a_btcpay_txid_once() {
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let txid = "c".repeat(64);
        let upper = txid.to_uppercase();
        let raw = format!(r#"{{"txid": "{txid}"}}"#);
        let (_root, mut book) = book();
        let mut sql = String::from("INSERT INTO workspaces VALUES('ws','synthetic','fixed');");
        // (profile, BTCPay config, other row's external id, its raw json,
        // its excluded flag, whether it sits in the BTCPay wallet).
        let chain = r#"{"sync_source": "btcpay", "payment_method_id": "BTC-CHAIN"}"#;
        let bark = r#"{"sync_source": "btcpay", "payment_method_id": "btc_ark"}"#;
        for (profile, config, other, other_raw, excluded, same) in [
            ("affected", chain, &*upper, "{}", 0, false),
            ("raw", chain, "kraken:LD1", &*raw, 0, false),
            ("lonely", chain, "x", "{}", 0, false),
            ("bark", bark, &*txid, "{}", 0, false),
            ("plain", "{}", &*txid, "{}", 0, false),
            ("broken", "not json", &*txid, "{}", 0, false),
            ("excluded", chain, &*txid, "{}", 1, false),
            ("same", chain, &*txid, "{}", 0, true),
        ] {
            sql.push_str(&format!(
                "INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES('{profile}','ws','{profile}','EUR','generic','FIFO','fixed',1,{current},{current},'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,config_json,created_at) VALUES('p-{profile}','ws','{profile}','BTCPay','custom','{config}','fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('o-{profile}','ws','{profile}','Cold','address','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,amount_includes_fee,excluded,created_at) VALUES('tp-{profile}','ws','{profile}','p-{profile}','{txid}','fp-{profile}','fixed','outbound','BTC',1,1,0,'fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,raw_json,excluded,created_at) VALUES('to-{profile}','ws','{profile}','{}-{profile}','{other}','fo-{profile}','fixed','inbound','BTC',1,'{other_raw}',{excluded},'fixed');",
                if same { "p" } else { "o" }
            ));
        }
        book.connection.execute_batch(&sql).unwrap();
        btcpay_chain_links(&mut book.connection, &mut |_| Ok(())).unwrap();
        let after_first = book.connection.total_changes();
        btcpay_chain_links(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), after_first);
        let stale: Vec<String> = book
            .connection
            .prepare("SELECT id FROM profiles WHERE last_processed_at IS NULL ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(stale, ["affected", "raw"]);
        crate::schema::verify(&book.connection).unwrap();
        assert!(!mark_btcpay_chain_links_current(&book.connection, "affected").unwrap());
    }

    /// `platform-lightning-off-chain-v1` selects, once, a processed book
    /// holding an active platform (or custom) BTC row that mentions
    /// Lightning or an internal move or names a payment hash, also when the
    /// book already carries the `exchange-lightning-hash-v1` audit the
    /// released build wrote; not an address wallet's, an excluded, a non-BTC
    /// or a plain platform row's book.
    #[test]
    fn platform_lightning_off_chain_invalidates_books_with_lightning_platform_rows_once() {
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let hash = "d".repeat(64);
        let strike = r#"{"_strike_lightning": true}"#;
        let internal = r#"{"normalized_network": "Internal"}"#;
        let (_root, mut book) = book();
        let mut sql = String::from(
            "INSERT INTO workspaces VALUES('ws','synthetic','fixed');
             INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES('exchange-lightning-hash-v1','exchange-lightning-hash-v1',1,'{}','fixed');",
        );
        // (profile, wallet kind, raw json, payment hash, excluded, asset).
        for (profile, kind, raw, payment_hash, excluded, asset) in [
            ("strike", "strike", strike, "", 0, "BTC"),
            ("internal", "kraken", internal, "", 0, "BTC"),
            ("hash", "river", "{}", &*hash, 0, "BTC"),
            (
                "bound",
                "custom",
                r#"{"Method": "Lightning"}"#,
                "",
                0,
                "BTC",
            ),
            ("address", "address", strike, &*hash, 0, "BTC"),
            ("excluded", "strike", strike, "", 1, "BTC"),
            ("asset", "kraken", internal, "", 0, "ETH"),
            ("plain", "kraken", "{}", "", 0, "BTC"),
        ] {
            sql.push_str(&format!(
                "INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES('{profile}','ws','{profile}','EUR','generic','FIFO','fixed',1,{current},{current},'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('w-{profile}','ws','{profile}','W','{kind}','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,payment_hash,raw_json,excluded,created_at) VALUES('t-{profile}','ws','{profile}','w-{profile}','x','fp-{profile}','fixed','outbound','{asset}',1,'{payment_hash}','{raw}',{excluded},'fixed');"
            ));
        }
        book.connection.execute_batch(&sql).unwrap();
        platform_lightning_off_chain(&mut book.connection, &mut |_| Ok(())).unwrap();
        let after_first = book.connection.total_changes();
        platform_lightning_off_chain(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), after_first);
        let stale: Vec<String> = book
            .connection
            .prepare("SELECT id FROM profiles WHERE last_processed_at IS NULL ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(stale, ["bound", "hash", "internal", "strike"]);
        crate::schema::verify(&book.connection).unwrap();
        assert!(!mark_platform_lightning_off_chain_current(&book.connection, "strike").unwrap());
    }

    /// Only processed books holding active BTC rows of two wallets naming
    /// one payment hash (any wallet kind, compared case-insensitively) are
    /// invalidated, once.
    #[test]
    fn own_lightning_hash_invalidates_books_with_a_hash_in_two_wallets_once() {
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let hash = "a".repeat(64);
        let upper = hash.to_uppercase();
        let (_root, mut book) = book();
        let mut sql = String::from("INSERT INTO workspaces VALUES('ws','synthetic','fixed');");
        // (profile, first row's hash, the second row's hash, its excluded
        // flag, whether it sits in the first row's wallet, its asset).
        for (profile, first, second, excluded, same_wallet, asset) in [
            ("affected", &*hash, &*upper, 0, false, "BTC"),
            ("lonely", &*hash, "", 0, false, "BTC"),
            ("other", &*hash, &*"b".repeat(64), 0, false, "BTC"),
            ("excluded", &*hash, &*hash, 1, false, "BTC"),
            ("same", &*hash, &*hash, 0, true, "BTC"),
            ("short", "abc", "abc", 0, false, "BTC"),
            ("liquid", &*hash, &*hash, 0, false, "LBTC"),
        ] {
            sql.push_str(&format!(
                "INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES('{profile}','ws','{profile}','EUR','generic','FIFO','fixed',1,{current},{current},'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('a-{profile}','ws','{profile}','Node','coreln','fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('b-{profile}','ws','{profile}','Shop','custom','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,payment_hash,excluded,created_at) VALUES('ta-{profile}','ws','{profile}','a-{profile}','fa-{profile}','fixed','outbound','BTC',1,'{first}',0,'fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,payment_hash,excluded,created_at) VALUES('tb-{profile}','ws','{profile}','{}-{profile}','fb-{profile}','fixed','inbound','{asset}',1,NULLIF('{second}',''),{excluded},'fixed');",
                if same_wallet { "a" } else { "b" }
            ));
        }
        book.connection.execute_batch(&sql).unwrap();
        own_lightning_hash(&mut book.connection, &mut |_| Ok(())).unwrap();
        let after_first = book.connection.total_changes();
        own_lightning_hash(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), after_first);
        let stale: Vec<String> = book
            .connection
            .prepare("SELECT id FROM profiles WHERE last_processed_at IS NULL ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(stale, ["affected"]);
        crate::schema::verify(&book.connection).unwrap();
        assert!(!mark_own_lightning_hash_current(&book.connection, "affected").unwrap());
        assert!(!mark_own_lightning_hash_current(&book.connection, "lonely").unwrap());
    }

    #[test]
    fn keyed_wasabi_history_invalidates_once() {
        let (_root, mut book) = book();
        let conn = &mut book.connection;
        conn.execute_batch("INSERT INTO workspaces VALUES('ws','synthetic','fixed');
            INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,last_processed_at,created_at) VALUES('p','ws','Test','EUR','generic','fixed','fixed');
            INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('w','ws','p','Main','wasabi','fixed');
            INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,created_at)
            VALUES('t','ws','p','w','f','fixed','outbound','BTC',0,'{\"source\":\"wasabi_gethistory\"}','fixed')").unwrap();
        let version = |c: &Connection| {
            c.query_row("SELECT journal_input_version FROM profiles", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
        };
        let initial = version(conn);
        shared_transactions(conn, &mut |_| Ok(())).unwrap();
        assert_eq!(version(conn), initial);
        conn.execute("UPDATE wallets SET kind='descriptor'", [])
            .unwrap();
        shared_transactions(conn, &mut |_| Ok(())).unwrap();
        assert_eq!(version(conn), initial + 1);
        assert!(!mark_wasabi_legs_current(conn, "p").unwrap());
        shared_transactions(conn, &mut |_| Ok(())).unwrap();
        assert_eq!(version(conn), initial + 1);
    }

    #[test]
    fn shared_transactions_invalidate_only_observed_active_profiles_once() {
        let version = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let (root, book) = book();
        let mut sql = String::from("INSERT INTO workspaces VALUES('ws','synthetic','fixed');");
        for (profile, boundary, excluded, observed) in [
            ("affected", "collaborative", 0, true),
            ("remix", "coinjoin", 0, true),
            ("electrum", "", 0, true),
            ("plain", "", 0, true),
            ("import", "collaborative", 0, false),
            ("excluded", "payjoin", 1, true),
        ] {
            sql.push_str(&format!(
                "INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES('{profile}','ws','{profile}','EUR','generic','FIFO','fixed',1,{version},{version},'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('w-{profile}','ws','{profile}','Main','descriptor','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,privacy_boundary,excluded,created_at) VALUES('tx-{profile}','ws','{profile}','w-{profile}','f-{profile}','fixed','outbound','BTC',0,'{boundary}',{excluded},'fixed');"
            ));
            if observed {
                sql.push_str(&format!(
                    "INSERT INTO chain_observation_provenance VALUES('tx-{profile}','ws','{profile}','w-{profile}',1,'[]','[]','bitcoin','main','test','graph','amount','implicit_wallet_delta','fixed','fixed');"
                ));
            }
        }
        sql.push_str("UPDATE chain_observation_provenance SET fee_attribution='exact' WHERE profile_id='plain';");
        book.connection.execute_batch(&sql).unwrap();
        drop(book);
        let mut versions = None;
        for _ in 0..2 {
            let book =
                crate::Book::open_migrating(root.path(), crate::OpenOptions::default(), true)
                    .unwrap();
            let stale: Vec<String> = book
                .connection
                .prepare("SELECT id FROM profiles WHERE last_processed_at IS NULL ORDER BY id")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<std::result::Result<_, _>>()
                .unwrap();
            assert_eq!(stale, ["affected", "electrum", "remix"]);
            let version: i64 = book
                .connection
                .query_row("SELECT SUM(journal_input_version) FROM profiles", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(*versions.get_or_insert(version), version);
            assert!(!mark_shared_transactions_current(&book.connection, "affected").unwrap());
        }
    }

    /// A file wallet's row another on-chain wallet holds in the same direction
    /// invalidates once; the other side of a payment, an exchange, an excluded
    /// copy and two synced wallets do not.
    #[test]
    fn same_wallets_invalidate_only_books_with_a_shared_history_once() {
        let version = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let (root, book) = book();
        let mut sql = String::from("INSERT INTO workspaces VALUES('ws','synthetic','fixed');");
        for (profile, kinds, directions, excluded) in [
            ("affected", ["wasabi", "xpub"], ["inbound", "inbound"], 0),
            (
                "files",
                ["custom", "ledgerlive"],
                ["outbound", "outbound"],
                0,
            ),
            ("payment", ["wasabi", "xpub"], ["outbound", "inbound"], 0),
            ("exchange", ["wasabi", "kraken"], ["inbound", "inbound"], 0),
            ("resolved", ["wasabi", "xpub"], ["inbound", "inbound"], 1),
            ("synced", ["descriptor", "xpub"], ["inbound", "inbound"], 0),
        ] {
            sql.push_str(&format!("INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES('{profile}','ws','{profile}','EUR','generic','FIFO','fixed',1,{version},{version},'fixed');"));
            for n in 0..2 {
                let (kind, direction) = (kinds[n], directions[n]);
                let excluded = if n == 0 { excluded } else { 0 };
                sql.push_str(&format!(
                    "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('{profile}-{n}','ws','{profile}','{n}','{kind}','fixed');
                     INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,external_id,fingerprint,occurred_at,direction,asset,amount,excluded,created_at) VALUES('t-{profile}-{n}','ws','{profile}','{profile}-{n}','{}','f-{profile}-{n}','fixed','{direction}','BTC',1,{excluded},'fixed');",
                    "ab".repeat(32)
                ));
            }
        }
        book.connection.execute_batch(&sql).unwrap();
        drop(book);
        for _ in 0..2 {
            let book =
                crate::Book::open_migrating(root.path(), crate::OpenOptions::default(), true)
                    .unwrap();
            let stale: Vec<String> = book
                .connection
                .prepare("SELECT id FROM profiles WHERE last_processed_at IS NULL ORDER BY id")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<std::result::Result<_, _>>()
                .unwrap();
            assert_eq!(stale, ["affected", "files"]);
            assert!(!mark_same_wallets_current(&book.connection, "affected").unwrap());
        }
    }

    /// `stored-total-prices-v1` invalidates, once, the processed books whose
    /// tax result the reading of a total changes, and no other.
    #[test]
    fn stored_totals_invalidate_only_books_whose_result_changes_once() {
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let (root, book) = book();
        let mut sql = String::from("INSERT INTO workspaces VALUES('ws','synthetic','fixed');");
        let (none, trade) = ("NULL", "'exchange_execution'");
        // (profile, direction, amount, fee, fee inside, rate, value, source, excluded).
        for (profile, direction, amount, fee, inside, rate, value, source, excluded) in [
            ("affected", "outbound", 51, 1, 1, none, "30000", none, 0),
            ("feeonly", "outbound", 1, 1, 1, none, "600", none, 0),
            ("sold", "outbound", 51, 1, 1, "60000", "30600", trade, 0),
            ("traded", "inbound", 100, 0, 0, "50000", "50010", trade, 0),
            ("agreed", "outbound", 51, 1, 1, "60000", "30000", trade, 0),
            ("charged", "outbound", 1, 1, 1, "60000", "600", trade, 0),
            ("excluded", "outbound", 51, 1, 1, none, "30000", none, 1),
            ("feeless", "outbound", 50, 0, 1, none, "30000", none, 0),
            ("ontop", "outbound", 50, 1, 0, none, "30000", none, 0),
            ("quoted", "inbound", 100, 0, 0, "50000", "50010", none, 0),
            ("rated", "outbound", 51, 1, 1, "60000", "30000", none, 0),
            ("received", "inbound", 51, 1, 1, none, "30000", none, 0),
            ("settled", "inbound", 100, 0, 0, "50010", "50010", trade, 0),
            ("unpriced", "outbound", 51, 1, 1, none, none, none, 0),
        ] {
            sql.push_str(&format!(
                "INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES('{profile}','ws','{profile}','EUR','generic','FIFO','fixed',1,{current},{current},'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('w-{profile}','ws','{profile}','Main','custom','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,amount_includes_fee,fiat_currency,fiat_rate,fiat_value,pricing_source_kind,excluded,created_at) VALUES('tx-{profile}','ws','{profile}','w-{profile}','f-{profile}','fixed','{direction}','BTC',{amount}000000000,{fee}000000000,{inside},'EUR',{rate},{value},{source},{excluded},'fixed');"
            ));
        }
        book.connection.execute_batch(&sql).unwrap();
        drop(book);
        // The product open path runs the step (`compat::ordered`), once.
        let open = || {
            crate::Book::open_migrating(root.path(), crate::OpenOptions::default(), true).unwrap()
        };
        let state = |book: &crate::Book| -> (String, i64) {
            book.connection
                .query_row(
                    "SELECT group_concat(CASE WHEN last_processed_at IS NULL THEN id END), SUM(journal_input_version) FROM (SELECT * FROM profiles ORDER BY id)",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap()
        };
        let book = open();
        let first = state(&book);
        assert_eq!(first.0, "affected,sold,traded");
        assert!(!mark_stored_total_prices_current(&book.connection, "affected").unwrap());
        drop(book);
        assert_eq!(state(&open()), first);
    }

    /// `reviewed-residual-network-fee-v1` invalidates, once, the processed
    /// books with an active component whose attested network fee leg comes
    /// from a source row that records a miner fee, also when the source leg
    /// keeps only its anchor id. A draft component, a plain observed-fee leg,
    /// a source without a fee, and an excluded source are left alone.
    #[test]
    fn residual_network_fee_invalidates_books_with_an_attested_fee_beside_a_miner_fee_once() {
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let (root, book) = book();
        let mut sql = String::from("INSERT INTO workspaces VALUES('ws','synthetic','fixed');");
        let (attested, observed) = ("reviewed_residual:network_fee", "observed_network_fee");
        // (profile, component state, fee leg notes, source fee, excluded, anchor only).
        for (profile, state, notes, fee, excluded, anchor_only) in [
            ("affected", "active", attested, 1_000_000, 0, false),
            ("anchored", "active", attested, 1_000_000, 0, true),
            ("draft", "draft", attested, 1_000_000, 0, false),
            ("observed", "active", observed, 1_000_000, 0, false),
            ("feeless", "active", attested, 0, 0, false),
            ("excluded", "active", attested, 1_000_000, 1, false),
        ] {
            let (leg_tx, leg_anchor) = if anchor_only {
                ("NULL".to_owned(), format!("'tx-{profile}'"))
            } else {
                (format!("'tx-{profile}'"), format!("'tx-{profile}'"))
            };
            sql.push_str(&format!(
                "INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES('{profile}','ws','{profile}','EUR','generic','FIFO','fixed',1,{current},{current},'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('w-{profile}','ws','{profile}','Main','descriptor','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,fee,excluded,created_at) VALUES('tx-{profile}','ws','{profile}','w-{profile}','f-{profile}','fixed','outbound','BTC',2499000000,{fee},{excluded},'fixed');
                 INSERT INTO custody_components(id,lineage_id,workspace_id,profile_id,revision,component_type,state,created_at) VALUES('c-{profile}','c-{profile}','ws','{profile}',1,'manual_bridge','{state}','fixed');
                 INSERT INTO custody_component_legs(id,component_id,workspace_id,profile_id,ordinal,role,rail,asset,exposure,conservation_unit,amount_msat,transaction_id,anchor_transaction_id,notes,created_at) VALUES
                   ('s-{profile}','c-{profile}','ws','{profile}',0,'source','bitcoin','BTC','bitcoin','msat',2500000000,{leg_tx},{leg_anchor},NULL,'fixed'),
                   ('f-{profile}','c-{profile}','ws','{profile}',1,'fee','bitcoin','BTC','bitcoin','msat',2000000,NULL,NULL,'{notes}','fixed');"
            ));
        }
        book.connection.execute_batch(&sql).unwrap();
        drop(book);
        // The product open path runs the step (`compat::ordered`), once.
        let open = || {
            crate::Book::open_migrating(root.path(), crate::OpenOptions::default(), true).unwrap()
        };
        let book = open();
        let state = |book: &crate::Book| -> (Vec<String>, i64) {
            let stale = book
                .connection
                .prepare("SELECT id FROM profiles WHERE last_processed_at IS NULL ORDER BY id")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<std::result::Result<_, _>>()
                .unwrap();
            let versions = book
                .connection
                .query_row("SELECT SUM(journal_input_version) FROM profiles", [], |r| {
                    r.get(0)
                })
                .unwrap();
            (stale, versions)
        };
        let first = state(&book);
        assert_eq!(first.0, ["affected", "anchored"]);
        assert!(!mark_residual_network_fee_current(&book.connection, "affected").unwrap());
        drop(book);
        assert_eq!(state(&open()), first);
    }

    /// Only processed books holding an active Bark on-chain principal row
    /// are invalidated, once, also when `bark-onchain-settlement-v1` already
    /// rebuilt them.
    #[test]
    fn bark_custody_parity_invalidates_books_with_bark_onchain_rows_once() {
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let txid = "a".repeat(64);
        let (_root, mut book) = book();
        let mut sql = String::from(
            "INSERT INTO workspaces VALUES('ws','synthetic','fixed');
             INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES('bark-onchain-settlement-v1','bark-onchain-settlement-v1',1,'{}','fixed');",
        );
        // (profile, raw kind, part, transaction hash, excluded flag).
        for (profile, kind, part, hash, excluded) in [
            ("affected", "onchain-receive", "principal", &*txid, 0),
            ("send", "send-onchain", "principal", &*txid, 0),
            ("ark", "ark-send", "principal", &*txid, 0),
            ("fee", "send-onchain", "fee", &*txid, 0),
            ("pending", "offboard", "principal", "", 0),
            ("excluded", "offboard", "principal", &*txid, 1),
        ] {
            let raw = format!(
                r#"{{"source":"btcpay_bark_wallet","part":"{part}","kind":"{kind}","transaction_hash":"{hash}"}}"#
            );
            sql.push_str(&format!(
                "INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES('{profile}','ws','{profile}','EUR','generic','FIFO','fixed',1,{current},{current},'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('b-{profile}','ws','{profile}','Bark','custom','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,excluded,created_at) VALUES('tx-{profile}','ws','{profile}','b-{profile}','f-{profile}','fixed','inbound','BTC',1,'{raw}',{excluded},'fixed');"
            ));
        }
        book.connection.execute_batch(&sql).unwrap();
        bark_custody_parity(&mut book.connection, &mut |_| Ok(())).unwrap();
        let after_first = book.connection.total_changes();
        bark_custody_parity(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), after_first);
        let stale: Vec<String> = book
            .connection
            .prepare("SELECT id FROM profiles WHERE last_processed_at IS NULL ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(stale, ["affected", "send"]);
        crate::schema::verify(&book.connection).unwrap();
        assert!(!mark_bark_custody_parity_current(&book.connection, "affected").unwrap());
    }

    #[test]
    fn checking_an_import_for_recorded_counterparts_does_not_scan_each_pair() {
        let (_root, book) = book();
        let conn = book.connection();
        seed(conn);
        // A single wallet cannot have a recorded counterpart. Repeated
        // equal amounts and distinct amounts both occur in long exports.
        conn.execute_batch(
            "UPDATE wallets SET kind='kraken' WHERE id='wal';
             INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at)
             VALUES('other','ws','at','Other','ledgerlive','fixed');",
        )
        .unwrap();
        let steps = |first: usize, last: usize| {
            conn.execute_batch(&format!(
                "WITH RECURSIVE seq(i) AS (SELECT {first} UNION ALL SELECT i+1 FROM seq WHERE i<{last})
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,kind,created_at)
                 SELECT 'x'||i,'ws','at','wal','x'||i,'fixed',
                 CASE WHEN i%2=0 THEN 'inbound' ELSE 'outbound' END,'BTC',
                 CASE WHEN i%3=0 THEN i ELSE 10 END,'deposit','fixed' FROM seq;"
            ))
            .unwrap();
            let probe = |sql: String| {
                let mut statement = conn.prepare(&sql).unwrap();
                assert!(!statement
                    .query_row(["at"], |r| r.get::<_, bool>(0))
                    .unwrap());
                statement.get_status(rusqlite::StatementStatus::VmStep)
            };
            let at_open = EXCHANGE_RECORDED_COUNTERPART_ROW_SQL.replace("?1", "profiles.id");
            [
                probe(format!("SELECT {EXCHANGE_RECORDED_COUNTERPART_ROW_SQL}")),
                probe(format!("SELECT {at_open} FROM profiles WHERE id=?1")),
            ]
        };
        let small = steps(1, 200);
        let large = steps(201, 800);
        for (before, after) in small.into_iter().zip(large) {
            assert!(after < before * 8, "200 rows: {before}, 800 rows: {after}");
        }
    }

    /// `exchange-recorded-counterpart-v1` selects a processed book whose
    /// platform movement row sits beside another wallet's BTC row no backend
    /// observed: a file import, or a second platform account.
    #[test]
    fn exchange_recorded_counterpart_invalidates_books_with_unobserved_rows_once() {
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let (_root, mut book) = book();
        let mut sql = String::from("INSERT INTO workspaces VALUES('ws','synthetic','fixed');");
        // (profile, its platform row's kind, the other wallet's kind or none,
        // whether a backend observed its row, whether that row is excluded,
        // whether the book was processed).
        for (profile, row_kind, other, observed, excluded, processed) in [
            ("file", "withdrawal", Some("ledgerlive"), false, 0, true),
            ("platforms", "deposit", Some("kraken"), false, 0, true),
            ("observed", "withdrawal", Some("address"), true, 0, true),
            ("alone", "withdrawal", None, false, 0, true),
            ("excluded", "withdrawal", Some("ledgerlive"), false, 1, true),
            ("sale", "sell", Some("ledgerlive"), false, 0, true),
            (
                "unprocessed",
                "withdrawal",
                Some("ledgerlive"),
                false,
                0,
                false,
            ),
            ("untyped", "withdrawal", Some("custom"), false, 0, true),
            ("unequal", "withdrawal", Some("ledgerlive"), false, 0, true),
            (
                "migration",
                "withdrawal",
                Some("cointracking"),
                false,
                0,
                true,
            ),
        ] {
            let (at, count, version) = if processed {
                ("'fixed'", 1, current)
            } else {
                ("NULL", 0, 0)
            };
            sql.push_str(&format!(
                "INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES('{profile}','ws','{profile}','EUR','generic','FIFO',{at},{count},{version},{version},'fixed');
                 INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('x-{profile}','ws','{profile}','Bitstamp','bitstamp','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,kind,excluded,created_at) VALUES('tx-{profile}','ws','{profile}','x-{profile}','fx-{profile}','fixed','outbound','BTC',1,'{{}}','{row_kind}',0,'fixed');"
            ));
            // A row of another wallet names a txid (typed), except the
            // untyped generic one; only that, or another platform's row,
            // could be a recorded counterpart.
            let typed = if profile == "untyped" { "" } else { "txid" };
            // ... of the platform row's principal, except the unequal one.
            let amount = if profile == "unequal" { 2 } else { 1 };
            if let Some(kind) = other {
                sql.push_str(&format!(
                    "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('o-{profile}','ws','{profile}','Other','{kind}','fixed');
                     INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,excluded,external_id_kind,created_at) VALUES('to-{profile}','ws','{profile}','o-{profile}','fo-{profile}','fixed','inbound','BTC',{amount},{excluded},NULLIF('{typed}',''),'fixed');"
                ));
            }
            if observed {
                let hash = "c".repeat(64);
                sql.push_str(&format!(
                    "INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,fee_attribution,observed_at,updated_at) VALUES('to-{profile}','ws','{profile}','o-{profile}',1,'[\"o\"]','[\"esplora\"]','bitcoin','main','r','{hash}','{hash}','exact','fixed','fixed');"
                ));
            }
        }
        book.connection.execute_batch(&sql).unwrap();
        exchange_recorded_counterpart(&mut book.connection, &mut |_| Ok(())).unwrap();
        let after_first = book.connection.total_changes();
        exchange_recorded_counterpart(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), after_first);
        let profiles: Vec<(String, Option<String>, i64)> = book
            .connection
            .prepare("SELECT id,last_processed_at,journal_input_version FROM profiles ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        let kept = |id: &str| (id.to_owned(), Some("fixed".to_owned()), 0);
        assert_eq!(
            profiles,
            [
                kept("alone"),
                kept("excluded"),
                ("file".to_owned(), None, 1),
                kept("migration"),
                kept("observed"),
                ("platforms".to_owned(), None, 1),
                kept("sale"),
                kept("unequal"),
                ("unprocessed".to_owned(), None, 0),
                kept("untyped"),
            ]
        );
        crate::schema::verify(&book.connection).unwrap();
        assert!(!mark_exchange_recorded_counterpart_current(&book.connection, "file").unwrap());
    }

    /// `exchange-link-hardening-v1` invalidates, once, every processed book
    /// holding an active platform BTC row (any kind, with or without a txid)
    /// beside another wallet's observed BTC row, also when the book already
    /// carries the `exchange-amount-time-v1` audit an earlier build wrote.
    #[test]
    fn exchange_link_hardening_invalidates_books_the_amount_time_audit_covered() {
        let current = JOURNAL_CALCULATION_SEMANTICS_VERSION;
        let txid = "b".repeat(64);
        let (_root, mut book) = book();
        let mut sql = format!(
            "INSERT INTO workspaces VALUES('ws','synthetic','fixed');
             INSERT INTO profiles(id,workspace_id,label,fiat_currency,tax_country,gains_algorithm,last_processed_at,last_processed_tx_count,journal_semantics_version,required_journal_semantics_version,created_at) VALUES
               ('affected','ws','A','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('typed','ws','T','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('raw','ws','R','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('nonhex','ws','N','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('alone','ws','L','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('excluded','ws','E','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('sale','ws','S','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('unobserved','ws','O','EUR','generic','FIFO','fixed',1,{current},{current},'fixed'),
               ('unprocessed','ws','U','EUR','generic','FIFO',NULL,0,0,0,'fixed');"
        );
        // (profile, platform row raw_json, its external_id_kind, its kind,
        // excluded, whether the profile also has an own wallet row and
        // whether its backend observed it). A row naming a txid, well-formed
        // or not, is selected too: every platform kind's txid row may link
        // exactly, and a named address may veto a match.
        for (profile, raw, kind, row_kind, excluded, own, observed) in [
            (
                "affected",
                "{\"type\":\"1\"}",
                "",
                "withdrawal",
                0,
                true,
                true,
            ),
            ("typed", "{}", "txid", "withdrawal", 0, true, true),
            (
                "raw",
                &*format!("{{\"txid\":\"{txid}\"}}"),
                "",
                "",
                0,
                true,
                true,
            ),
            (
                "nonhex",
                &*format!("{{\"txId\":\"{}\"}}", "z".repeat(64)),
                "",
                "deposit",
                0,
                true,
                true,
            ),
            ("alone", "{}", "", "", 0, false, false),
            ("excluded", "{}", "", "", 1, true, true),
            ("sale", "{}", "", "sell", 0, true, true),
            ("unobserved", "{}", "", "", 0, true, false),
            ("unprocessed", "not json", "", "", 0, true, true),
        ] {
            sql.push_str(&format!(
                "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('x-{profile}','ws','{profile}','Bitstamp','bitstamp','fixed');
                 INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,raw_json,external_id_kind,kind,excluded,created_at) VALUES('tx-{profile}','ws','{profile}','x-{profile}','fx-{profile}','fixed','outbound','BTC',1,'{raw}',NULLIF('{kind}',''),NULLIF('{row_kind}',''),{excluded},'fixed');"
            ));
            if own {
                sql.push_str(&format!(
                    "INSERT INTO wallets(id,workspace_id,profile_id,label,kind,created_at) VALUES('o-{profile}','ws','{profile}','Cold','address','fixed');
                     INSERT INTO transactions(id,workspace_id,profile_id,wallet_id,fingerprint,occurred_at,direction,asset,amount,excluded,created_at) VALUES('to-{profile}','ws','{profile}','o-{profile}','fo-{profile}','fixed','inbound','BTC',1,0,'fixed');"
                ));
            }
            if observed {
                let hash = "c".repeat(64);
                sql.push_str(&format!(
                    "INSERT INTO chain_observation_provenance(transaction_id,workspace_id,profile_id,wallet_id,authority_version,observer_ids_json,observer_kinds_json,chain,network,application_revision,graph_hash,quantity_hash,fee_attribution,observed_at,updated_at) VALUES('to-{profile}','ws','{profile}','o-{profile}',1,'[\"o\"]','[\"esplora\"]','bitcoin','main','r','{hash}','{hash}','exact','fixed','fixed');"
                ));
            }
        }
        book.connection.execute_batch(&sql).unwrap();
        // An earlier build already rebuilt every affected book once.
        book.connection
            .execute_batch(
                "INSERT INTO schema_migration_audits(id,migration_name,schema_version,impact_json,created_at) VALUES('exchange-amount-time-v1','exchange-amount-time-v1',1,'{}','fixed');",
            )
            .unwrap();
        exchange_link_hardening(&mut book.connection, &mut |_| Ok(())).unwrap();
        let after_first = book.connection.total_changes();
        exchange_link_hardening(&mut book.connection, &mut |_| Ok(())).unwrap();
        assert_eq!(book.connection.total_changes(), after_first);
        let profiles: Vec<(String, Option<String>, i64)> = book
            .connection
            .prepare("SELECT id,last_processed_at,journal_input_version FROM profiles ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        let kept = |id: &str| (id.to_owned(), Some("fixed".to_owned()), 0);
        assert_eq!(
            profiles,
            [
                ("affected".to_owned(), None, 1),
                kept("alone"),
                kept("excluded"),
                ("nonhex".to_owned(), None, 1),
                ("raw".to_owned(), None, 1),
                ("sale".to_owned(), None, 1),
                ("typed".to_owned(), None, 1),
                kept("unobserved"),
                ("unprocessed".to_owned(), None, 0),
            ]
        );
        crate::schema::verify(&book.connection).unwrap();
        assert!(!mark_exchange_link_hardening_current(&book.connection, "affected").unwrap());
    }

    #[test]
    fn exchange_recorded_counterpart_avoids_quadratic_transaction_self_scan() {
        let (_root, book) = book();
        let query = format!(
            "EXPLAIN QUERY PLAN SELECT COUNT(*) FROM profiles WHERE {}",
            EXCHANGE_RECORDED_COUNTERPART_ROW_SQL.replace("?1", "profiles.id")
        );
        let plan: Vec<String> = book
            .connection
            .prepare(&query)
            .unwrap()
            .query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        let joined = plan.join("\n");
        assert_eq!(
            plan.iter()
                .filter(|line| line.contains("transactions"))
                .count(),
            1,
            "transactions must only be scanned once (no correlated self-scan):\n{joined}"
        );
    }
}
