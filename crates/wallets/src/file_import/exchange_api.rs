//! `wallets sync-kraken|sync-coinbase|sync-binance`: Python's
//! `import_exchange_api`. One explicit command signs its own history reads,
//! then hands Python-shaped record dicts to the shared wallet coordinator,
//! exactly as a JSON file import would.
//!
//! Backend configuration is inert. The local wallet is resolved (and, as in
//! Python, created and committed) before any credential check or request, so
//! the caller mints consent only for the exact route this function reports.
use super::river::{arithmetic, nonnegative, positive, repr, truth};
use super::*;
use bitcoin::hashes::{hmac, sha256, sha512, Hash, HashEngine};
pub use kassiber_chain::ExchangeProgress;
use kassiber_chain::{Backend, HttpClient};
use kassiber_envelope::{get, truthy};
use kassiber_net::{Consent, Gate, HttpRequest};
use kassiber_pyjson::{Key, PyStr};
use kassiber_transactions::merchant_evidence;
use std::collections::BTreeSet;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(super) mod binance;
pub(super) mod bitcoinde;
pub(super) mod bitfinex;
pub(super) mod bitpanda;
pub(super) mod bitstamp;
pub(super) mod bitvavo;
mod coinbase;
pub(super) use coinbase::settled_since as coinbase_settled_since;
mod coinos;
mod contract;
pub mod desktop;
pub(super) mod kraken;
mod retry;
use contract::Mapper;
use contract::{Balance, Descriptor, Event, Kind};
/// The registry exchange an import's rows come from ([`account`]).
#[derive(Clone, Copy)]
pub(super) struct Exchange(&'static Descriptor);
#[cfg(test)]
mod tests;

/// Bounds Python leaves open. A hostile or broken server cannot keep one
/// explicit command paging forever.
const MAX_PAGES: usize = 10_000;
const MAX_ROWS: usize = 1_000_000;
/// Python has no overall budget; each read still has the backend timeout.
const BUDGET: Duration = Duration::from_secs(3600);

/// Bitpanda, Bitvavo, Bitstamp, Bitfinex, Bitcoin.de and Coinos are Rust
/// only; Python knows the first three.
pub const KINDS: [&str; 9] = [
    "kraken",
    "coinbase",
    "binance",
    "bitpanda",
    "bitvavo",
    "bitstamp",
    "bitfinex",
    "bitcoinde",
    "coinos",
];

/// The resolved backend as Python's `runtime_config["backends"][name]`.
/// The trusted command boundary supplies a fresh consent for [`Route::request`].
pub struct Route {
    request: kassiber_net::Request,
    control: std::sync::OnceLock<(kassiber_net::Cancel, ExchangeProgress)>,
}
impl Route {
    pub fn request(&self) -> &kassiber_net::Request {
        &self.request
    }

    /// An owner keeping a grant for cancellation also takes this handle
    /// before the first read. Inline reads need no duplicate socket.
    /// Revoke the grant's consent before cancelling the socket. Only the
    /// consent check also stops later requests and publication of results.
    pub fn cancellation(&self, progress: ExchangeProgress) -> kassiber_net::Cancel {
        self.control
            .get_or_init(|| (kassiber_net::Cancel::new(), progress))
            .0
            .clone()
    }
}

/// Python's `import_exchange_api(conn, runtime_config, ..., backend_ref,
/// wallet_ref, expected_backend_kind=expected)` for an already resolved backend.
/// `consent` is called once, after local preparation and before the first read.
#[allow(clippy::too_many_arguments)]
pub fn execute(
    conn: &Connection,
    profile: &str,
    wallet_ref: &str,
    backend: &Json,
    expected: &str,
    gate: &Gate,
    version: &str,
    consent: &mut dyn FnMut(&Route) -> Option<Consent>,
    identity: Option<&Identity>,
) -> Result<Py, AppError> {
    execute_with(
        conn, profile, wallet_ref, backend, expected, gate, version, consent, identity, None, None,
    )
}

/// [`execute`] with the user's answer to rows under a stored row's id with
/// another amount or fee (`ChangedRows`); without one such a sync refuses.
#[allow(clippy::too_many_arguments)]
pub fn execute_with(
    conn: &Connection,
    profile: &str,
    wallet_ref: &str,
    backend: &Json,
    expected: &str,
    gate: &Gate,
    version: &str,
    consent: &mut dyn FnMut(&Route) -> Option<Consent>,
    identity: Option<&Identity>,
    changed_rows: Option<ChangedRows>,
    preview_token: Option<&str>,
) -> Result<Py, AppError> {
    execute_recording(
        conn,
        profile,
        wallet_ref,
        backend,
        expected,
        gate,
        version,
        consent,
        identity,
        changed_rows,
        preview_token,
        &mut None,
    )
}

/// [`execute_with`], naming the wallet the sync resolved in
/// `resolved_wallet` (also when it then fails), so the caller can record
/// the outcome on it.
#[allow(clippy::too_many_arguments)]
pub fn execute_recording(
    conn: &Connection,
    profile: &str,
    wallet_ref: &str,
    backend: &Json,
    expected: &str,
    gate: &Gate,
    version: &str,
    consent: &mut dyn FnMut(&Route) -> Option<Consent>,
    identity: Option<&Identity>,
    changed_rows: Option<ChangedRows>,
    preview_token: Option<&str>,
    resolved_wallet: &mut Option<String>,
) -> Result<Py, AppError> {
    let read = plan(
        conn,
        profile,
        wallet_ref,
        backend,
        expected,
        gate,
        version,
        consent,
        identity,
        resolved_wallet,
    )?;
    let history = read.fetch(preview_token)?;
    publish(conn, history, identity, changed_rows, resolved_wallet)
}

/// The immutable inputs of one explicitly authorized sync. No open database
/// or write reservation travels with a read.
pub struct Read {
    profile: String,
    book: String,
    wallet: crate::Wallet,
    scope: assets::Scope,
    exchange: &'static Descriptor,
    name: PyStr,
    backend: Py,
    next_id: usize,
    access: Access,
}

struct Access {
    http: HttpClient,
    prepared: Prepared,
    gate: Gate,
    route: Route,
    consent: Option<Consent>,
    deadline: Instant,
}

impl Access {
    fn client(&self, source: &'static str) -> Client<'_> {
        Client {
            http: &self.http,
            gate: &self.gate,
            request: &self.route.request,
            consent: self.consent.as_ref(),
            deadline: self.deadline,
            base: &self.prepared.base,
            key: &self.prepared.key,
            secret: &self.prepared.secret,
            source,
            sync: true,
        }
    }
}

/// Resolve the target and bind the read on the book's own thread. The CLI
/// runs all three stages inline. A desktop worker runs only `Read::fetch`.
#[allow(clippy::too_many_arguments)]
pub fn plan(
    conn: &Connection,
    profile: &str,
    wallet_ref: &str,
    backend: &Json,
    expected: &str,
    gate: &Gate,
    version: &str,
    consent: &mut dyn FnMut(&Route) -> Option<Consent>,
    identity: Option<&Identity>,
    resolved_wallet: &mut Option<String>,
) -> Result<Read, AppError> {
    let backend = to_py(backend)?;
    let (name, kind) = backend_kind(&backend, expected)?;
    let mut ids = Ids { identity, at: 0 };
    let wallet = wallet(conn, profile, wallet_ref, &kind, &name, &mut ids)?;
    // The caller records this sync's outcome on the wallet it ran for, also
    // when no `--wallet` named it.
    *resolved_wallet = Some(wallet.id.clone());
    // The wallet's `asset_scope` decides which non-Bitcoin rows are kept.
    let scope = assets::Scope::of_wallet(conn, &wallet.id)?;
    let exchange = exchange(&kind)?;
    guard_api_wallet(conn, exchange, &wallet.id)?;
    let prepared = prepare(&backend, exchange, &name)?;
    let book = book_id(conn)?;
    let binding: [u8; 32] = Sha256::digest(
        serde_json::to_vec(&json!([
            format!("wallets.sync-{kind}"),
            book,
            profile,
            wallet.id,
            prepared.transport
        ]))
        .expect("JSON binding"),
    )
    .into();
    let transport = Backend::new(&prepared.transport, false)?.with_action_binding(binding);
    let route = Route {
        request: transport.request().clone(),
        control: Default::default(),
    };
    let consent = consent(&route);
    let http = HttpClient::new(transport, gate.clone(), version)
        .with_exchange_control(route.control.get())
        .withholding(&[&prepared.key, &prepared.secret]);
    Ok(Read {
        profile: profile.to_owned(),
        book,
        wallet,
        scope,
        exchange,
        name,
        backend,
        next_id: ids.at,
        access: Access {
            http,
            prepared,
            gate: gate.clone(),
            route,
            consent,
            deadline: Instant::now() + BUDGET,
        },
    })
}

/// The data and grant stay together until the publication check.
pub struct History {
    read: Read,
    rows: Vec<csv::Row>,
    normalized: Vec<Record>,
    tally: assets::Tally,
    skipped: Option<Py>,
    voided: Vec<PyStr>,
    networks: Vec<(PyStr, &'static str)>,
    merchant: Option<merchant_evidence::Batch>,
    balance: Option<Balance>,
}

impl Read {
    /// Map and validate the entire response, including the preview binding,
    /// before asking the book for a write reservation.
    pub fn fetch(self, preview_token: Option<&str>) -> Result<History, AppError> {
        let client = self.access.client(self.exchange.provider);
        let mut mapper = Mapper::new(self.exchange, self.scope, &self.wallet.label);
        let balance =
            (self.exchange.fetch)(&client, &mut mapper).map_err(|error| leaving(error, &client))?;
        if client.http.echoed() {
            return Err(echo_refusal(self.exchange.provider));
        }
        let contract::Mapped {
            records,
            tally,
            skipped,
            voided,
            networks,
            merchant,
        } = mapper.finish();
        let kind = self.exchange.kind;
        let (rows, mut normalized) =
            normalized_rows(records, kind).map_err(|error| leaving(error, &client))?;
        if kind == "kraken" {
            reversed(&rows, &mut normalized).map_err(|error| leaving(error, &client))?;
        }
        if let Some(token) = preview_token {
            check_history(&self.book, kind, &normalized, self.scope, token)?;
        }
        Ok(History {
            read: self,
            rows,
            normalized,
            tally,
            skipped,
            voided,
            networks,
            merchant,
            balance,
        })
    }
}

/// Publish once, under the same grant, with the original wallet, scope and
/// provider. The caller must still own the book and its backend selection.
pub fn publish(
    conn: &Connection,
    history: History,
    identity: Option<&Identity>,
    changed_rows: Option<ChangedRows>,
    resolved_wallet: &mut Option<String>,
) -> Result<Py, AppError> {
    let History {
        read,
        mut rows,
        mut normalized,
        tally,
        skipped,
        voided,
        networks,
        merchant,
        balance,
    } = history;
    let Read {
        profile,
        book,
        wallet,
        scope,
        exchange,
        name,
        backend,
        next_id,
        access,
    } = read;
    let profile = profile.as_str();
    let mut ids = Ids {
        identity,
        at: next_id,
    };
    let kind = exchange.kind;
    let label = exchange.provider;
    let client = access.client(label);
    let fetched = rows.len();
    let request = Request {
        profile_id: profile.into(),
        wallet: wallet.id.clone(),
        file: String::new(),
        format: Format::Json,
        companion: None,
        timezone: None,
        mode: None,
        changed_rows,
        amount_includes_fee: None,
    };
    let lock =
        kassiber_store::WriteLock::begin(conn, "exchange_api_import").map_err(database_error)?;
    let source = format!("{kind}:api:{}", lossy(&name));
    // The account's rows already in another wallet: the sync goes there.
    let merged = (|| {
        if book_id(conn)? != book
            || resolve(conn, profile, &wallet.id).as_ref().ok() != Some(&wallet)
            || assets::Scope::of_wallet(conn, &wallet.id)? != scope
        {
            return Err(source_changed());
        }
        exchange::require_kind(conn, &wallet, label, kind)?;
        guard_api_wallet(conn, exchange, &wallet.id)?;
        account_wallet(
            Format::Json,
            Some(&source),
            conn,
            profile,
            &wallet,
            &normalized,
            Some(scope),
        )
    })()
    .and_then(|merge| match merge {
        Some(merge) => {
            guard_api_wallet(conn, exchange, &merge.wallet.id)?;
            let moved = move_backend(conn, exchange, &wallet.id, &merge.wallet.id, &lossy(&name))?;
            Ok(Some(Merge {
                key_moved: Some(moved),
                ..merge
            }))
        }
        None => Ok(None),
    });
    let requested = wallet.id.clone();
    let (wallet, request) = match merged.as_ref().ok().and_then(Option::as_ref) {
        Some(merge) => (
            merge.wallet.clone(),
            Request {
                wallet: merge.wallet.id.clone(),
                ..request
            },
        ),
        None => (wallet, request),
    };
    let mut selected = vec![];
    // Inside the write reservation, so no other writer changes the stored
    // ids it reads, or stores a voided row, before the records publish; the
    // stored-id errors leave scrubbed.
    // A cancelled row cannot vote for a merge, but it may still be active
    // in a previous wallet even if none of the remaining rows overlap.
    let mut result = (merged.as_ref().map_err(Clone::clone))
        .and_then(|_| {
            guard_voided(
                &lock,
                profile,
                &requested,
                Some(Exchange(exchange)),
                &voided,
            )
        })
        .and_then(|()| guard_networks(conn, profile, label, &networks))
        .and_then(|()| {
            // A Coinos wallet an earlier build created without the book's
            // network; no other exchange kind's configuration changes.
            if kind == "coinos" && crate::network::fill_scope(conn, profile, &wallet.id, kind)? {
                invalidate_journals(conn, profile)?;
            }
            Ok(())
        })
        .and_then(|()| stored_ids(exchange, conn, &wallet.id, &mut rows, &mut normalized))
        .and_then(|()| match exchange.stored_ids {
            Some(settle) => {
                settle(conn, &wallet.id, &mut normalized).map_err(|error| leaving(error, &client))
            }
            None => Ok(None),
        })
        // What a tax tool told before never counts twice. The rule and its
        // comparison are Smart Import's (`inbox::gaps`).
        .and_then(|kept| {
            let told = super::inbox::settle_sync(
                conn,
                profile,
                &wallet.id,
                kind,
                &mut rows,
                &mut normalized,
            )?;
            Ok((kept, told))
        })
        .and_then(|(kept, told)| {
            let mut result = apply_records(
                conn,
                &request,
                &wallet,
                None,
                &rows,
                &normalized,
                &mut ids,
                None,
                Some(&source),
                None,
                None,
                &mut selected,
            )?;
            if let Some((key, rows)) = kept {
                kassiber_envelope::set(&mut result, key, rows);
            }
            for (key, count) in [
                ("held_for_review", told.held),
                ("in_tax_tool", told.out),
                ("unclear_swaps", told.unclear),
            ] {
                if count > 0 {
                    kassiber_envelope::set(&mut result, key, Py::from(count));
                }
            }
            Ok(result)
        })
        .and_then(|result| {
            if exchange.same_second_tags {
                let inserted: Vec<String> = match at(&result, "inserted_records") {
                    Py::List(items) => items
                        .iter()
                        .map(|item| lossy(&text(at(item, "transaction_id"))))
                        .collect(),
                    _ => vec![],
                };
                tag_same_second(conn, profile, &wallet.id, &inserted, true, &mut ids)?;
            }
            if let Some(after_insert) = exchange.after_insert {
                after_insert(conn, profile, &wallet.id, &rows, &mut ids)?;
            }
            Ok(result)
        })
        // Merchant evidence (Coinos invoices) in the same write: evidence
        // only, it changes no row (docs/reference/coinos.md#merchant-invoices).
        .and_then(|mut result| {
            if let Some(batch) = &merchant {
                let now = ids.time(conn)?;
                let stored = merchant_evidence::store(
                    conn,
                    profile,
                    &wallet.id,
                    batch,
                    &mut || ids.next(conn),
                    &now,
                )?;
                kassiber_envelope::set(&mut result, "merchant_evidence", stored.envelope());
            }
            Ok(result)
        })
        .and_then(|mut result| match exchange.after_sync {
            Some(after_sync) => {
                after_sync(conn, profile, &wallet.id, &mut result, &mut ids).map(|()| result)
            }
            None => Ok(result),
        })
        // Both legs of each swap are stored now; pair them in the same write.
        .and_then(|mut result| {
            let pairs = swaps::pair(conn, profile, &rows, &normalized, &selected)?;
            kassiber_envelope::set(&mut result, "swap_pairs", Py::from(pairs.unwrap_or(0)));
            Ok(result)
        })
        // The provider's balance this sync already read becomes an `api`
        // balance checkpoint in the same write, so a refused publication
        // stores neither.
        .map(|mut result| {
            let stored = balance.as_ref().and_then(|balance| {
                balance_checkpoint(conn, profile, &wallet.id, balance, source.clone())
            });
            if let Some(id) = stored {
                kassiber_envelope::set(&mut result, "balance_checkpoint_id", s(id));
            }
            result
        })?;
    if let Ok(Some(merge)) = &merged {
        kassiber_envelope::set(&mut result, "merged_into", merge.envelope());
    }
    let url = kassiber_setup::backends::redact_backend_url(at(&backend, "url"))?;
    for (key, item) in [
        ("backend", Py::Str(name)),
        ("backend_kind", s(kind)),
        ("backend_url", s(url)),
        ("wallet", s(wallet.label.as_str())),
        ("fetched", Py::from(fetched as i64)),
        ("input_format", s(format!("{kind}_api"))),
    ] {
        kassiber_envelope::set(&mut result, key, item);
    }
    if let Some(skipped) = skipped {
        kassiber_envelope::set(&mut result, "skipped", skipped);
    }
    let assets = tally.envelope(scope, &wallet.label);
    kassiber_envelope::set(&mut result, "assets", assets);
    if let Some(balance) = balance {
        let check = provider_balance(conn, profile, &wallet.id, &balance)?;
        kassiber_envelope::set(&mut result, "provider_balance", check);
        if let Some(reported) = balance.reported() {
            kassiber_envelope::set(&mut result, "reported_balance", reported);
        }
    }
    // Failure to produce the result, revoked consent and a switch to offline
    // mode all roll back rows, key moves, evidence and balance checkpoints.
    client.authorize()?;
    lock.commit().map_err(database_error)?;
    if let Ok(Some(merge)) = merged {
        if merge.key_moved == Some(true) {
            *resolved_wallet = Some(merge.wallet.id);
        }
    }
    Ok(result)
}

pub fn source_changed() -> AppError {
    AppError::new(
        "exchange_source_changed",
        "The exchange connection changed during the read",
    )
    .with_hint("Check the wallet and its API connection, then start a new sync.")
    .retryable(true)
}

/// Whether `format` is an exchange's file export, read through the
/// exchange contract.
pub(super) fn file_exchange(format: Format) -> bool {
    contract::registry::by_format(format).is_some()
}

/// Whether `format` is an exchange export whose parser reads only Bitcoin.
pub(super) fn file_reads_bitcoin_only(format: Format) -> bool {
    contract::registry::by_format(format)
        .is_some_and(|(_, export)| export.reads == contract::Reads::BitcoinOnly)
}

/// The exchange's own check before an import of its export, or a sync of its
/// API (`api_source` `<kind>:api:<backend>`), stores rows.
pub(super) fn before_insert(
    format: Format,
    api_source: Option<&str>,
    conn: &Connection,
    wallet: &str,
    records: &[Record],
) -> Result<(), AppError> {
    let exchange = match api_source {
        Some(source) => source
            .split_once(':')
            .and_then(|(kind, _)| contract::registry::by_kind(kind)),
        None => contract::registry::by_format(format).map(|(exchange, _)| exchange),
    };
    match exchange.and_then(|exchange| exchange.before_insert) {
        Some(before_insert) => before_insert(conn, wallet, records),
        None => Ok(()),
    }
}

/// The exchange's own step after an import of its export stored the rows.
pub(super) fn after_file_insert(
    format: Format,
    conn: &Connection,
    profile: &str,
    wallet: &str,
    rows: &[csv::Row],
    ids: &mut Ids<'_>,
) -> Result<(), AppError> {
    match contract::registry::by_format(format).and_then(|(exchange, _)| exchange.after_insert) {
        Some(after_insert) => after_insert(conn, profile, wallet, rows, ids),
        None => Ok(()),
    }
}

/// Whether an import of `format` tags rows whose order within one second
/// Kassiber cannot know ([`tag_same_second`]).
pub(super) fn tags_same_second(format: Format) -> bool {
    contract::registry::by_format(format).is_some_and(|(exchange, _)| exchange.same_second_tags)
}

/// An exchange export's import rows, the rows its asset scope left out, and
/// the record ids it shows never took effect ([`guard_voided`]).
pub(super) type Loaded = (Vec<csv::Row>, assets::Tally, Vec<PyStr>);

/// A dedicated importer can open its chosen path (including Reports archives).
/// Smart Import can only supply the bounded UTF-8 CSV it already screened.
pub(super) enum ExportSource<'a> {
    Path(&'a str),
    Csv(&'a str),
}

impl<'a> ExportSource<'a> {
    fn text(self) -> Result<std::borrow::Cow<'a, str>, AppError> {
        match self {
            Self::Path(file) => csv::read_text(file).map(std::borrow::Cow::Owned),
            Self::Csv(text) => Ok(std::borrow::Cow::Borrowed(text)),
        }
    }
}

/// An exchange file export's records as import rows, and the rows the
/// wallet's asset scope left out; `None` for a format no exchange owns.
/// Without a target wallet the export is read in the `bitcoin` scope.
pub(super) fn load_file(
    format: Format,
    file: &str,
    target: Option<tax_platform::Target<'_>>,
) -> Result<Option<Loaded>, AppError> {
    load_source(format, ExportSource::Path(file), target)
}

fn load_source(
    format: Format,
    source: ExportSource<'_>,
    target: Option<tax_platform::Target<'_>>,
) -> Result<Option<Loaded>, AppError> {
    let Some((exchange, export)) = contract::registry::by_format(format) else {
        return Ok(None);
    };
    let (scope, wallet) = target.map_or((assets::Scope::Bitcoin, ""), |t| (t.scope, t.wallet));
    let mut mapper = Mapper::reading(exchange, export.reads, scope, wallet);
    (export.load)(source, &mut mapper)?;
    let mapped = mapper.finish();
    // Only the API sync checks an invoice's network against the book's
    // (`guard_networks`); an export that reads invoices must add that first.
    if !mapped.networks.is_empty() {
        return Err(AppError::new(
            "internal_error",
            "An exchange export read a Lightning invoice whose network is not checked",
        ));
    }
    let rows = mapped
        .records
        .into_iter()
        .map(|record| csv::Row {
            headers: vec![],
            data: generic_json::projection(&record),
            rest: None,
            original: Some(record),
        })
        .collect();
    Ok(Some((rows, mapped.tally, mapped.voided)))
}

/// [`load_file`] over a snapshot Smart Import already screened.
pub(super) fn load_text(
    format: Format,
    text: &str,
    target: tax_platform::Target<'_>,
) -> Result<Option<Loaded>, AppError> {
    load_source(format, ExportSource::Csv(text), Some(target))
}

/// Refuses an exchange file export into a wallet that syncs the exchange's
/// API when the two sources give a transaction different identities
/// (Binance's export has no ids): the same transaction would be stored twice.
pub(super) fn guard_file_wallet(format: Format, configuration: &Json) -> Result<(), AppError> {
    let Some((exchange, _)) = contract::registry::by_format(format) else {
        return Ok(());
    };
    let synced = configuration
        .get("backend")
        .and_then(Json::as_str)
        .is_some_and(|backend| !backend.trim().is_empty());
    if exchange.shared_ids || !synced {
        return Ok(());
    }
    Err(AppError::new(
        "validation",
        format!(
            "This wallet syncs the {} API, and the {} export cannot be matched to its rows",
            exchange.provider, exchange.provider
        ),
    )
    .with_hint(format!(
        "Import the {} export into its own wallet, without a backend; use either the export or the API sync for one account, not both.",
        exchange.provider
    )))
}

/// Refuses an import of an exchange export, or a sync of its API
/// (`api_source` `<kind>:api:<backend>`), into a wallet that holds rows of
/// the exchange's other source when the two give a transaction different
/// identities. Runs inside the import's write, on the stored rows.
pub(super) fn guard_sources(
    format: Format,
    api_source: Option<&str>,
    conn: &Connection,
    wallet: &str,
    records: &[Record],
) -> Result<(), AppError> {
    if format == Format::BinanceHistory && api_source.is_none() {
        binance::history::check_user(conn, wallet, records)?;
    }
    match api_source {
        Some(source) => match source
            .split_once(':')
            .and_then(|(kind, _)| contract::registry::by_kind(kind))
        {
            Some(exchange) => guard_api_wallet(conn, exchange, wallet),
            None => Ok(()),
        },
        None => match contract::registry::by_format(format) {
            Some((exchange, _)) => guard_file_rows(conn, exchange, wallet),
            None if format == Format::Binance => guard_supplemental(conn, wallet),
            None => Ok(()),
        },
    }
}

/// Where an exchange import or sync goes when another wallet of the book
/// already holds the account's rows: that wallet. Deduplication and
/// enrichment work inside one wallet (the fingerprint names it), so the same
/// account in two wallets, its API sync in one and its export in another, or
/// one export imported twice, would book every buy, sale and withdrawal
/// twice. Sent to the wallet that holds the account, a row it already has
/// enriches the stored copy (what the other source lacks, such as a price,
/// a fee or a txid) and a new row joins it.
///
/// A row is the account's when another wallet holds it under the same id,
/// direction and asset, and that wallet is of the exchange's kind or the row
/// names it as counterparty: a withdrawal's txid in the receiving wallet, or a
/// move between two accounts of one exchange, is not the same row. Excluded
/// rows do not count. None when the named wallet holds at least as many of
/// the rows as any other. Two wallets with different asset scopes cannot be
/// merged this way: the rows were read for the named wallet's scope.
#[allow(clippy::too_many_arguments)]
pub(super) fn account_wallet(
    format: Format,
    api_source: Option<&str>,
    conn: &Connection,
    profile: &str,
    wallet: &crate::Wallet,
    records: &[Record],
    // The scope the rows were read for; None reads the named wallet's.
    scope: Option<assets::Scope>,
) -> Result<Option<Merge>, AppError> {
    let Some(account) = account(format, api_source) else {
        return Ok(None);
    };
    // Rows per wallet holding them (only rows that wallet can actually match
    // on write), and rows the named wallet holds as well.
    let mut held: BTreeMap<String, i64> = BTreeMap::new();
    let mut shared: BTreeMap<String, i64> = BTreeMap::new();
    for record in records {
        if record.deferred.is_some()
            || ["external_id", "asset"]
                .iter()
                .any(|key| record.binding_errors.contains_key(*key))
        {
            continue;
        }
        let mut matched_wallets: BTreeSet<String> = BTreeSet::new();
        for id in holding(conn, profile, account, &wallet.id, record)? {
            let fp = super::fingerprint(&id, record);
            if super::lookup(conn, &id, record, &fp)?.is_some() {
                matched_wallets.insert(id);
            }
        }
        for (id, legacy_ext) in legacy_holders(conn, profile, account, &wallet.id, record)? {
            let aliased = record.with_external_id(&legacy_ext);
            let fp = super::fingerprint(&id, &aliased);
            if super::lookup(conn, &id, &aliased, &fp)?.is_some() {
                matched_wallets.insert(id);
            }
        }
        let here = matched_wallets.contains(&wallet.id);
        for id in matched_wallets {
            if here && id != wallet.id {
                *shared.entry(id.clone()).or_default() += 1;
            }
            *held.entry(id).or_default() += 1;
        }
    }
    let own = held.get(&wallet.id).copied().unwrap_or(0);
    // The wallet holding most of them, then by id, so the answer is stable.
    let Some((home, count)) = held
        .into_iter()
        .filter(|(id, _)| *id != wallet.id)
        .max_by(|(a, x), (b, y)| x.cmp(y).then_with(|| b.cmp(a)))
    else {
        return Ok(None);
    };
    if count <= own {
        return Ok(None);
    }
    let target = crate::resolve(conn, profile, &home)?;
    let read_for = match scope {
        Some(scope) => scope,
        None => assets::Scope::of_wallet(conn, &wallet.id)?,
    };
    if assets::Scope::of_wallet(conn, &home)? != read_for {
        return Err(scope_conflict(account, &wallet.label, &target, count));
    }
    Ok(Some(Merge {
        left_behind: shared.get(&home).copied().unwrap_or(0),
        from: wallet.label.clone(),
        wallet: target,
        key_moved: None,
    }))
}

/// The registry exchange an import's rows come from: the API sync's kind, or
/// the file format's exchange, when its ids identify one account's rows.
pub(super) fn account(format: Format, api_source: Option<&str>) -> Option<Exchange> {
    let exchange = match api_source {
        Some(source) => source
            .split_once(':')
            .and_then(|(kind, _)| contract::registry::by_kind(kind)),
        None => contract::registry::by_format(format)
            .map(|(exchange, _)| exchange)
            .or_else(|| {
                (format == Format::Binance)
                    .then(|| contract::registry::by_kind("binance"))
                    .flatten()
            }),
    };
    // An exchange whose ids are built from row content (Binance: its history
    // CSV, supplemental CSV hashes and API fallbacks) cannot tell one
    // account's row from another's.
    exchange
        .filter(|exchange| exchange.provider_ids)
        .map(Exchange)
}

/// A chain transaction hash (bitcoin, or `0x`-prefixed EVM). Some exchanges
/// store a deposit's or withdrawal's hash as its id; one batched transaction
/// can pay several accounts, so a hash never identifies the account.
pub(super) fn chain_hash(id: &str) -> bool {
    let hex = id.strip_prefix("0x").unwrap_or(id);
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// An id Kassiber built from the row's content (its time, pair, amount or
/// balances) where the export has none: the Coinbase API fallback (also
/// without a time) and Bitcoin.de's statement rows. Two accounts can produce
/// the same one, so it never identifies the account either. (Binance, whose
/// ids are mostly built this way, takes no part at all: [`account`].)
pub(super) fn derived_id(id: &str) -> bool {
    let digits = |b: &[u8]| b.iter().all(u8::is_ascii_digit);
    // `2024-01-04T…`, `2024-01-04 …`, or compact `:20240104T123045`.
    let iso = |b: &[u8]| {
        b.len() >= 11
            && digits(&b[..4])
            && b[4] == b'-'
            && digits(&b[5..7])
            && b[7] == b'-'
            && digits(&b[8..10])
            && matches!(b[10], b'T' | b' ')
    };
    let compact = |b: &[u8]| b.len() >= 15 && digits(&b[..8]) && b[8] == b'T' && digits(&b[9..15]);
    let b = id.as_bytes();
    id.starts_with("binance:csv:")
        || id.contains(":economic:")
        || id.split(':').any(|part| part == "None")
        || (0..b.len()).any(|i| iso(&b[i..]) || (b[i] == b':' && compact(&b[i + 1..])))
}

/// True only for an exchange-issued reference eligible to identify a row
/// across sources. The caller must also check that the exchange shares IDs.
pub(super) fn provider_id(external: &str) -> bool {
    !external.is_empty() && !chain_hash(external) && !derived_id(external)
}

/// [`holding`]'s query, run several times for each row of an import. The unary
/// `+` keeps the planner on the index by provider id: by direction and asset
/// it would read the whole history every time.
pub(super) const HOLDERS: &str =
    "SELECT DISTINCT t.wallet_id FROM transactions t JOIN wallets w ON w.id=t.wallet_id \
     WHERE t.profile_id=?1 AND t.external_id=?2 AND +t.direction=?3 AND +t.asset=?4 \
     AND COALESCE(t.excluded,0)=0 \
     AND (t.wallet_id=?5 OR lower(trim(w.kind))=?6 OR t.counterparty=?7) \
     ORDER BY t.wallet_id";

/// The wallets holding `record` as one of the exchange account's rows: the
/// same provider id, direction and asset, in `wallet`, in a wallet of the
/// exchange's kind, or on a row naming the exchange. Excluded rows, chain
/// hashes and ids built from the row's content do not count. Ordered by
/// wallet id.
pub(super) fn holding(
    conn: &Connection,
    profile: &str,
    Exchange(exchange): Exchange,
    wallet: &str,
    record: &Record,
) -> Result<Vec<String>, AppError> {
    let external = string(&record.fields, "external_id");
    if !provider_id(&external) {
        return Ok(vec![]);
    }
    let mut holders = conn.prepare_cached(HOLDERS).map_err(database_error)?;
    let wallets = holders
        .query_map(
            kassiber_store::rusqlite::params![
                profile,
                external,
                string(&record.fields, "direction"),
                string(&record.fields, "asset"),
                wallet,
                exchange.kind,
                exchange.provider
            ],
            |r| r.get::<_, String>(0),
        )
        .map_err(database_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(database_error)?;
    let mut eligible = Vec::with_capacity(wallets.len());
    for id in wallets {
        if id == wallet {
            eligible.push(id);
            continue;
        }
        let candidate = crate::resolve(conn, profile, &id)?;
        if super::exchange::require_platform(conn, &candidate, exchange.provider, exchange.kind)
            .is_ok()
        {
            eligible.push(id);
        }
    }
    Ok(eligible)
}

/// Refusal when a matching exchange-account row lives in a wallet whose
/// asset scope differs from the wallet the import read rows for.
pub(super) fn scope_conflict(
    Exchange(exchange): Exchange,
    requested_label: &str,
    target: &crate::Wallet,
    count: i64,
) -> AppError {
    AppError::new(
        "conflict",
        format!(
            "{count} of these {} transactions are already in the wallet '{}', which tracks other assets than '{}'",
            exchange.provider, target.label, requested_label
        ),
    )
    .with_hint(format!(
        "One {} account belongs in one wallet: give both wallets the same asset scope, then import again.",
        exchange.provider
    ))
    .with_details(dict([
        ("wallet_id", s(target.id.as_str())),
        ("wallet", s(target.label.as_str())),
        ("duplicates", Py::from(count)),
    ]))
}

/// Checks an exchange's per-row price invariant against `holder` before
/// enriching a row stored outside the import's primary wallet (currently
/// Bitcoin.de's stored fiat-value check).
pub(super) fn check_holder_price(
    conn: &Connection,
    Exchange(exchange): Exchange,
    holder: &str,
    record: &Record,
) -> Result<(), AppError> {
    if exchange.kind == bitcoinde::EXCHANGE.kind {
        bitcoinde::check_price(conn, holder, record)?;
    }
    Ok(())
}

/// Eligible wallets in `profile` holding a Coinbase movement under its
/// legacy chain-hash `external_id`, matched strictly by Coinbase's movement
/// id (`raw_json.id`). Empty for every other exchange.
pub(super) fn legacy_holders(
    conn: &Connection,
    profile: &str,
    Exchange(exchange): Exchange,
    wallet: &str,
    record: &Record,
) -> Result<Vec<(String, String)>, AppError> {
    if exchange.kind == coinbase::EXCHANGE.kind {
        coinbase::legacy_holders(conn, profile, wallet, record)
    } else {
        Ok(vec![])
    }
}

/// An import sent to the wallet that holds the account ([`account_wallet`]).
pub(super) struct Merge {
    pub wallet: crate::Wallet,
    /// The wallet the import named.
    pub from: String,
    /// Rows both wallets already held before this import: the named wallet
    /// keeps its copies, for the owner to exclude or remove.
    pub left_behind: i64,
    /// An API sync: whether the wallet now syncs with the sync's key. None
    /// for a file import.
    pub key_moved: Option<bool>,
}

impl Merge {
    /// The result's `merged_into`.
    pub fn envelope(&self) -> Py {
        dict(
            [
                ("wallet_id", s(self.wallet.id.as_str())),
                ("wallet", s(self.wallet.label.as_str())),
                ("requested_wallet", s(self.from.as_str())),
                (
                    "duplicates_left_in_requested_wallet",
                    Py::from(self.left_behind),
                ),
            ]
            .into_iter()
            .chain(self.key_moved.map(|moved| ("key_moved", Py::from(moved))))
            .collect::<Vec<_>>(),
        )
    }
}

/// A sync sent to the wallet holding the account also gives that wallet the
/// key when it has none (as attaching a key to an exchange's file wallet
/// does), so it shows as a live, hybrid source; the named wallet keeps the
/// key only while it still holds transactions of its own. Only a wallet of
/// the exchange's kind can sync with the key: another wallet holding the
/// account's rows (a generic file wallet) gets the rows but not the key.
/// True when the destination syncs with this key afterwards.
fn move_backend(
    conn: &Connection,
    exchange: &Descriptor,
    from: &str,
    to: &str,
    backend: &str,
) -> Result<bool, AppError> {
    let kind: String = conn
        .query_row("SELECT kind FROM wallets WHERE id=?", [to], |r| r.get(0))
        .map_err(database_error)?;
    if !kind.trim().eq_ignore_ascii_case(exchange.kind) {
        return Ok(false);
    }
    let config = |id: &str| -> Result<Json, AppError> {
        let raw: Option<String> = conn
            .query_row("SELECT config_json FROM wallets WHERE id=?", [id], |r| {
                r.get(0)
            })
            .map_err(database_error)?;
        Ok(raw
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .filter(Json::is_object)
            .unwrap_or_else(|| json!({})))
    };
    let mut home = config(to)?;
    let attached = home.get("backend").and_then(Json::as_str).map(str::trim);
    if let Some(name) = attached.filter(|name| !name.is_empty()) {
        // Its own key: this sync's key stays where it is, unless it is the same one.
        return Ok(name.eq_ignore_ascii_case(backend.trim()));
    }
    home["backend"] = Json::from(backend);
    conn.execute(
        "UPDATE wallets SET config_json=? WHERE id=?",
        kassiber_store::rusqlite::params![config::stored_json(&home), to],
    )
    .map_err(database_error)?;
    let left: i64 = conn
        .query_row(
            "SELECT count(*) FROM transactions WHERE wallet_id=?",
            [from],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    let mut named = config(from)?;
    // The named wallet's own backend, not another one a CLI run named.
    let same = named
        .get("backend")
        .and_then(Json::as_str)
        .map(str::trim)
        .is_some_and(|name| name.eq_ignore_ascii_case(backend.trim()));
    if left == 0 && same {
        if let Some(map) = named.as_object_mut() {
            map.remove("backend");
        }
        conn.execute(
            "UPDATE wallets SET config_json=? WHERE id=?",
            kassiber_store::rusqlite::params![config::stored_json(&named), from],
        )
        .map_err(database_error)?;
    }
    Ok(true)
}

/// Refuses a Binance supplemental CSV into a wallet that holds rows of
/// Binance's Transaction History export: the history already contains the
/// supplemental rewards and buys under other identities, so they would be
/// stored twice (the reverse order is refused by `guard_file_rows`).
fn guard_supplemental(conn: &Connection, wallet: &str) -> Result<(), AppError> {
    let held: i64 = conn
        .query_row(
            "SELECT count(*) FROM transactions WHERE wallet_id=? AND substr(external_id,1,12)='binance:csv:'",
            [wallet],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    if held == 0 {
        return Ok(());
    }
    Err(AppError::new(
        "validation",
        "This wallet holds rows of Binance's Transaction History export, which the supplemental CSV cannot be matched to",
    )
    .with_hint("The Transaction History export is Binance's complete ledger and already contains these rows; import the supplemental CSV only into a wallet without it."))
}

/// Refuses an exchange file export into a wallet that holds rows of the
/// exchange's other sources (its API sync, also one that left the wallet's
/// configuration empty, and older imports) when the export gives a
/// transaction another identity: the same transaction would be stored twice.
fn guard_file_rows(conn: &Connection, exchange: &Descriptor, wallet: &str) -> Result<(), AppError> {
    if exchange.shared_ids {
        return Ok(());
    }
    let prefix = format!("{}:csv:", exchange.kind);
    let held: i64 = conn
        .query_row(
            "SELECT count(*) FROM transactions WHERE wallet_id=?1 AND counterparty=?2 AND (external_id IS NULL OR substr(external_id,1,length(?3))<>?3)",
            kassiber_store::rusqlite::params![wallet, exchange.provider, prefix],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    if held == 0 {
        return Ok(());
    }
    Err(AppError::new(
        "validation",
        format!(
            "This wallet holds rows of another {} source, which the {} export cannot be matched to",
            exchange.provider, exchange.provider
        ),
    )
    .with_hint(format!(
        "Import the {} export into its own wallet; use either the export or the API sync for one account, not both.",
        exchange.provider
    )))
}

/// Check matching live rows in this profile under the same reservation
/// as publication. Do not let a foreign platform's unrelated id block an
/// import, or use an inactive id to redirect a wallet. Expose only local ids.
pub(super) fn guard_voided(
    lock: &kassiber_store::WriteLock<'_>,
    profile: &str,
    named: &str,
    source: Option<Exchange>,
    voided: &[PyStr],
) -> Result<(), AppError> {
    if voided.is_empty() {
        return Ok(());
    }
    let conn = lock.conn();
    let exchange = source
        .map(|Exchange(descriptor)| descriptor)
        .filter(|e| e.provider_ids);
    let mut held = BTreeSet::new();
    let mut platforms = BTreeMap::new();
    let mut consider =
        |id: String, wallet: String, counterparty: Option<String>| -> Result<(), AppError> {
            if wallet != named {
                let Some(provider) = exchange else {
                    return Ok(());
                };
                let platform = match platforms.entry(wallet) {
                    std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let (_, platform) = exchange::wallet_kind_and_platform(conn, entry.key())?;
                        *entry.insert(platform)
                    }
                };
                let same = match platform {
                    Some(kind) => kind == provider.kind,
                    None => counterparty.as_deref() == Some(provider.provider),
                };
                if !same {
                    return Ok(());
                }
            }
            held.insert(id);
            Ok(())
        };
    let mut find = conn
        .prepare_cached(
            "SELECT id, wallet_id, counterparty FROM transactions
         WHERE profile_id=?1 AND external_id=?2 AND coalesce(excluded,0)=0",
        )
        .map_err(database_error)?;
    for external_id in voided {
        let found = find
            .query_map(
                kassiber_store::rusqlite::params![profile, lossy(external_id)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(database_error)?;
        for row in found {
            let (id, wallet, counterparty) = row.map_err(database_error)?;
            consider(id, wallet, counterparty)?;
        }
    }
    if exchange.is_some_and(|provider| provider.kind == "coinbase") {
        coinbase::cancelled_fees(conn, profile, voided, &mut consider)?;
    }
    let Some(id) = held.first() else {
        return Ok(());
    };
    Err(AppError::new(
        "validation",
        format!(
            "This book still counts {} transaction(s) the exchange reports as cancelled or without a balance change (first: {id})",
            held.len()
        ),
    )
    .with_hint(format!(
        "Review each stored row. Exclude confirmed inactive rows (kassiber metadata records excluded set --transaction {id} --reason \"no balance change at the exchange\"), then import or sync again."
    ))
    .with_details(dict([
        ("reason", s("inactive_exchange_rows")),
        ("transaction_ids", Py::List(held.iter().map(|id| s(id.as_str())).collect())),
    ])))
}

/// Refuses a sync whose payment hash was read from an invoice of another
/// network than the book's (mainnet in a book without a network binding),
/// naming the payment. Callers hold the writer, so the binding cannot change
/// before the records are stored.
fn guard_networks(
    conn: &Connection,
    profile: &str,
    provider: &str,
    networks: &[(PyStr, &'static str)],
) -> Result<(), AppError> {
    if networks.is_empty() {
        return Ok(());
    }
    let environment: Option<String> = conn
        .query_row(
            "SELECT environment FROM book_network_bindings WHERE profile_id=?",
            [profile],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?;
    // The invoice prefixes `decode_invoice` reads: testnet3 and testnet4
    // share `lntb`.
    let book = match environment.as_deref() {
        Some("test" | "testnet4") => "test",
        Some("signet") => "signet",
        Some("regtest") => "regtest",
        _ => "main",
    };
    match networks.iter().find(|(_, network)| *network != book) {
        None => Ok(()),
        Some((id, network)) => Err(AppError::new(
            "book_network_mismatch",
            format!(
                "{provider} payment '{}' pays a {network} Lightning invoice, but the book is {book}",
                lossy(id)
            ),
        )
        .with_hint(format!(
            "Sync this {provider} account into a book of the network it runs on. Existing history cannot be relabeled."
        ))),
    }
}

/// Refuses API sync and key attachment when the wallet is reserved for an
/// incompatible export or already holds its rows. Check both because older
/// wallets may have retained only the rows, and an empty file wallet still
/// needs to accept its first export.
fn guard_api_wallet(
    conn: &Connection,
    exchange: &Descriptor,
    wallet: &str,
) -> Result<(), AppError> {
    if exchange.shared_ids {
        return Ok(());
    }
    let prefix = format!("{}:csv:", exchange.kind);
    let (format, held): (Option<String>, bool) = conn
        .query_row(
            "SELECT CASE WHEN json_valid(config_json) THEN json_extract(config_json,'$.source_format') END,
                    EXISTS(SELECT 1 FROM transactions WHERE wallet_id=?1 AND substr(external_id,1,length(?2))=?2)
             FROM wallets WHERE id=?1",
            kassiber_store::rusqlite::params![wallet, prefix],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(database_error)?;
    let reserved = format
        .and_then(|name| Format::from_source_format(&name))
        .is_some_and(|format| exchange.files.iter().any(|file| file.format == format));
    if !held && !reserved {
        return Ok(());
    }
    Err(AppError::new(
        "validation",
        format!(
            "This wallet uses a {} export whose rows cannot be matched to the API history",
            exchange.provider
        ),
    )
    .with_hint("Use one source for this account. Keep the complete export for spot trades or sync a different account in its own wallet.")
    .with_details(dict([("reason", s("exchange_export_conflict"))])))
}

/// The exchange's own BTC balance against the wallet's book balance after the
/// import: what the wallet's included BTC rows add up to. Informational: a
/// mismatch is reported, never corrected.
fn provider_balance(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    balance: &contract::Balance,
) -> Result<Py, AppError> {
    let provider = match balance.msat {
        Ok(msat) => msat,
        Err(reason) => {
            return Ok(dict([
                ("status", s("unavailable")),
                ("asset", s("BTC")),
                ("reason", s(reason)),
            ]))
        }
    };
    let book: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(CASE WHEN direction = 'inbound' THEN amount \
             WHEN direction = 'outbound' THEN -amount - fee ELSE 0 END), 0) \
             FROM transactions WHERE profile_id = ? AND wallet_id = ? AND excluded = 0 AND asset = 'BTC'",
            [profile, wallet],
            |row| row.get(0),
        )
        .map_err(database_error)?;
    Ok(dict([
        (
            "status",
            s(if book == provider {
                "matches"
            } else {
                "mismatch"
            }),
        ),
        ("asset", s("BTC")),
        ("provider_msat", Py::from(provider)),
        ("book_msat", Py::from(book)),
        ("difference_msat", Py::from(book as i128 - provider as i128)),
    ]))
}

/// Stores the provider's known BTC balance as an `api` balance checkpoint
/// (docs/reference/balance-checkpoints.md) of the synced wallet and returns
/// its id; an identical checkpoint already stored is reused. A balance is a
/// diagnostic: an unknown figure stores nothing, and a checkpoint that cannot
/// be stored is rolled back alone and never fails the sync.
fn balance_checkpoint(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    balance: &contract::Balance,
    source: String,
) -> Option<String> {
    let msat = *balance.msat.as_ref().ok()?;
    let lock = kassiber_store::WriteLock::begin(conn, "exchange_balance_checkpoint").ok()?;
    let new = crate::checkpoints::New {
        wallet_id: wallet.to_owned(),
        asset: "BTC".to_owned(),
        as_of: balance.as_of.clone(),
        amount_msat: msat,
        origin: "api",
        scope: Some(balance.scope.to_owned()),
        origin_ref: Some(source),
        attachment_id: None,
        note: None,
    };
    let (id, _) = crate::checkpoints::record(&lock, profile, &new).ok()?;
    lock.commit().ok()?;
    Some(id)
}

/// The backend's name and its exchange kind, which must be `expected` when
/// one is given.
fn backend_kind(backend: &Py, expected: &str) -> Result<(PyStr, String), AppError> {
    let name = text(at(backend, "name"));
    let kind = match at(backend, "kind") {
        raw if truthy(raw) => kassiber_pytext::lower(kassiber_pytext::strip(&lossy(&text(raw)))),
        _ => String::new(),
    };
    if !KINDS.contains(&kind.as_str()) {
        return Err(AppError::new("validation", "")
            .with_python_message(concat(&[
                "Backend '".into(),
                name.clone(),
                format!("' has kind '{kind}', expected an exchange API kind").into(),
            ]))
            .with_hint(format!(
                "Use a backend kind of {}, or {}.",
                KINDS[..KINDS.len() - 1].join(", "),
                KINDS[KINDS.len() - 1]
            )));
    }
    if !expected.is_empty() && kind != expected {
        return Err(
            AppError::new("validation", "").with_python_message(concat(&[
                "Backend '".into(),
                name.clone(),
                format!("' has kind '{kind}', expected '{expected}'").into(),
            ])),
        );
    }
    Ok((name, kind))
}

/// What one exchange command reads with: the credentials, the base URL and
/// the transport the route binds.
struct Prepared {
    key: String,
    secret: String,
    base: String,
    transport: Json,
}

/// `fetch_*_records`' local steps: credentials, then base URL, timeout and
/// opener, all before any request.
fn prepare(backend: &Py, exchange: &Descriptor, name: &PyStr) -> Result<Prepared, AppError> {
    let label = exchange.provider;
    let key = backend_value(backend, &["token", "api_key", "username"]);
    let secret = backend_value(backend, &["auth_header", "api_secret", "password"]);
    // An exchange that authenticates with the key alone (Bitpanda) still
    // has a stray secret withheld from every error.
    let (key, secret) = match (key, secret) {
        (Some(key), secret) if exchange.key_only => (key, secret.unwrap_or_else(|| "".into())),
        (Some(key), Some(secret)) => (key, secret),
        _ if exchange.key_only => {
            return Err(AppError::new(
                "config_error",
                format!("{label} backend is missing its API key"),
            )
            .with_hint(format!(
                "Store a read-only {label} API key in token (backends create --token-stdin)."
            )))
        }
        _ => {
            return Err(AppError::new(
                "config_error",
                format!("{label} backend is missing API key/secret"),
            )
            .with_hint("Store the key in token and the secret in auth_header (or password)."))
        }
    };
    // Resolved configuration is stored text, so it never holds a surrogate.
    let (key, secret) = (lossy(&key), lossy(&secret));
    let base = backend_value(backend, &["url"])
        .map(|url| lossy(&url))
        .unwrap_or_else(|| exchange.default_url.to_owned());
    let base = base.trim_end_matches('/').to_owned();
    // The key and secret travel in every request, so they never go in the
    // clear to another machine: plain `http://` only to this computer or a
    // `.onion` address (Tor encrypts that route), and only through a proxy on
    // this computer. The error names no host (diagnostics keep messages).
    let proxy = backend_value(backend, &["tor_proxy"]).map(|proxy| lossy(&proxy));
    if let Some(hop) = kassiber_net::plain_http_hop(&base, proxy.as_deref()) {
        let route = match hop {
            kassiber_net::PlainHttpHop::Target => "to another machine",
            kassiber_net::PlainHttpHop::Proxy => "through a proxy on another machine",
        };
        return Err(AppError::new(
            "plain_http_refused",
            format!("{label} backend URL uses plain http:// {route}; Kassiber did not send the key"),
        )
        .with_hint("Use the server's https:// address. Plain http:// is accepted only to this computer (localhost) or to a .onion address, and only through a proxy on this computer."));
    }
    let timeout = timeout(backend)?;
    // Python's opener uses system trust and only `tor_proxy`; chain-backend
    // trust overrides, certificates and batch sizes never apply here.
    let mut transport = json!({"name": lossy(name), "url": base, "timeout": timeout});
    if let Some(proxy) = proxy {
        transport["tor_proxy"] = json!(proxy);
    }
    Ok(Prepared {
        key,
        secret,
        base,
        transport,
    })
}

fn book_id(conn: &Connection) -> Result<String, AppError> {
    Ok(conn
        .query_row(
            "SELECT value FROM settings WHERE key='database_instance_id'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?
        .unwrap_or_default())
}

/// The exchange of a kind [`backend_kind`] accepted. A kind the registry
/// does not know is a bug, never a reason to read another exchange's API.
fn exchange(kind: &str) -> Result<&'static Descriptor, AppError> {
    contract::registry::by_kind(kind).ok_or_else(|| {
        AppError::new(
            "internal_error",
            format!("No exchange API reader for kind '{kind}'"),
        )
    })
}

/// `_get_or_create_exchange_api_wallet`: an explicit reference, else the
/// provider's default label, else a new wallet (Python commits it at once).
/// A found wallet must have the exchange's kind (`exchange::require_kind`).
fn wallet(
    conn: &Connection,
    profile: &str,
    reference: &str,
    kind: &str,
    backend: &PyStr,
    ids: &mut Ids<'_>,
) -> Result<crate::Wallet, AppError> {
    let label = exchange(kind)?.provider;
    let existing: Option<String> = if reference.is_empty() {
        conn.query_row(
            "SELECT id FROM wallets WHERE profile_id=? AND lower(label)=lower(?) LIMIT 1",
            [profile, label],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?
    } else {
        Some(reference.to_owned())
    };
    if let Some(id) = existing {
        // Never a wallet of another kind: its rows would not link.
        let wallet = resolve(conn, profile, &id)?;
        exchange::require_kind(conn, &wallet, label, kind)?;
        return Ok(wallet);
    }
    create_wallet(conn, profile, label, kind, &lossy(backend), None, ids)
}

/// The exchange's settlement of fetched records with the rows the wallet
/// already stores under another identity (Binance's movements stored under
/// their txid by earlier builds): the records it changes are normalized
/// again. Runs inside the sync's write.
fn stored_ids(
    exchange: &Descriptor,
    conn: &Connection,
    wallet: &str,
    rows: &mut Vec<csv::Row>,
    normalized: &mut Vec<Record>,
) -> Result<(), AppError> {
    if exchange.kind != binance::EXCHANGE.kind {
        return Ok(());
    }
    let mut records: Vec<Py> = rows
        .iter()
        .map(|row| row.original.clone().unwrap_or(Py::Null))
        .collect();
    if binance::stored_ids(conn, wallet, &mut records)? {
        (*rows, *normalized) = normalized_rows(records, exchange.kind)?;
    }
    Ok(())
}

/// Kraken's reversed funding (`kraken::reversal`): the records whose raw row
/// names the row that books them back. `normalize` strips that marker from
/// every input. Only Kraken API and native ledger rows may restore it.
pub(super) fn reversed(rows: &[csv::Row], normalized: &mut [Record]) -> Result<(), AppError> {
    for (row, record) in rows.iter().zip(normalized.iter_mut()) {
        let raw = row
            .original
            .as_ref()
            .and_then(|original| get(original, "raw_json"))
            .and_then(|raw| match raw {
                Py::Str(text) => text.as_str().map(str::to_owned),
                _ => None,
            })
            .and_then(|text| serde_json::from_str::<Json>(&text).ok());
        let by = raw
            .as_ref()
            .and_then(|raw| raw.get(generic_json::REVERSED_BY))
            .and_then(Json::as_str);
        if let Some(by) = by {
            mark_reversed(record, by)?;
        }
    }
    Ok(())
}

/// Fetched records of exchange `kind` as import rows and normalized
/// records. A record whose payment hash the sync wrote is marked with the
/// writer (`SYNC_PAYMENT_HASH_MARK`, `<kind>_api`), which `normalize` strips
/// from every input.
fn normalized_rows(records: Vec<Py>, kind: &str) -> Result<(Vec<csv::Row>, Vec<Record>), AppError> {
    use kassiber_custody::evidence::SYNC_PAYMENT_HASH_MARK;
    if kind == "kraken" {
        kraken::check_sales(&records)?;
    }
    let rows: Vec<csv::Row> = records
        .into_iter()
        .map(|record| csv::Row {
            headers: vec![],
            data: generic_json::projection(&record),
            rest: None,
            original: Some(record),
        })
        .collect();
    let mut normalized = rows.iter().map(normalize).collect::<Result<Vec<_>, _>>()?;
    let writer = json!({ SYNC_PAYMENT_HASH_MARK: format!("{kind}_api") });
    for record in &mut normalized {
        if matches!(record.fields.get("payment_hash"), Some(Sql::Text(_))) {
            let raw = with_learned(
                &string(&record.fields, "raw_json"),
                &writer,
                &[SYNC_PAYMENT_HASH_MARK],
                &[],
            )?;
            record.fields.insert("raw_json".into(), Sql::Text(raw));
        }
    }
    Ok((rows, normalized))
}

/// The two halves of an exchange preview token: the history's Bitcoin rows
/// (swap legs aside, which only the `crypto` scope reads) and its rows per
/// other crypto asset, each bound to the book and the exchange.
fn history_digests(book: &str, kind: &str, records: &[Record]) -> (String, String) {
    let mut bitcoin: Vec<String> = Vec::new();
    let mut other: BTreeMap<String, i64> = BTreeMap::new();
    for r in records {
        let asset = string(&r.fields, "asset");
        match assets::class(&asset) {
            assets::Class::Bitcoin if string(&r.fields, "kind") != "swap" => bitcoin.push(
                json!([
                    string(&r.fields, "external_id"),
                    string(&r.fields, "occurred_at"),
                    string(&r.fields, "direction"),
                    asset,
                    integer_or_zero(r.fields.get("amount")),
                    integer_or_zero(r.fields.get("fee")),
                ])
                .to_string(),
            ),
            assets::Class::Crypto => *other.entry(asset).or_default() += 1,
            _ => {}
        }
    }
    bitcoin.sort();
    let digest = |part: &str, value: Json| {
        let bound = json!([
            "kassiber.import_preview.exchange.v1",
            book,
            kind,
            part,
            value
        ]);
        Sha256::digest(bound.to_string().as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    (
        digest("bitcoin", json!(bitcoin)),
        digest("other", json!(other)),
    )
}

/// The token `ui.connections.exchange.preview` hands out for `records`.
fn history_token(book: &str, kind: &str, records: &[Record]) -> String {
    let (bitcoin, other) = history_digests(book, kind, records);
    format!("v1.{bitcoin}.{other}")
}

/// Refuses a sync whose history is no longer the one `token` previewed, when
/// the wallet keeps other crypto assets: its Bitcoin rows and its rows per
/// other asset. A Bitcoin-only wallet's answer binds no history: the preview
/// is the `crypto` scope's read, and an exchange that reads only BTC hands
/// out no token at all.
fn check_history(
    book: &str,
    kind: &str,
    records: &[Record],
    scope: assets::Scope,
    token: &str,
) -> Result<(), AppError> {
    let parts: Vec<&str> = token.split('.').collect();
    let same = match parts[..] {
        ["v1", _, _] if scope == assets::Scope::Bitcoin => true,
        ["v1", bitcoin_part, other_part] => {
            let (bitcoin, other) = history_digests(book, kind, records);
            bitcoin_part == bitcoin && other_part == other
        }
        _ => false,
    };
    if same {
        Ok(())
    } else {
        Err(preview_stale("history"))
    }
}

/// The provider wallet `wallets sync-<kind>` creates on its first run:
/// `label`, `kind` and `{"backend": name}`, through the shared lifecycle;
/// with `scope`, the asset scope the desktop asked before the first sync.
fn create_wallet(
    conn: &Connection,
    profile: &str,
    label: &str,
    kind: &str,
    backend: &str,
    scope: Option<assets::Scope>,
    ids: &mut Ids<'_>,
) -> Result<crate::Wallet, AppError> {
    let mut config = json!({"backend": backend});
    if let Some(scope) = scope {
        config[assets::Scope::KEY] = json!(scope.as_str());
    }
    let workspace: String = conn
        .query_row(
            "SELECT workspace_id FROM profiles WHERE id=?",
            [profile],
            |r| r.get(0),
        )
        .map_err(database_error)?;
    let mut created = None;
    lifecycle::execute_with_creation_source(
        conn,
        lifecycle::Operation::Create {
            workspace_id: workspace,
            profile_id: profile.into(),
            label: label.into(),
            kind: kind.into(),
            account: None,
            config,
        },
        &mut |conn| {
            let id = ids.next(conn)?;
            created = Some(id.clone());
            Ok(lifecycle::CreationIdentity {
                id,
                created_at: ids.time(conn)?,
            })
        },
    )?;
    resolve(conn, profile, &created.expect("created wallet"))
}

/// One command's signed reads. Every request rechecks the exact route.
struct Client<'a> {
    http: &'a HttpClient,
    gate: &'a Gate,
    request: &'a kassiber_net::Request,
    consent: Option<&'a Consent>,
    deadline: Instant,
    base: &'a str,
    key: &'a str,
    secret: &'a str,
    source: &'static str,
    /// The user's own sync (`wallets sync-<kind>`, the desktop's Sync now),
    /// not the desktop's asset preview or key check: only it makes the reads
    /// an exchange needs for evidence beyond the history (Bitvavo's funding
    /// histories).
    sync: bool,
}
impl Client<'_> {
    fn authorize(&self) -> Result<(), AppError> {
        self.gate
            .authorize(self.request.clone(), self.consent.cloned())
            .map(drop)
            .map_err(|e| e.app_error())
    }
    /// A signature with a strictly increasing nonce. Acquire its lock in
    /// `sign` after the host slot and release it as soon as the reply arrives.
    fn ordered<G>(
        &self,
        url: &str,
        accepted: &'static [u16],
        sign: impl Fn() -> Result<(HttpRequest, G), AppError>,
    ) -> Result<kassiber_net::HttpResponse, AppError> {
        self.http.authenticated_response_holding(
            url,
            self.consent,
            self.deadline,
            self.source,
            accepted,
            sign,
        )
    }

    /// One authenticated GET whose `accepted` non-2xx statuses the caller reads.
    fn response(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        accepted: &'static [u16],
    ) -> Result<kassiber_net::HttpResponse, AppError> {
        self.http.authenticated_response(
            url,
            self.consent,
            self.deadline,
            self.source,
            accepted,
            || {
                let mut request = HttpRequest::new("GET", url).map_err(|e| e.app_error())?;
                for (name, value) in headers {
                    request = request.header(name, value).map_err(|e| e.app_error())?;
                }
                Ok(request)
            },
        )
    }
    /// [`Self::response`] with headers `sign` builds afresh for every
    /// attempt, so a retried request carries a new timestamp and signature.
    fn signed_response(
        &self,
        url: &str,
        accepted: &'static [u16],
        sign: impl Fn() -> Result<Vec<(&'static str, String)>, AppError>,
    ) -> Result<kassiber_net::HttpResponse, AppError> {
        let (consent, deadline) = (self.consent, self.deadline);
        self.http
            .authenticated_response(url, consent, deadline, self.source, accepted, || {
                let mut request = HttpRequest::new("GET", url).map_err(|e| e.app_error())?;
                for (name, value) in sign()? {
                    request = request.header(name, &value).map_err(|e| e.app_error())?;
                }
                Ok(request)
            })
    }
}

fn json_body(response: &kassiber_net::HttpResponse) -> Option<Py> {
    std::str::from_utf8(&response.body)
        .ok()
        .and_then(|text| kassiber_pytext::loads(text).ok())
}

fn hmac_sha256_hex(key: &[u8], message: &[u8]) -> String {
    let mut engine = hmac::HmacEngine::<sha256::Hash>::new(key);
    engine.input(message);
    hmac::Hmac::<sha256::Hash>::from_engine(engine).to_string()
}
fn hmac_sha512(key: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut engine = hmac::HmacEngine::<sha512::Hash>::new(key);
    for part in parts {
        engine.input(part);
    }
    hmac::Hmac::<sha512::Hash>::from_engine(engine)
        .as_byte_array()
        .to_vec()
}
fn now() -> Result<Duration, AppError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AppError::new("internal_error", "Clock precedes the Unix epoch"))
}
fn limit() -> AppError {
    AppError::new("protocol_error", "Exchange history exceeds import limits")
}

fn to_py(value: &Json) -> Result<Py, AppError> {
    kassiber_pytext::loads(&value.to_string())
        .map_err(|_| AppError::new("config_error", "Invalid backend configuration"))
}
/// `row.get(key)` (None when absent or not a dict).
fn at<'a>(row: &'a Py, key: &str) -> &'a Py {
    get(row, key).unwrap_or(&Py::Null)
}
/// `row.get(a) or row.get(b) or ...`: the first truthy value, else the last.
fn either<'a>(row: &'a Py, keys: &[&str]) -> &'a Py {
    let mut value = &Py::Null;
    for key in keys {
        value = at(row, key);
        if truthy(value) {
            break;
        }
    }
    value
}
/// `str(value)`, keeping lone surrogates.
fn text(value: &Py) -> PyStr {
    match value {
        Py::Str(value) => value.clone(),
        other => kassiber_envelope::py_str(other).into(),
    }
}
fn lossy(value: &PyStr) -> String {
    value
        .code_points()
        .map(|p| char::from_u32(p).unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}
/// `str.lower()`. Lone surrogates are uncased and split the text into runs.
fn lower(value: &PyStr) -> PyStr {
    let mut points = vec![];
    let mut run = String::new();
    for point in value.code_points() {
        match char::from_u32(point) {
            Some(c) => run.push(c),
            None => {
                points.extend(kassiber_pytext::lower(&run).chars().map(u32::from));
                run.clear();
                points.push(point);
            }
        }
    }
    points.extend(kassiber_pytext::lower(&run).chars().map(u32::from));
    PyStr::from_code_points(points).expect("code points")
}
fn concat(parts: &[PyStr]) -> PyStr {
    PyStr::from_code_points(parts.iter().flat_map(PyStr::code_points)).expect("code points")
}
/// `str_or_none(value)`.
fn str_or_none(value: &Py) -> Option<PyStr> {
    if *value == Py::Null {
        return None;
    }
    let text = kassiber_pytext::strip_py(&text(value));
    (text.code_points().next().is_some()).then_some(text)
}
/// `backends.backend_value(backend, *keys)`.
fn backend_value(backend: &Py, keys: &[&str]) -> Option<PyStr> {
    keys.iter().find_map(|key| str_or_none(at(backend, key)))
}
/// `backend_timeout(backend)`: `parse_int(value, 30)`.
fn timeout(backend: &Py) -> Result<u64, AppError> {
    let Some(value) = backend_value(backend, &["timeout"]) else {
        return Ok(30);
    };
    let parsed = kassiber_pytext::parse_int(&lossy(&value)).map_err(|_| {
        AppError::new("app_error", "")
            .with_python_message(concat(&["Invalid integer value: ".into(), value.clone()]))
    })?;
    // urllib would accept no positive timeout either; refuse before I/O.
    u64::try_from(parsed)
        .ok()
        .filter(|v| *v > 0)
        .ok_or_else(|| AppError::new("config_error", "Backend timeout must be positive"))
}

/// `_asset(value)`: `normalize_asset_code`, then exchange aliases. Kraken's
/// `Z` fiat prefix applies to fiat fields only ([`fiat_code`]): a four-letter
/// crypto code starting with Z (`ZETA`) is a ticker of its own.
fn asset(value: &Py) -> String {
    let code = normalized(value);
    match code.as_str() {
        "BTC" | "XBT" | "XXBT" => "BTC".into(),
        "LBTC" | "L-BTC" => "LBTC".into(),
        "XETH" => "ETH".into(),
        _ => code,
    }
}
/// A fiat field's code with Kraken's `Z` prefix dropped (`ZEUR`): Kraken's
/// trade quotes, and the fiat fields the reference read through the same
/// alias (Coinbase native amounts, Binance fiat payments). Never a crypto
/// code's, and the result must still be a fiat currency.
fn fiat_code(code: String) -> String {
    match code.strip_prefix('Z') {
        Some(rest) if code.chars().count() == 4 => rest.into(),
        _ => code,
    }
}
/// `normalize_asset_code(value)`: stripped and upper-cased, `l-btc` as
/// `LBTC`, a 64-hex Liquid asset id lower-cased. Each exchange applies its
/// own aliases on top.
fn normalized(value: &Py) -> String {
    let raw = if truthy(value) {
        lossy(&text(value))
    } else {
        String::new()
    };
    let raw = kassiber_pytext::strip(&raw);
    if raw.is_empty() {
        return String::new();
    }
    let lowered = kassiber_pytext::lower(raw);
    if lowered.chars().count() == 64
        && lowered
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        lowered
    } else if lowered == "l-btc" || lowered == "lbtc" {
        "LBTC".into()
    } else {
        kassiber_pytext::upper(raw)
    }
}
/// Whether a canonical code is a plain exchange ticker (`ETH`, `1INCH`):
/// ASCII capitals and digits, at most 20 characters. Anything else is not
/// mapped to an asset by guesswork.
fn ticker(code: &str) -> bool {
    (1..=20).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}
/// Refuses, naming the provider's row, a non-Bitcoin amount or fee finer
/// than the 11 decimals the book stores (docs/plan/24-crypto-assets.md),
/// before the coordinator would refuse it without the row's id.
fn exact(entry: &Entry, row: &str) -> Result<(), AppError> {
    if assets::class(&entry.asset) == assets::Class::Bitcoin {
        return Ok(());
    }
    for (field, value) in [("amount", &entry.amount), ("fee", &entry.fee)] {
        // Non-finite values keep the coordinator's own error. The check
        // reads the value as given: a context-rounded `abs` could shorten it.
        abs(value.clone())?;
        if let PriceNumber::Finite(value) = value {
            assets::exact_units(&entry.asset, field, &value.copy_abs()).map_err(|mut error| {
                error.message = format!("{} {row}: {}", entry.provider, error.message);
                error
            })?;
        }
    }
    Ok(())
}
fn is_bitcoin(code: &str) -> bool {
    matches!(code, "BTC" | "LBTC")
}
const FIAT: &[&str] = kassiber_transactions::FIAT_CODES;
fn is_fiat(code: &str) -> bool {
    FIAT.contains(&code)
}

/// `_decimal(value, default)`: `msat.dec`, i.e. `Decimal(str(value))`.
fn decimal(value: &Py, default: &str) -> Result<PriceNumber, AppError> {
    let raw = match value {
        Py::Null => return PriceNumber::parse(default),
        Py::Str(text) if text.code_points().next().is_none() => return PriceNumber::parse(default),
        other => text(other),
    };
    let invalid = || {
        AppError::new("app_error", "")
            .with_python_message(concat(&["Invalid decimal value: ".into(), raw.clone()]))
    };
    let parsed = raw.as_str().ok_or_else(invalid)?;
    PriceNumber::parse(parsed).map_err(|_| invalid())
}
fn number(value: &PriceNumber) -> Py {
    s(repr(value))
}
fn nan(value: &PriceNumber) -> bool {
    repr(value).contains("NaN")
}
/// `abs(value)`: a quiet NaN keeps its sign; a signaling NaN raises.
fn abs(value: PriceNumber) -> Result<PriceNumber, AppError> {
    match value {
        PriceNumber::Special(v) if v.contains("sNaN") => {
            Err(decimal_error(DecimalError::InvalidOperation))
        }
        PriceNumber::Special(v) if v.contains("NaN") => Ok(PriceNumber::Special(v)),
        other => super::river::abs(other),
    }
}
/// `value >= 0`.
fn at_least_zero(value: &PriceNumber) -> Result<bool, AppError> {
    match value {
        _ if nan(value) => Err(decimal_error(DecimalError::InvalidOperation)),
        PriceNumber::Finite(v) => Ok(!v.is_negative()),
        PriceNumber::Special(v) => Ok(!v.starts_with('-')),
    }
}
/// `value == 0`: quiet NaN compares unequal; a signaling NaN raises.
fn is_zero(value: &PriceNumber) -> Result<bool, AppError> {
    match value {
        PriceNumber::Special(v) if v.contains("sNaN") => {
            Err(decimal_error(DecimalError::InvalidOperation))
        }
        PriceNumber::Finite(v) => Ok(v.is_zero()),
        PriceNumber::Special(_) => Ok(false),
    }
}
/// `a / b` in the process context (prec 32, Etiny -1000030).
fn divide(a: &PriceNumber, b: &PriceNumber) -> Result<PriceNumber, AppError> {
    if let (PriceNumber::Finite(x), PriceNumber::Special(y)) = (a, b) {
        if y.ends_with("Infinity") {
            let negative = x.is_sign_negative() != y.starts_with('-');
            return PriceNumber::parse(if negative {
                "-0E-1000030"
            } else {
                "0E-1000030"
            });
        }
    }
    arithmetic(a, b, '/')
}
/// `float(value)`.
fn float(value: &PriceNumber) -> Result<f64, AppError> {
    match value {
        PriceNumber::Finite(v) => Ok(v.to_string().parse::<f64>().unwrap_or(f64::NAN)),
        PriceNumber::Special(v) if v.contains("sNaN") => Err(AppError::new(
            "internal_error",
            "cannot convert signaling NaN to float",
        )),
        PriceNumber::Special(v) if v.contains("NaN") => Ok(f64::NAN),
        PriceNumber::Special(v) if v.starts_with('-') => Ok(f64::NEG_INFINITY),
        PriceNumber::Special(_) => Ok(f64::INFINITY),
    }
}
/// `_seconds_epoch_to_iso` (scale 1) and `_ms_epoch_to_iso` (scale 1000).
fn epoch(value: &Py, milliseconds: bool) -> Result<Option<PyStr>, AppError> {
    if *value == Py::Null || matches!(value, Py::Str(v) if v.code_points().next().is_none()) {
        return Ok(None);
    }
    let mut seconds = decimal(value, "0")?;
    if milliseconds {
        seconds = divide(&seconds, &PriceNumber::parse("1000")?)?;
    }
    utc_iso(float(&seconds)?).map(|v| Some(v.into()))
}
/// `datetime.fromtimestamp(seconds, tz=utc).replace(microsecond=0)
/// .isoformat().replace("+00:00", "Z")`, with CPython's errors.
fn utc_iso(seconds: f64) -> Result<String, AppError> {
    let internal = |message: String| AppError::new("internal_error", message);
    if seconds.is_nan() {
        return Err(internal("Invalid value NaN (not a number)".into()));
    }
    // _PyTime_DoubleToDenominator(ROUND_HALF_EVEN) to whole microseconds.
    let mut whole = seconds.trunc();
    let micros = ((seconds - whole) * 1e6).round_ties_even();
    if micros >= 1e6 {
        whole += 1.0;
    } else if micros < 0.0 {
        whole -= 1.0;
    }
    if !(-9_223_372_036_854_775_808.0..=9_223_372_036_854_775_808.0).contains(&whole) {
        return Err(internal(
            "timestamp out of range for platform time_t".into(),
        ));
    }
    let whole = whole as i64;
    let days = whole.div_euclid(86_400);
    let second = whole.rem_euclid(86_400);
    let (year, month, day) = kassiber_pytext::zone::civil_from_days(days);
    // glibc gmtime_r refuses a tm_year that does not fit in int.
    if i32::try_from(year - 1900).is_err() {
        return Err(internal(
            "[Errno 75] Value too large for defined data type".into(),
        ));
    }
    if !(1..=9999).contains(&year) {
        return Err(internal(format!("year {year} is out of range")));
    }
    Ok(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        second / 3600,
        second / 60 % 60,
        second % 60
    ))
}

/// Python's `_record(...)`. Text values stay `str` so the coordinator sees
/// `str(Decimal)` exactly as it would for a JSON file record.
struct Entry {
    provider: &'static str,
    external_id: PyStr,
    occurred_at: Option<PyStr>,
    inbound: bool,
    asset: String,
    amount: PriceNumber,
    fee: PriceNumber,
    kind: &'static str,
    raw: Py,
    description: Option<PyStr>,
    pricing: Option<Pricing>,
}
struct Pricing {
    fiat_currency: String,
    fiat_value: PriceNumber,
    fiat_rate: Option<PriceNumber>,
    method: &'static str,
    external_ref: PyStr,
}
fn record(entry: Entry) -> Result<Py, AppError> {
    // Every exchange's amount and fee is checked here, as parsed, before the
    // net-of-fee sum and the `abs` below round them to the decimal context:
    // a value finer than 11 decimals would otherwise be stored rounded
    // (docs/plan/24-crypto-assets.md).
    exact(
        &entry,
        &format!("transaction '{}'", lossy(&entry.external_id)),
    )?;
    let Entry {
        provider,
        external_id,
        occurred_at,
        inbound,
        asset,
        amount,
        fee,
        kind,
        raw,
        description,
        mut pricing,
    } = entry;
    // Another asset arriving with a fee in itself stores what the wallet
    // gained; a price then covers the net quantity, so the provider's gross
    // unit price gives way to value over amount.
    let (amount, fee) = match inbound
        .then(|| {
            let row = format!("{provider} {}", lossy(&external_id));
            assets::net_inbound(&asset, &amount, &fee, &row)
        })
        .transpose()?
        .flatten()
    {
        Some(net_amount) => {
            if let Some(pricing) = &mut pricing {
                pricing.fiat_rate = None;
            }
            (net_amount, PriceNumber::Finite(Decimal::zero()))
        }
        None => (amount, fee),
    };
    // A sell's amount is negative; its unit price is not. A value that is not
    // positive prices nothing, so the row stays unpriced.
    let rate = match &pricing {
        Some(Pricing {
            fiat_rate: None,
            fiat_value,
            ..
        }) if positive(fiat_value)? && truth(&amount) => {
            Some(divide(fiat_value, &abs(amount.clone())?)?)
        }
        Some(pricing) => pricing.fiat_rate.clone(),
        None => None,
    };
    let quantity = number(&abs(amount)?);
    let fee = number(&abs(fee)?);
    let occurred = occurred_at.map_or(Py::Null, Py::Str);
    let mut result = vec![
        ("txid", Py::Str(external_id)),
        ("occurred_at", occurred.clone()),
        ("direction", s(if inbound { "inbound" } else { "outbound" })),
        ("asset", s(asset.as_str())),
        ("amount", quantity),
        ("fee", fee),
    ];
    match pricing {
        Some(pricing) => result.extend([
            ("fiat_rate", rate.as_ref().map_or(Py::Null, number)),
            ("fiat_value", number(&pricing.fiat_value)),
            ("fiat_currency", s(pricing.fiat_currency.as_str())),
            ("pricing_source_kind", s("exchange_execution")),
            ("pricing_provider", s(provider)),
            (
                "pricing_pair",
                s(format!("{asset}-{}", pricing.fiat_currency)),
            ),
            ("pricing_timestamp", occurred),
            ("pricing_method", s(pricing.method)),
            ("pricing_external_ref", Py::Str(pricing.external_ref)),
            ("pricing_quality", s("exact")),
        ]),
        None => result.extend(
            [
                "fiat_rate",
                "fiat_value",
                "fiat_currency",
                "pricing_source_kind",
                "pricing_provider",
                "pricing_pair",
                "pricing_timestamp",
                "pricing_method",
                "pricing_external_ref",
                "pricing_quality",
            ]
            .map(|key| (key, Py::Null)),
        ),
    }
    let raw = kassiber_pyjson::dumps(
        &raw,
        &kassiber_pyjson::Options {
            sort_keys: true,
            ..Default::default()
        },
    )
    .map_err(|e| AppError::new("internal_error", e.to_string()))?;
    result.extend([
        ("kind", s(kind)),
        (
            "description",
            Py::Str(description.unwrap_or_else(|| format!("{provider} {kind}").into())),
        ),
        ("counterparty", s(provider)),
        ("raw_json", s(raw)),
    ]);
    Ok(dict(result))
}
/// `dict(row)` as a fresh mapping, or with extra keys merged as `{**a, k: v}`.
fn merged(first: &[(&str, Py)], row: &Py, last: &[(&str, Py)]) -> Py {
    let mut result = dict::<&str>([]);
    for (key, value) in first {
        kassiber_envelope::set(&mut result, key, value.clone());
    }
    if let (Py::Dict(items), Py::Dict(target)) = (row, &mut result) {
        for (key, value) in items {
            match target.iter_mut().find(|(k, _)| k == key) {
                Some((_, slot)) => *slot = value.clone(),
                None => target.push((key.clone(), value.clone())),
            }
        }
    }
    for (key, value) in last {
        kassiber_envelope::set(&mut result, key, value.clone());
    }
    result
}
fn key_text(key: &Key) -> PyStr {
    match key {
        Key::Str(text) => text.clone(),
        Key::Null => "None".into(),
        Key::Bool(true) => "True".into(),
        Key::Bool(false) => "False".into(),
        Key::Int(n) => n.to_string().into(),
        Key::Float(f) => kassiber_pyjson::float_repr(*f).into(),
    }
}

// Helpers every exchange adapter shares (docs/reference/rust-exchange-sync.md).

/// A sync whose successful pages echoed a request credential stores nothing.
fn echo_refusal(provider: &str) -> AppError {
    AppError::new(
        "credential_echo",
        format!("{provider} returned an API credential in its response; nothing was imported"),
    )
    .with_hint("The exchange echoed the key, the secret or a request signature. Revoke and replace this key, then report the response shape.")
}

/// A read's error as it may leave: every credential the reads carried is
/// withheld from it. When a successful page echoed a request credential, an
/// error built from that page (a mapping refusal quoting a truncated field,
/// say) can still hold part of one, which no whole-value scrub finds: the
/// echo refusal replaces such an error.
fn leaving(error: AppError, client: &Client<'_>) -> AppError {
    let credentials = client.http.display_credentials();
    let error = scrub_error(error, &credentials);
    if client.http.echoed() && quotes_part(&error, &credentials) {
        return echo_refusal(client.source);
    }
    error
}

/// Whether `error`'s message or a detail string holds [`PART`] or more
/// consecutive characters of one of `credentials`.
fn quotes_part(error: &AppError, credentials: &[String]) -> bool {
    /// A run this long of a credential counts as quoting it.
    const PART: usize = 8;
    fn texts(value: &Py, out: &mut Vec<String>) {
        match value {
            Py::Str(text) => out.push(lossy(text)),
            Py::List(items) => items.iter().for_each(|item| texts(item, out)),
            Py::Dict(items) => items.iter().for_each(|(_, item)| texts(item, out)),
            _ => {}
        }
    }
    let mut shown = vec![error.message.clone()];
    if let Some(details) = &error.details {
        texts(details, &mut shown);
    }
    credentials.iter().any(|credential| {
        let chars: Vec<char> = credential.chars().collect();
        chars.windows(PART).any(|run| {
            let run: String = run.iter().collect();
            shown.iter().any(|text| text.contains(&run))
        })
    })
}

/// `error` with every one of `credentials` withheld, at any length, from its
/// message and every detail string; a numeric detail equal to one is
/// dropped. The hint is Kassiber's own text and stays whole. Strings are
/// scrubbed over code points, so a provider's lone surrogate survives beside
/// a withheld credential, as Python's `withhold_credentials` keeps it.
fn scrub_error(mut error: AppError, credentials: &[String]) -> AppError {
    use kassiber_credentials::{withhold, withhold_py, Forms};
    fn walk(value: &mut Py, forms: &Forms, credentials: &[String]) {
        match value {
            Py::Str(text) => *text = withhold_py(text, forms),
            Py::Int(number) if credentials.contains(&number.to_string()) => *value = Py::Null,
            Py::List(items) => items
                .iter_mut()
                .for_each(|item| walk(item, forms, credentials)),
            Py::Dict(items) => items
                .iter_mut()
                .for_each(|(_, item)| walk(item, forms, credentials)),
            _ => {}
        }
    }
    let forms = kassiber_credentials::credential_forms(credentials);
    if forms.is_empty() {
        return error;
    }
    error.message = withhold(&error.message, &forms);
    if let Some(points) = &mut error.message_codepoints {
        **points = withhold_py(points, &forms);
    }
    if let Some(details) = &mut error.details {
        walk(details, &forms, credentials);
    }
    error
}

/// A provider's error code as Kassiber's own value: the matching entry of
/// `table`, else "unknown", never the provider's string.
fn known_code(code: &str, table: &[&'static str]) -> Py {
    table
        .iter()
        .find(|known| **known == code)
        .map_or_else(|| s("unknown"), |known| s(*known))
}
/// A numeric provider code inside one of the `documented` ranges, else
/// "unknown" (null when absent).
fn known_number(code: &Py, documented: &[std::ops::RangeInclusive<i64>]) -> Py {
    match code {
        Py::Null => Py::Null,
        Py::Int(number) => i64::try_from(number.clone())
            .ok()
            .filter(|n| documented.iter().any(|range| range.contains(n)))
            .map_or_else(|| s("unknown"), Py::from),
        _ => s("unknown"),
    }
}

/// `<provider> transaction '<id>' has <what>`: a row Kassiber cannot read
/// exactly; nothing is imported.
pub(super) fn malformed(provider: &str, id: &str, what: &str) -> AppError {
    AppError::new(
        "validation",
        format!("{provider} transaction '{id}' has {what}"),
    )
    .with_hint(format!(
        "{provider} returned a transaction Kassiber cannot read exactly; nothing was imported."
    ))
}
/// `<provider> transaction '<id>' (type '<kind>') <reason>`: a row Kassiber
/// refuses to book; nothing is imported and `hint` says what to do.
pub(super) fn refusal(
    provider: &str,
    id: &str,
    kind: &str,
    reason: impl std::fmt::Display,
    hint: &str,
) -> AppError {
    AppError::new(
        "validation",
        format!("{provider} transaction '{id}' (type '{kind}') {reason}"),
    )
    .with_hint(hint.to_owned())
}

/// A BTC amount as whole msat by its own digits, without context rounding:
/// `None` when it is finer than a millisatoshi, negative or out of range.
pub(super) fn exact_msat(btc: &Decimal) -> Option<i64> {
    const DECIMALS: i64 = 11;
    if btc.is_zero() {
        return Some(0);
    }
    if btc.is_sign_negative() {
        return None;
    }
    let (mut coefficient, mut exponent) = (btc.coefficient_u128()?, btc.exponent());
    while exponent < -DECIMALS && coefficient % 10 == 0 {
        coefficient /= 10;
        exponent += 1;
    }
    let scale = u32::try_from(exponent.checked_add(DECIMALS)?).ok()?;
    i64::try_from(coefficient.checked_mul(10u128.checked_pow(scale)?)?).ok()
}
/// Whole msat as a BTC decimal.
pub(super) fn btc_decimal(msat: i64) -> Result<Decimal, AppError> {
    let (whole, rest) = (
        msat.div_euclid(100_000_000_000),
        msat.rem_euclid(100_000_000_000),
    );
    format!("{whole}.{rest:011}").parse().map_err(decimal_error)
}

/// A decimal written plainly: digits with an optional fraction and, when
/// `signed` (a file export), a leading minus or an exponent (`1e-05`).
/// Anything else (blank, `NaN`, separators, `+`) is `None`.
pub(super) fn strict_decimal(text: &str, signed: bool) -> Option<Decimal> {
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let unsigned = text.strip_prefix('-').filter(|_| signed).unwrap_or(text);
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) if signed => (mantissa, Some(exponent)),
        Some(_) => return None,
        None => (unsigned, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty() || !digits(whole) || !digits(fraction) || mantissa.ends_with('.') {
        return None;
    }
    if let Some(exponent) = exponent {
        let exponent = exponent.strip_prefix(['-', '+']).unwrap_or(exponent);
        if exponent.is_empty() || !digits(exponent) || exponent.len() > 3 {
            return None;
        }
    }
    text.parse().ok()
}
/// One spelling per number (`0.0040` and `0.004` are both `0.004`), so two
/// sources that compute an amount differently store the same text and
/// fingerprint.
pub(super) fn canonical(value: &Decimal) -> Result<PriceNumber, AppError> {
    let fixed = value.to_fixed_string().map_err(decimal_error)?;
    let trimmed = match fixed.contains('.') {
        true => fixed.trim_end_matches('0').trim_end_matches('.'),
        false => fixed.as_str(),
    };
    PriceNumber::parse(trimmed)
}

/// Tag on rows whose order within one second Kassiber cannot know: stored
/// times are whole seconds, and a later import's rows take source positions
/// after an earlier import's, whatever their milliseconds.
pub(super) const ORDER_TAG: &str = "same-second-order-uncertain";
/// The rows of a wallet in one second, with what decides whether their
/// order matters ([`Ordered`]), read through the profile/time index
/// (`idx_transactions_profile_page`).
pub(super) const SAME_SECOND_SQL: &str =
    "SELECT id, direction, asset, COALESCE(kind_override, kind), amount, fee, fiat_currency, fiat_value_exact FROM transactions WHERE profile_id=?1 AND occurred_at=?3 AND wallet_id=?2";

/// What decides whether two rows of one second are order-sensitive: FIFO
/// and LIFO take lots in the journals' order, which within a second is
/// source position and id, not the provider's sub-second time.
#[derive(Clone)]
struct Ordered {
    direction: String,
    asset: Option<String>,
    kind: Option<String>,
    amount: i64,
    fee: i64,
    currency: Option<String>,
    value: Option<String>,
}
impl Ordered {
    fn read(
        r: &kassiber_store::rusqlite::Row<'_>,
    ) -> kassiber_store::rusqlite::Result<(String, Self)> {
        Ok((
            r.get(0)?,
            Ordered {
                direction: r.get(1)?,
                asset: r.get(2)?,
                kind: r.get(3)?,
                amount: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                fee: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                currency: r.get(6)?,
                value: r.get(7)?,
            },
        ))
    }

    /// Whether swapping the two rows can change basis or gains. Rows of
    /// opposite directions always can. Rows of one direction and one asset
    /// can unless they are the same kind, priced in one currency at the same
    /// value per unit and charged the same fee per unit: lots that differ
    /// only in size. Anything unpriced or not exactly comparable counts as
    /// sensitive; a row of another asset in the same direction is its own lot.
    fn sensitive(&self, other: &Ordered) -> bool {
        if self.direction != other.direction {
            return true;
        }
        if self.asset != other.asset {
            return false;
        }
        // a / self.amount == b / other.amount, exactly.
        let per_unit = |a: i128, b: i128| {
            a.checked_mul(i128::from(other.amount))
                .zip(b.checked_mul(i128::from(self.amount)))
                .is_some_and(|(left, right)| left == right)
        };
        let same_value = || -> Option<bool> {
            let mine: Decimal = self.value.as_deref()?.parse().ok()?;
            let theirs: Decimal = other.value.as_deref()?.parse().ok()?;
            let floor = mine.exponent().min(theirs.exponent());
            let scaled = |d: &Decimal| -> Option<i128> {
                let shift = u32::try_from(d.exponent().checked_sub(floor)?).ok()?;
                let magnitude = i128::try_from(d.coefficient_u128()?)
                    .ok()?
                    .checked_mul(10i128.checked_pow(shift)?)?;
                Some(if d.is_sign_negative() {
                    -magnitude
                } else {
                    magnitude
                })
            };
            Some(per_unit(scaled(&mine)?, scaled(&theirs)?))
        };
        !(self.kind == other.kind
            && self.amount > 0
            && other.amount > 0
            && self.currency.is_some()
            && self.currency == other.currency
            && per_unit(i128::from(self.fee), i128::from(other.fee))
            && same_value() == Some(true))
    }
}

/// After an import into `wallet`: each row it inserted into a second that
/// holds an order-sensitive row ([`Ordered::sensitive`]: the other
/// direction, or the same direction at another unit cost) from an earlier
/// import is tagged [`ORDER_TAG`] with those rows, for review; their order
/// decides FIFO and LIFO basis, and stored times are whole seconds. With `together` (an API
/// sync, which records no source positions, so the journals order a
/// second's rows by id rather than the provider's sub-second order) rows of
/// this import in one second are tagged with each other too; a file import
/// keeps its rows' order as their source positions. Returns how many rows
/// carry the tag.
pub(super) fn tag_same_second(
    conn: &Connection,
    profile: &str,
    wallet: &str,
    inserted: &[String],
    together: bool,
    ids: &mut Ids<'_>,
) -> Result<i64, AppError> {
    let new: std::collections::BTreeSet<&str> = inserted.iter().map(String::as_str).collect();
    let mut uncertain = std::collections::BTreeSet::<String>::new();
    let mut row = conn
        .prepare("SELECT occurred_at FROM transactions WHERE id=?")
        .map_err(database_error)?;
    let mut same_second = conn.prepare(SAME_SECOND_SQL).map_err(database_error)?;
    for id in inserted {
        let occurred: String = row.query_row([id], |r| r.get(0)).map_err(database_error)?;
        let second = same_second
            .query_map([profile, wallet, &occurred], Ordered::read)
            .map_err(database_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(database_error)?;
        let Some(mine) = second.iter().find(|(e, _)| e == id).map(|(_, o)| o.clone()) else {
            continue;
        };
        let earlier: Vec<String> = second
            .into_iter()
            .filter(|(e, other)| {
                e != id && (together || !new.contains(e.as_str())) && mine.sensitive(other)
            })
            .map(|(e, _)| e)
            .collect();
        if !earlier.is_empty() {
            uncertain.insert(id.clone());
            uncertain.extend(earlier);
        }
    }
    if uncertain.is_empty() {
        return Ok(0);
    }
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM tags WHERE profile_id=? AND code=?",
            [profile, ORDER_TAG],
            |r| r.get(0),
        )
        .optional()
        .map_err(database_error)?;
    let tag = match existing {
        Some(tag) => tag,
        None => {
            let workspace: String = conn
                .query_row(
                    "SELECT workspace_id FROM profiles WHERE id=?",
                    [profile],
                    |r| r.get(0),
                )
                .map_err(database_error)?;
            let id = ids.next(conn)?;
            conn.execute(
                "INSERT INTO tags(id,workspace_id,profile_id,code,label,created_at) VALUES(?,?,?,?,?,?)",
                kassiber_store::rusqlite::params![id, workspace, profile, ORDER_TAG, "Same-second order uncertain", ids.time(conn)?],
            )
            .map_err(database_error)?;
            id
        }
    };
    for transaction in &uncertain {
        conn.execute(
            "INSERT OR IGNORE INTO transaction_tags(transaction_id,tag_id) VALUES(?,?)",
            [transaction.as_str(), tag.as_str()],
        )
        .map_err(database_error)?;
    }
    Ok(uncertain.len() as i64)
}
/// An asset code as a file export writes it, normalized as API rows are.
pub(super) fn asset_code(text: &str) -> String {
    asset(&s(text))
}
