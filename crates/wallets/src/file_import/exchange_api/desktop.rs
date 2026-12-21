//! Desktop exchange connections (Rust only): the explicit key check, the
//! provider wallet a new connection gets, and the wallets a sync may target.
//!
//! The check reads with the same signed requests, transport and credential
//! withholding as `wallets sync-<kind>`, under a consent the caller mints for
//! exactly this route. The wallet is the one the CLI sync creates on its first
//! run, so a desktop connection stores the CLI's bytes.
use super::*;

/// One check has two minutes; it reads a page or two at most.
const PROBE_BUDGET: Duration = Duration::from_secs(120);

/// The signed reads of one desktop request bound to `action` (its kind),
/// the book, the exchange and the transport, under the consent the caller
/// mints for exactly that route.
#[allow(clippy::too_many_arguments)]
fn with_client<T>(
    book: &str,
    backend: &Py,
    (name, exchange): (&PyStr, &'static Descriptor),
    action: &str,
    gate: &Gate,
    version: &str,
    consent: &mut dyn FnMut(&Route) -> Option<Consent>,
    budget: Duration,
    read: impl FnOnce(&Client<'_>) -> Result<T, AppError>,
) -> Result<T, AppError> {
    let prepared = prepare(backend, exchange, name)?;
    let kind = exchange.kind;
    let binding: [u8; 32] = Sha256::digest(
        serde_json::to_vec(&json!([action, book, kind, prepared.transport])).expect("JSON binding"),
    )
    .into();
    let transport = Backend::new(&prepared.transport, false)?.with_action_binding(binding);
    let route = Route {
        request: transport.request().clone(),
        control: Default::default(),
    };
    let consent = consent(&route);
    let (key, secret, base) = (&prepared.key, &prepared.secret, &prepared.base);
    let client = Client {
        http: &HttpClient::new(transport, gate.clone(), version)
            .with_exchange_control(route.control.get())
            .withholding(&[key, secret]),
        gate,
        request: &route.request,
        consent: consent.as_ref(),
        deadline: Instant::now() + budget,
        base,
        key,
        secret,
        source: exchange.provider,
        sync: false,
    };
    // An echoed request credential (a signature, say) leaves every error.
    let result = read(&client).map_err(|error| leaving(error, &client))?;
    if client.http.echoed() {
        return Err(echo_refusal(exchange.provider));
    }
    client.authorize()?;
    Ok(result)
}

/// Capture the book identity and the exact backend before leaving the
/// request loop. Probe, preview and Coinos discovery never need SQLite.
pub struct Read {
    book: String,
    backend: Json,
    gate: Gate,
    version: String,
}

impl Read {
    pub fn new(
        conn: &Connection,
        backend: Json,
        gate: &Gate,
        version: &str,
    ) -> Result<Self, AppError> {
        Ok(Self {
            book: book_id(conn)?,
            backend,
            gate: gate.clone(),
            version: version.to_owned(),
        })
    }
}

/// `ui.connections.exchange.test`: the fewest signed reads that prove the
/// key reads what the sync needs, and, where the exchange tells, that it
/// cannot trade or withdraw. Nothing is written.
pub fn probe(
    conn: &Connection,
    backend: &Json,
    gate: &Gate,
    version: &str,
    consent: &mut dyn FnMut(&Route) -> Option<Consent>,
) -> Result<Py, AppError> {
    Read::new(conn, backend.clone(), gate, version)?.probe(consent)
}

impl Read {
    pub fn probe(
        &self,
        consent: &mut dyn FnMut(&Route) -> Option<Consent>,
    ) -> Result<Py, AppError> {
        let backend = to_py(&self.backend)?;
        let (name, kind) = backend_kind(&backend, "")?;
        let exchange = exchange(&kind)?;
        let read_only = with_client(
            &self.book,
            &backend,
            (&name, exchange),
            "ui.connections.exchange.test",
            &self.gate,
            &self.version,
            consent,
            PROBE_BUDGET,
            exchange.probe,
        )?;
        Ok(dict([
            ("exchange", s(kind.as_str())),
            ("ok", Py::Bool(true)),
            // A successful history read alone cannot establish read-only access.
            ("read_only", read_only.map_or(Py::Null, Py::Bool)),
        ]))
    }
}

/// `ui.connections.exchange.preview`: the history a pasted key reads, under
/// the `crypto` scope, counted by asset before the connection exists, so the
/// user chooses the new wallet's scope before its one sync
/// (docs/reference/exchange-desktop.md#other-crypto-assets). The same signed
/// reads as the sync, under a consent for this route; nothing is written.
/// Bitcoin-only APIs have no choice to offer and make no preview request.
pub fn preview(
    conn: &Connection,
    backend: &Json,
    gate: &Gate,
    version: &str,
    consent: &mut dyn FnMut(&Route) -> Option<Consent>,
) -> Result<Py, AppError> {
    Read::new(conn, backend.clone(), gate, version)?.preview(consent)
}

impl Read {
    pub fn preview(
        &self,
        consent: &mut dyn FnMut(&Route) -> Option<Consent>,
    ) -> Result<Py, AppError> {
        let backend = to_py(&self.backend)?;
        let (name, kind) = backend_kind(&backend, "")?;
        let exchange = exchange(&kind)?;
        let source = ("exchange", kind.as_str());
        // An exchange whose API reads only BTC has no other asset to offer.
        if exchange.reads == contract::Reads::BitcoinOnly {
            return Ok(assets::Preview::default().envelope(source));
        }
        let (mapped, crypto_error) = with_client(
            &self.book,
            &backend,
            (&name, exchange),
            "ui.connections.exchange.preview",
            &self.gate,
            &self.version,
            consent,
            BUDGET,
            |client| {
                let mut mapper = Mapper::new(exchange, assets::Scope::Crypto, "").previewing();
                (exchange.fetch)(client, &mut mapper)?;
                let refused = mapper
                    .crypto_refused
                    .take()
                    .map(|error| leaving(error, client).message);
                Ok((mapper.finish(), refused))
            },
        )?;
        let mut preview = assets::Preview::from_tally(&mapped.tally);
        preview.crypto_refused = crypto_error;
        if preview.crypto_refused.is_none() {
            let field = |record: &Py, key: &str| {
                kassiber_envelope::get(record, key)
                    .map(kassiber_envelope::py_str)
                    .unwrap_or_default()
            };
            let assets: Vec<String> = mapped.records.iter().map(|r| field(r, "asset")).collect();
            preview.count_rows(assets.iter().map(String::as_str));
            // The `bitcoin` scope refuses a trade of BTC against another crypto
            // asset; in the `crypto` scope it is a pair of swap legs.
            if mapped.records.iter().any(|r| {
                field(r, "kind") == "swap"
                    && assets::class(&field(r, "asset")) == assets::Class::Bitcoin
            }) {
                preview.bitcoin_refused = Some(format!(
            "{} trades Bitcoin against other crypto assets in this history, which a Bitcoin-only wallet cannot import",
            exchange.provider
        ));
            }
            preview.crypto = true;
        }
        // A sync is a new read. Bind the answer to the history previewed here.
        let (_, normalized) = normalized_rows(mapped.records, exchange.kind)?;
        let token = history_token(&self.book, &kind, &normalized);
        let mut envelope = preview.envelope(source);
        kassiber_envelope::set(&mut envelope, "preview_token", s(token));
        Ok(envelope)
    }
}

/// Check locally verifiable credentials before storing the connection.
/// Only an explicit probe or sync can verify the key with the provider.
pub fn validate_key(kind: &str, url: &str, key: &str, secret: &str) -> Result<(), AppError> {
    match kind {
        "coinbase" => coinbase::validate_key(url, key, secret),
        "kraken" => kraken::decode_secret(secret).map(drop),
        "coinos" => coinos_read_only(key),
        _ => Ok(()),
    }
}

/// Refuses, locally, anything but a current Coinos read-only token: the
/// main token can spend and never leaves the machine.
pub fn coinos_read_only(token: &str) -> Result<(), AppError> {
    coinos::read_only_token(token, now()?.as_secs())
}

/// One explicit read of the whole history a pasted key reads, mapped as the
/// sync maps it under the `bitcoin` scope, bound to `action`; nothing is
/// written. The records and the exchange's own counts of what it left out.
pub fn history(
    conn: &Connection,
    backend: &Json,
    action: &str,
    gate: &Gate,
    version: &str,
    consent: &mut dyn FnMut(&Route) -> Option<Consent>,
) -> Result<(Vec<Py>, Option<Py>), AppError> {
    Read::new(conn, backend.clone(), gate, version)?.history(action, consent)
}

impl Read {
    pub fn history(
        &self,
        action: &str,
        consent: &mut dyn FnMut(&Route) -> Option<Consent>,
    ) -> Result<(Vec<Py>, Option<Py>), AppError> {
        let backend = to_py(&self.backend)?;
        let (name, kind) = backend_kind(&backend, "")?;
        let exchange = exchange(&kind)?;
        with_client(
            &self.book,
            &backend,
            (&name, exchange),
            action,
            &self.gate,
            &self.version,
            consent,
            BUDGET,
            |client| {
                let mut mapper = Mapper::new(exchange, assets::Scope::Bitcoin, "").previewing();
                (exchange.fetch)(client, &mut mapper)?;
                let mapped = mapper.finish();
                Ok((mapped.records, mapped.skipped))
            },
        )
    }
}

/// The provider wallet for a new connection: `label`, `kind` and
/// `{"backend": name}`, exactly as `wallets sync-<kind>` creates it.
pub fn create_wallet(
    conn: &Connection,
    profile: &str,
    label: &str,
    kind: &str,
    backend: &str,
    identity: Option<&Identity>,
) -> Result<crate::Wallet, AppError> {
    create_scoped_wallet(conn, profile, label, kind, backend, None, identity)
}

/// [`create_wallet`] with the asset scope the user chose before the first
/// sync (docs/reference/exchange-desktop.md#other-crypto-assets); `None`
/// stores none, which reads as `bitcoin`.
pub fn create_scoped_wallet(
    conn: &Connection,
    profile: &str,
    label: &str,
    kind: &str,
    backend: &str,
    scope: Option<assets::Scope>,
    identity: Option<&Identity>,
) -> Result<crate::Wallet, AppError> {
    if !KINDS.contains(&kind) {
        return Err(AppError::new(
            "validation",
            format!("Unsupported exchange '{kind}'"),
        ));
    }
    let mut ids = Ids { identity, at: 0 };
    super::create_wallet(conn, profile, label, kind, backend, scope, &mut ids)
}

/// An exchange wallet in a profile and the backend its sync reads.
pub struct Target {
    pub id: String,
    pub label: String,
    pub kind: String,
    /// `config_json.backend`, when the wallet names one.
    pub backend: Option<String>,
}

fn target(id: String, label: String, kind: String, config: Option<String>) -> Target {
    let backend = config
        .and_then(|config| serde_json::from_str::<Json>(&config).ok())
        .and_then(|config| {
            config
                .get("backend")
                .and_then(Json::as_str)
                .map(str::to_owned)
        })
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty());
    Target {
        id,
        label,
        kind,
        backend,
    }
}

/// The wallet `reference` names (id first, then label) when it is an
/// exchange API wallet.
pub fn sync_target(conn: &Connection, profile: &str, reference: &str) -> Result<Target, AppError> {
    let wallet = resolve(conn, profile, reference)?;
    let (kind, config): (String, Option<String>) = conn
        .query_row(
            "SELECT lower(trim(kind)),config_json FROM wallets WHERE id=?",
            [&wallet.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(database_error)?;
    if !KINDS.contains(&kind.as_str()) {
        return Err(AppError::new(
            "validation",
            format!(
                "Wallet '{}' is not an exchange API connection",
                wallet.label
            ),
        )
        .with_hint("Use Refresh for wallets that sync from a chain backend or a file."));
    }
    let target = target(wallet.id, wallet.label, kind, config);
    // A wallet of an exchange kind that imports a file (a CSV export) is an
    // API connection only once a backend is attached to it.
    if target.backend.is_none() {
        return Err(AppError::new(
            "validation",
            format!("Wallet '{}' has no exchange API key attached", target.label),
        )
        .with_hint(
            "Refresh it from its file, or attach a read-only API key to it in Add connection.",
        ));
    }
    Ok(target)
}

/// Every exchange API wallet in the profile (an exchange kind with a backend
/// attached), by label. A file-only wallet of that kind is not one.
pub fn targets(conn: &Connection, profile: &str) -> Result<Vec<Target>, AppError> {
    let mut stmt = conn
        .prepare(
            "SELECT id,label,lower(trim(kind)),config_json FROM wallets \
             WHERE profile_id=? ORDER BY label ASC,id ASC",
        )
        .map_err(database_error)?;
    let rows = stmt
        .query_map([profile], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?, r.get(3)?))
        })
        .map_err(database_error)?
        .collect::<kassiber_store::rusqlite::Result<Vec<_>>>()
        .map_err(database_error)?;
    Ok(rows
        .into_iter()
        .filter(|(_, _, kind, _)| KINDS.contains(&kind.as_str()))
        .map(|(id, label, kind, config)| target(id, label, kind, config))
        .filter(|target| target.backend.is_some())
        .collect())
}

/// The provider's name, as the sync labels its wallet; empty for a kind
/// that is no exchange.
pub fn provider_name(kind: &str) -> &'static str {
    contract::registry::by_kind(kind).map_or("", |exchange| exchange.provider)
}

/// The provider's public API, as `wallets sync-<kind>` defaults to it;
/// empty for a kind that is no exchange.
pub fn default_api_url(kind: &str) -> &'static str {
    contract::registry::by_kind(kind).map_or("", |exchange| exchange.default_url)
}

/// Whether the exchange authenticates with the key alone (Bitpanda's key,
/// Coinos's read-only token): it takes no secret.
pub fn key_only(kind: &str) -> bool {
    contract::registry::by_kind(kind).is_some_and(|exchange| exchange.key_only)
}

/// The desktop must only offer keys that the same wallet can then sync.
pub fn check_api_source(conn: &Connection, kind: &str, wallet: &str) -> Result<(), AppError> {
    guard_api_wallet(conn, exchange(kind)?, wallet)
}

/// Attaches backend `backend` to an existing wallet of exchange `kind` that
/// has none yet, such as a CSV-imported Bitvavo wallet, keeping its file
/// source. The sync then imports into it and deduplicates against the file.
pub fn attach_backend(
    conn: &Connection,
    profile: &str,
    reference: &str,
    kind: &str,
    backend: &str,
) -> Result<crate::Wallet, AppError> {
    let wallet = resolve(conn, profile, reference)?;
    let (stored_kind, config): (String, Option<String>) = conn
        .query_row(
            "SELECT lower(trim(kind)),config_json FROM wallets WHERE id=?",
            [&wallet.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(database_error)?;
    if !KINDS.contains(&kind) || stored_kind != kind {
        return Err(AppError::new(
            "validation",
            format!(
                "Wallet '{}' is not a {} wallet",
                wallet.label,
                provider_name(kind)
            ),
        )
        .with_hint("Attach an exchange key only to a wallet of the same exchange."));
    }
    let existing = target(wallet.id.clone(), wallet.label.clone(), stored_kind, config);
    if let Some(attached) = existing.backend {
        return Err(AppError::new(
            "conflict",
            format!(
                "Wallet '{}' already syncs through backend '{attached}'",
                wallet.label
            ),
        ));
    }
    check_api_source(conn, kind, &wallet.id)?;
    lifecycle::execute(
        conn,
        lifecycle::Operation::Update {
            profile_id: profile.into(),
            wallet: wallet.id.clone(),
            label: None,
            account: None,
            config: json!({"backend": backend}),
            clear: vec![],
        },
    )?;
    resolve(conn, profile, &wallet.id)
}
