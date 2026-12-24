//! Every exchange Kassiber imports, in one table: what the coordinators,
//! the desktop check and the CLI dispatch need to know about each, so no
//! caller matches on an exchange's name.
use super::super::*;
use super::{Balance, Mapper};

/// Which assets an exchange's importer reads at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::file_import) enum Reads {
    /// Every asset; the wallet's asset scope decides what is kept.
    AllAssets,
    /// Only Bitcoin, in either scope: other assets are counted as `unread`.
    BitcoinOnly,
}

pub(in crate::file_import) struct Descriptor {
    /// The backend and wallet kind (`kraken`).
    pub kind: &'static str,
    /// The provider's name in records and messages (`Kraken`).
    pub provider: &'static str,
    pub reads: Reads,
    /// The API's base URL when the backend names none.
    pub default_url: &'static str,
    /// The API authenticates with the key alone (no secret).
    pub key_only: bool,
    /// Every history read of one sync, each event handed to the mapper; then
    /// the provider's own BTC balance, where it states one.
    pub fetch: fn(&Client<'_>, &mut Mapper) -> Result<Option<Balance>, AppError>,
    /// The desktop key check: the fewest reads that prove the key reads what
    /// the sync needs; `Some(true)` when the exchange confirms it cannot trade.
    pub probe: fn(&Client<'_>) -> Result<Option<bool>, AppError>,
    /// The envelope's `skipped` keys for fiat-only, other-asset and internal
    /// events, where the exchange reports them.
    pub skipped: Option<&'static [&'static str]>,
    /// The exchange's file exports.
    pub files: &'static [FileFormat],
    /// Whether a transaction in the API and in a file export gets the same
    /// record identity, so both may feed one wallet. Where it does not
    /// (Binance's export has no ids), a wallet takes one source only.
    pub shared_ids: bool,
    /// Whether each source's ids are the exchange's own, so a row another
    /// wallet holds under the same id is the same account's. Binance builds
    /// ids from row content, which two accounts can share.
    pub provider_ids: bool,
    /// Whether an import tags rows that land in a second already holding an
    /// order-sensitive row (the other direction, or another unit cost) of an
    /// earlier import: the exchange orders within a second, the book's
    /// whole-second times cannot.
    pub same_second_tags: bool,
    /// What the exchange marks after an import stored its rows (Bitfinex's
    /// withdrawals whose fee split the ledger does not prove).
    pub after_insert: Option<AfterInsert>,
    /// What the exchange checks against the wallet's stored rows before an
    /// import stores any (Bitcoin.de refuses a booking stored with other
    /// values).
    pub before_insert: Option<BeforeInsert>,
    /// What an API sync records about itself after its rows are stored, in
    /// the same write (Bitcoin.de's statement coverage).
    pub after_sync: Option<AfterSync>,
    /// Gives a sync's records the ids the wallet already stores them under,
    /// where an earlier build keyed them otherwise (Coinbase's chain hash),
    /// so a re-sync matches them instead of storing them twice.
    pub stored_ids: Option<StoredIds>,
}

/// The wallet's stored ids for a sync's records: the connection (inside the
/// sync's write reservation), the wallet and the records; and an envelope
/// entry naming stored rows the sync left as they are, if any.
pub(in crate::file_import) type StoredIds =
    fn(&Connection, &str, &mut [Record]) -> Result<Option<(&'static str, Py)>, AppError>;

/// A check of an import's records against the wallet's stored rows: the
/// connection, the wallet and the records.
pub(in crate::file_import) type BeforeInsert =
    fn(&Connection, &str, &[Record]) -> Result<(), AppError>;

/// A sync's own record after its rows are stored: the connection, profile,
/// wallet, the result envelope and the id source.
pub(in crate::file_import) type AfterSync =
    fn(&Connection, &str, &str, &mut Py, &mut Ids<'_>) -> Result<(), AppError>;

/// A step after an import's rows are stored, in the same write.
pub(in crate::file_import) type AfterInsert =
    fn(&Connection, &str, &str, &[csv::Row], &mut Ids<'_>) -> Result<(), AppError>;

pub(in crate::file_import) static EXCHANGES: [&Descriptor; 9] = [
    &kraken::EXCHANGE,
    &coinbase::EXCHANGE,
    &binance::EXCHANGE,
    &bitpanda::EXCHANGE,
    &bitvavo::EXCHANGE,
    &bitstamp::EXCHANGE,
    &bitfinex::EXCHANGE,
    &bitcoinde::EXCHANGE,
    &coinos::EXCHANGE,
];

/// One file export of an exchange.
pub(in crate::file_import) struct FileFormat {
    pub format: Format,
    /// Which assets the export's parser reads (an export may hold more than
    /// the API returns).
    pub reads: Reads,
    /// Reads the export into events.
    pub load: fn(ExportSource<'_>, &mut Mapper) -> Result<(), AppError>,
}

/// The exchange whose file export `format` is, and that export.
pub(in crate::file_import) fn by_format(
    format: Format,
) -> Option<(&'static Descriptor, &'static FileFormat)> {
    EXCHANGES.iter().find_map(|exchange| {
        exchange
            .files
            .iter()
            .find(|file| file.format == format)
            .map(|file| (*exchange, file))
    })
}

/// The exchange of a backend or wallet kind.
pub(in crate::file_import) fn by_kind(kind: &str) -> Option<&'static Descriptor> {
    EXCHANGES
        .iter()
        .copied()
        .find(|exchange| exchange.kind == kind)
}
