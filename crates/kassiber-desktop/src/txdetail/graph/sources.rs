//! Where the graph's data comes from and what each network path would contact, made explicit.
//!
//! An improvement over the web requested by the owner ("I don't know when it works and when it
//! does not"): the web shows "Look up on-chain" only when it could add something and says
//! nothing otherwise. Here every public-lookup and explorer path states why it is unavailable,
//! what it would contact before the user consents, and what it returned afterwards. Nothing here
//! starts traffic: the lookup still goes out only from the button (`approve_lookup`), explorer
//! links only open from a click, and every fact below comes from reads the panel already makes
//! (`ui.transactions.graph`, `ui.backends.settings.list`, `ui.network.offline`).
//!
//! Gating mirrors TransactionGraphLookup.ts (`hasPublicGraphLookupReference`,
//! `publicLookupCanAddToGraph`), lib/explorer.ts (configured explorer, public mainnet fallbacks,
//! the setup's and the user's fallback switches) and the daemon's lookup
//! (crates/journals/src/transaction_graph{,/public}.rs: local and cached references first, the
//! wallet's own backend, then the other configured backends of that chain and network).

use rune::{El, col, row, text};
use serde_json::Value;

use super::auto::AutoState;
use super::data::Payload;
use super::{Ctx, Entry, Shown, model};
use crate::app::App;
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::settings::model as sm;
use crate::ui::ic;

// ---- Strings ----------------------------------------------------------------------------------
// Backed by `transactions:graph.sources.*`.

fn map_source_key(key: &str) -> String {
    match key {
        "short.explorer" => "transactions:graph.sources.short.explorerHost".to_owned(),
        "short.explorer.none" => "transactions:graph.sources.short.explorerNone".to_owned(),
        "short.explorer.hidden" => "transactions:graph.sources.short.explorerHidden".to_owned(),
        other => format!("transactions:graph.sources.{other}"),
    }
}

fn s(key: &str) -> String {
    t(&map_source_key(key))
}

fn sr(key: &str, args: &[(&str, &str)]) -> String {
    tr(&map_source_key(key), args)
}

fn sc(key: &str, count: usize, args: &[(&str, &str)]) -> String {
    tc(&map_source_key(key), count, args)
}

/// Every string of this module in both languages (for the completeness test).
#[cfg(test)]
const KEYS: &[&str] = &[
    "title",
    "row.data",
    "row.lookup",
    "row.explorer",
    "row.inputs",
    "row.fee",
    "row.confirm",
    "row.exposure",
    "data.book",
    "data.bookRefs",
    "data.cache",
    "data.public",
    "data.none",
    "data.loading",
    "data.error",
    "short.data.book",
    "short.data.bookRefs",
    "short.data.cache",
    "short.data.public",
    "short.data.none",
    "short.data.loading",
    "lookup.notOnChain",
    "lookup.noTxid",
    "lookup.loading",
    "lookup.notNeeded",
    "lookup.unsupported",
    "lookup.liquidLocal",
    "lookup.offer",
    "lookup.addsGraph",
    "lookup.addsInputs_one",
    "lookup.addsInputs_other",
    "lookup.sendsTo",
    "lookup.asks",
    "lookup.asksMore_one",
    "lookup.asksMore_other",
    "lookup.footnote",
    "lookup.contactsNone",
    "lookup.offline",
    "lookup.running",
    "lookup.doneGraph",
    "lookup.doneInputs_one",
    "lookup.doneInputs_other",
    "lookup.doneNothing",
    "lookup.failed",
    "lookup.refusedOffline",
    "short.lookup.notNeeded",
    "short.lookup.available",
    "short.lookup.offline",
    "short.lookup.running",
    "short.lookup.done",
    "short.lookup.failed",
    "short.lookup.unavailable",
    "short.lookup.notOffered",
    "target.wallet",
    "target.default",
    "explorer.configured",
    "explorer.public",
    "explorer.userOff",
    "explorer.setupOff",
    "explorer.notMainnet",
    "explorer.hidden",
    "explorer.notOnChain",
    "short.explorer",
    "short.explorer.none",
    "short.explorer.hidden",
    "inputs.known",
    "inputs.confidential",
    "inputs.none",
    "fee.known",
    "fee.missing",
    "fee.none",
    "confirm.block",
    "confirm.noHeight",
    "confirm.pending",
    "exposure.local",
    "exposure.none",
    "lookup.filling",
    "lookup.filled",
    "lookup.walletOffline",
    "lookup.walletFailed",
    "quiet.loading",
    "quiet.offline",
    "quiet.failed",
    "data.wallet",
    "short.data.wallet",
];

// ---- Explorer links (lib/explorer.ts) ----------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Explorer {
    pub label: String,
    pub url: String,
    pub configured: bool,
}

/// Why a reference gets no explorer link.
#[derive(Clone, Debug, PartialEq)]
pub enum NoExplorer {
    NotOnChain,
    NoReference,
    /// The user turned public explorer links off (Settings → Privacy).
    UserOff,
    /// The setup derives no public fallbacks (manual bootstrap or a regtest default).
    SetupOff,
    /// Public fallbacks serve mainnet only.
    NotMainnet(String),
    BadUrl,
}

/// `ExplorerSettings`, derived as SettingsModel.ts `deriveExplorerSettings` does from the
/// backend list the shell reads on mount, plus the user's `publicFallbacksAllowed`.
struct Settings {
    bitcoin: String,
    liquid: String,
    setup_allows: bool,
    user_allows: bool,
}

fn settings(app: &App) -> Settings {
    let list = app.read("ui.backends.settings.list");
    let backends = sm::backends(list, None);
    let base = |net_kind: sm::Net| {
        backends
            .iter()
            .filter(|b| b.net_kind == net_kind)
            .find_map(sm::explorer_base)
            .unwrap_or_default()
    };
    Settings {
        bitcoin: base(sm::Net::Btc),
        liquid: base(sm::Net::Liquid),
        setup_allows: sm::public_fallbacks(&backends, sm::bootstrap_mode(list)),
        user_allows: app.settings.prefs.explorer_fallbacks_allowed,
    }
}

const PUBLIC_BITCOIN: (&str, &str) = (
    "mempool.bitcoin-austria.at",
    "https://mempool.bitcoin-austria.at",
);
const PUBLIC_LIQUID: (&str, &str) = ("Liquid Network", "https://liquid.network");

fn is_mainnet(network: &str, name: &str) -> bool {
    let n = name.trim().to_lowercase();
    match network {
        "liquid" => ["", "main", "mainnet", "liquid", "liquidv1"].contains(&n.as_str()),
        _ => ["", "main", "mainnet", "bitcoin"].contains(&n.as_str()),
    }
}

fn encode(v: &str) -> String {
    v.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// `explorerUrl`: `{txid}` / `{address}` placeholders, else `<base>/<segment>/<value>`; http(s) only.
fn explorer_url(base: &str, segment: &str, value: &str) -> Option<String> {
    let enc = encode(value);
    let placeholder = if segment == "tx" {
        "{txid}"
    } else {
        "{address}"
    };
    let url = if base.contains(placeholder) {
        base.replace(placeholder, &enc)
    } else {
        let mut b = base.trim().trim_end_matches('/').to_owned();
        if b.to_lowercase().ends_with("/api") {
            b.truncate(b.len() - 4);
        }
        format!("{b}/{segment}/{enc}")
    };
    let lower = url.to_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://")).then_some(url)
}

/// `targetForExplorerValue`: the explorer link for a transaction or address, or why there is none.
pub fn explorer(
    app: &App,
    network: &str,
    network_name: &str,
    segment: &str,
    value: &str,
) -> Result<Explorer, NoExplorer> {
    let value = value.trim();
    if value.is_empty() {
        return Err(NoExplorer::NoReference);
    }
    let st = settings(app);
    let configured = if network == "liquid" {
        st.liquid.trim()
    } else {
        st.bitcoin.trim()
    }
    .to_owned();
    if configured.is_empty() {
        if !st.user_allows {
            return Err(NoExplorer::UserOff);
        }
        if !st.setup_allows {
            return Err(NoExplorer::SetupOff);
        }
        if !is_mainnet(network, network_name) {
            return Err(NoExplorer::NotMainnet(network_name.trim().to_owned()));
        }
    }
    let (label, base) = if network == "liquid" {
        PUBLIC_LIQUID
    } else {
        PUBLIC_BITCOIN
    };
    let url = explorer_url(
        if configured.is_empty() {
            base
        } else {
            &configured
        },
        segment,
        value,
    )
    .ok_or(NoExplorer::BadUrl)?;
    let label = if configured.is_empty() {
        label.to_owned()
    } else {
        sm::host_label(&url)
    };
    Ok(Explorer {
        label,
        url,
        configured: !configured.is_empty(),
    })
}

/// `explorerForTransaction` on a transaction row.
pub fn explorer_for_record(app: &App, r: &Value) -> Result<Explorer, NoExplorer> {
    let chain = r["chain"].as_str().unwrap_or("").trim().to_lowercase();
    let method = r["paymentMethod"].as_str().unwrap_or("");
    let network = if chain == "liquid" || (chain.is_empty() && method == "Liquid") {
        "liquid"
    } else if chain == "bitcoin" || (chain.is_empty() && method == "On-chain") {
        "bitcoin"
    } else {
        return Err(NoExplorer::NotOnChain);
    };
    explorer(
        app,
        network,
        r["network"].as_str().unwrap_or(""),
        "tx",
        r["explorerId"].as_str().unwrap_or(""),
    )
}

/// `explorerTargetForGraphNode`: a peg-out's destination resolves against Bitcoin.
pub fn explorer_for_node(app: &App, g: &Payload, n: &super::data::Node) -> Option<Explorer> {
    let peg_out = n.role.as_deref() == Some("peg_out");
    let network = if peg_out || !g.is_liquid() {
        "bitcoin"
    } else {
        "liquid"
    };
    let chain_network = g
        .transaction
        .as_ref()
        .and_then(|t| t.network.clone())
        .unwrap_or_default()
        .to_lowercase();
    let chain_network = if peg_out {
        match chain_network.as_str() {
            "" | "liquidv1" => "main".to_owned(),
            "elementsregtest" => "regtest".into(),
            _ => "test".into(),
        }
    } else {
        chain_network
    };
    let (segment, value) = match &n.address {
        Some(a) if !a.is_empty() => ("address", a.clone()),
        _ => (
            "tx",
            n.txid.clone().or_else(|| {
                n.outpoint
                    .as_ref()
                    .and_then(|o| o.split(':').next().map(str::to_owned))
            })?,
        ),
    };
    explorer(app, network, &chain_network, segment, &value).ok()
}

// ---- The on-chain lookup -----------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Lookup {
    NotOnChain,
    NoTxid,
    Loading,
    NotNeeded,
    Unsupported,
    LiquidLocal,
    /// The button is offered; `adds` says what it could add.
    Offer {
        adds: String,
    },
    /// It could add something, but offline mode switches it off.
    Offline {
        adds: String,
    },
    Running,
    Done(String),
    Failed(String),
    /// The automatic lookup from the wallet's own backend (`super::auto`): no notice, no button.
    Filling,
    Filled,
    WalletOffline,
    WalletFailed(String),
}

impl Lookup {
    fn short(&self) -> String {
        match self {
            Lookup::NotOnChain | Lookup::NoTxid => s("short.lookup.unavailable"),
            Lookup::Loading => s("short.data.loading"),
            Lookup::NotNeeded => s("short.lookup.notNeeded"),
            Lookup::Unsupported | Lookup::LiquidLocal => s("short.lookup.notOffered"),
            Lookup::Offer { .. } => s("short.lookup.available"),
            Lookup::Offline { .. } => s("short.lookup.offline"),
            Lookup::Running => s("short.lookup.running"),
            Lookup::Done(_) | Lookup::Filled => s("short.lookup.done"),
            Lookup::Failed(_) | Lookup::WalletFailed(_) => s("short.lookup.failed"),
            Lookup::Filling => s("short.lookup.running"),
            Lookup::WalletOffline => s("short.lookup.offline"),
        }
    }
}

/// Offline mode (the title bar's switch) or `KASSIBER_NO_EGRESS`: the daemon refuses every
/// lookup, so the button is disabled.
pub fn offline(app: &App) -> bool {
    app.read("ui.network.offline")
        .is_some_and(|v| v["offline"] == true || v["environment_blocked"] == true)
}

/// `graphLookupChain`: the chain a lookup for this row would ask (None for Lightning, exchange
/// and manual rows).
fn lookup_chain(r: &Value) -> Option<&'static str> {
    match r["chain"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_lowercase()
        .as_str()
    {
        "bitcoin" => Some("bitcoin"),
        "liquid" => Some("liquid"),
        _ => match r["paymentMethod"].as_str() {
            Some("On-chain") => Some("bitcoin"),
            Some("Liquid") => Some("liquid"),
            _ => None,
        },
    }
}

fn adds(p: &Payload) -> String {
    if p.support_level == "graphless" {
        s("lookup.addsGraph").to_owned()
    } else {
        sc("lookup.addsInputs", p.missing_inputs(), &[])
    }
}

/// The text for a lookup warning code: the web's own copy where it has one.
fn warning_text(code: &str, message: &str) -> String {
    let key = format!("transactions:graph.warnings.{code}");
    if crate::i18n::has(&key) {
        t(&key)
    } else {
        message.to_owned()
    }
}

/// Codes the daemon returns when a lookup (or its scope check) stopped.
fn stop_warning(p: &Payload) -> Option<String> {
    p.warnings
        .iter()
        .find(|w| {
            w.code.contains("reference_lookup_")
                || matches!(
                    w.code.as_str(),
                    "invalid_reference_scope"
                        | "book_network_mismatch"
                        | "local_reference_conflict"
                        | "graph_lookup_failed"
                        | "graph_lookup_warning"
                )
        })
        .map(|w| warning_text(&w.code, &w.message))
}

/// The lookup's state for the row and the graph shown.
pub fn lookup(app: &App, record: &Value, sh: &Shown) -> Lookup {
    if lookup_chain(record).is_none() {
        return Lookup::NotOnChain;
    }
    if !model::has_lookup_reference(record) {
        return Lookup::NoTxid;
    }
    let local = match &sh.local {
        Some(Entry::Ready(p)) => Some(p.clone()),
        _ => None,
    };
    match &sh.public {
        Some(Entry::Loading) => return Lookup::Running,
        Some(Entry::Failed(e)) => {
            let reason =
                if e.contains("network_egress_disabled") || e.to_lowercase().contains("offline") {
                    s("lookup.refusedOffline").to_owned()
                } else {
                    e.trim_end_matches('.').to_owned() + "."
                };
            return Lookup::Failed(sr("lookup.failed", &[("reason", &reason)]));
        }
        Some(Entry::Ready(p)) => {
            if let Some(reason) = stop_warning(p) {
                return Lookup::Failed(sr("lookup.failed", &[("reason", &reason)]));
            }
            let before = local.as_deref();
            let drawn_before = before.is_some_and(|b| b.drawable());
            if !drawn_before && p.drawable() {
                return Lookup::Done(sr(
                    "lookup.doneGraph",
                    &[
                        ("inputs", &p.inputs.len().to_string()),
                        ("outputs", &p.outputs.len().to_string()),
                    ],
                ));
            }
            let added = before
                .map(|b| b.missing_inputs())
                .unwrap_or(0)
                .saturating_sub(p.missing_inputs());
            return Lookup::Done(if added > 0 {
                sc("lookup.doneInputs", added, &[])
            } else {
                s("lookup.doneNothing").to_owned()
            });
        }
        None => {}
    }
    match sh.auto {
        AutoState::Running => return Lookup::Filling,
        AutoState::Filled => return Lookup::Filled,
        AutoState::Offline => return Lookup::WalletOffline,
        AutoState::Unreachable => {
            let reason = match sh.entry_auto_payload() {
                Some(p) => stop_warning(&p).unwrap_or_default(),
                None => String::new(),
            };
            return Lookup::WalletFailed(sr("lookup.walletFailed", &[("reason", reason.trim())]));
        }
        AutoState::NotAsked | AutoState::Unavailable => {}
    }
    let Some(p) = sh.entry.as_ref().and_then(|e| match e {
        Entry::Ready(p) => Some(p.clone()),
        _ => None,
    }) else {
        return Lookup::Loading;
    };
    if model::lookup_can_add(&p) {
        let a = adds(&p);
        return if offline(app) {
            Lookup::Offline { adds: a }
        } else {
            Lookup::Offer { adds: a }
        };
    }
    if p.is_liquid() {
        Lookup::LiquidLocal
    } else if p.support_level == "unsupported" {
        Lookup::Unsupported
    } else {
        Lookup::NotNeeded
    }
}

/// `chain`/`network` normalised as the daemon compares them (`normalize_network`).
fn norm_network(chain: &str, network: &str) -> String {
    let n = network.trim().to_lowercase();
    match chain {
        "liquid" => match n.as_str() {
            "" | "liquid" | "liquidv1" | "main" | "mainnet" => "liquidv1".into(),
            _ => n,
        },
        _ => match n.as_str() {
            "" | "main" | "mainnet" | "bitcoin" => "main".into(),
            "test" | "testnet" | "testnet3" => "testnet".into(),
            _ => n,
        },
    }
}

/// What a lookup would contact, in the daemon's order: the wallet's own backend, the default,
/// then every other configured backend of the row's chain and network (explorer APIs before
/// Electrum before Bitcoin Core). Lightning nodes and rate providers never take part.
pub fn targets(app: &App, record: &Value, p: Option<&Payload>) -> Vec<(String, String)> {
    let Some(chain) = lookup_chain(record) else {
        return vec![];
    };
    let network = norm_network(chain, record["network"].as_str().unwrap_or(""));
    let list = app.read("ui.backends.settings.list");
    let rows: Vec<&Value> = list
        .and_then(|v| v["backends"].as_array())
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let wallet = p
        .and_then(|p| p.transaction.as_ref())
        .and_then(|t| t.wallet.label.clone())
        .or_else(|| record["account"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let scope = p
        .map(|p| {
            format!(
                "{}/{}/",
                p.context.workspace.as_deref().unwrap_or(""),
                p.context.profile.as_deref().unwrap_or("")
            )
        })
        .unwrap_or_default();
    let mut found: Vec<(u8, (String, String))> = vec![];
    for b in rows {
        let kind = b["kind"].as_str().unwrap_or("").to_lowercase();
        let rank = match kind.as_str() {
            "esplora" | "mempool" | "liquid-esplora" => 2,
            "electrum" => 3,
            "bitcoinrpc" if chain == "bitcoin" => 4,
            _ => continue,
        };
        let b_chain = b["chain"].as_str().unwrap_or("bitcoin").to_lowercase();
        if b_chain != chain || norm_network(chain, b["network"].as_str().unwrap_or("")) != network {
            continue;
        }
        let own = !wallet.is_empty()
            && b["wallet_refs"].as_array().is_some_and(|refs| {
                refs.iter().filter_map(Value::as_str).any(|r| {
                    r.ends_with(&format!("/{wallet}"))
                        && (scope.len() <= 2 || r.starts_with(&scope))
                })
            });
        let default = b["is_default"].as_bool() == Some(true);
        // Shipped presets take part only once chosen (`user_provided`): the wallet's or the default.
        let preset = ["mempool", "fulcrum", "liquid", "liquid-blockstream"]
            .contains(&b["name"].as_str().unwrap_or("").to_lowercase().as_str());
        if preset && !own && !default {
            continue;
        }
        let name = b["display_name"]
            .as_str()
            .filter(|n| !n.trim().is_empty())
            .or(b["name"].as_str())
            .unwrap_or("backend");
        let url = b["url"].as_str().unwrap_or("");
        let protocol = match kind.as_str() {
            "esplora" | "mempool" | "liquid-esplora" => "Explorer API",
            "electrum" => "Electrum / Fulcrum",
            _ => "Bitcoin Core RPC",
        };
        let mut facts = vec![sm::host_label(url), protocol.to_owned()];
        if own {
            facts.push(s("target.wallet").to_owned());
        } else if default {
            facts.push(s("target.default").to_owned());
        }
        found.push((
            if own {
                0
            } else if default {
                1
            } else {
                rank
            },
            (name.to_owned(), facts.join(" · ")),
        ));
    }
    found.sort_by_key(|(r, _)| *r);
    found.into_iter().map(|(_, s)| s).collect()
}

fn short_txid(record: &Value) -> String {
    model::short(record["explorerId"].as_str().unwrap_or(""))
}

/// The txid as the notice names it: "Hidden" in privacy mode.
fn txid_shown(c: &Ctx, record: &Value) -> String {
    if c.hide {
        t("transactions:graph.hidden")
    } else {
        short_txid(record)
    }
}

fn chain_label(record: &Value) -> &'static str {
    if lookup_chain(record) == Some("liquid") {
        "Liquid"
    } else {
        "Bitcoin"
    }
}

/// The state as one sentence (the summary of the structured body below).
fn headline(l: &Lookup) -> String {
    match l {
        Lookup::NotOnChain => s("lookup.notOnChain"),
        Lookup::NoTxid => s("lookup.noTxid"),
        Lookup::Loading => s("lookup.loading"),
        Lookup::NotNeeded => s("lookup.notNeeded"),
        Lookup::Unsupported => s("lookup.unsupported"),
        Lookup::LiquidLocal => s("lookup.liquidLocal"),
        Lookup::Offer { adds } | Lookup::Offline { adds } => sr("lookup.offer", &[("adds", adds)]),
        Lookup::Running => s("lookup.running"),
        Lookup::Done(m) | Lookup::Failed(m) | Lookup::WalletFailed(m) => m.clone(),
        Lookup::Filling => s("lookup.filling"),
        Lookup::Filled => s("lookup.filled"),
        Lookup::WalletOffline => s("lookup.walletOffline"),
    }
}

/// The lookup's state: the headline, then before consent what goes where (or why it is off).
fn body(c: &Ctx, record: &Value, p: Option<&Payload>, l: &Lookup) -> El {
    let tk = c.tk;
    let mut out = col().w_full().min_w(0.0).gap(tk.r(0.375)).child(
        text(headline(l))
            .font(tk.txs(400.0))
            .color(tk.fg)
            .wrap_anywhere(),
    );
    let muted = |s: String| {
        text(s)
            .font(tk.txs(400.0))
            .color(tk.muted_fg)
            .wrap_anywhere()
    };
    match l {
        Lookup::Offer { .. } => {
            let list = targets(c.app, record, p);
            let button = t("transactions:graph.lookupOnChain");
            if list.is_empty() {
                return out.child(muted(sr(
                    "lookup.contactsNone",
                    &[
                        ("chain", chain_label(record)),
                        ("network", record["network"].as_str().unwrap_or("main")),
                        ("button", &button),
                    ],
                )));
            }
            out = out.child(muted(sr(
                "lookup.sendsTo",
                &[("button", &button), ("txid", &txid_shown(c, record))],
            )));
            let mut items = col()
                .key("graph-lookup-targets")
                .w_full()
                .gap(2.0)
                .role("list");
            for (i, (name, facts)) in list.into_iter().enumerate() {
                let label = format!("{name} · {facts}");
                items = items.child(
                    row()
                        .w_full()
                        .gap(tk.r(0.375))
                        .items_start()
                        .role("listitem")
                        .label(label.clone())
                        .child(
                            text(format!("{}.", i + 1))
                                .font(tk.txs(500.0).features("'tnum' 1"))
                                .color(tk.muted_fg)
                                .w(tk.r(1.0))
                                .shrink(),
                        )
                        .child(
                            row()
                                .grow(1.0)
                                .min_w(0.0)
                                .flex_wrap()
                                .gap(tk.r(0.375))
                                .child(
                                    text(name)
                                        .font(tk.txs(500.0))
                                        .color(tk.fg)
                                        .wrap_anywhere()
                                        .shrink(),
                                )
                                .child(
                                    text(facts)
                                        .font(tk.txs(400.0))
                                        .color(tk.muted_fg)
                                        .wrap_anywhere()
                                        .shrink(),
                                ),
                        ),
                );
            }
            out.child(items).child(muted(s("lookup.footnote")))
        }
        Lookup::Offline { .. } => out.child(muted(sr(
            "lookup.offline",
            &[("online", &t("chrome:network.offlineMode.label"))],
        ))),
        _ => out,
    }
}

/// The notice's short form: the state, and before consent the first server asked (the sources
/// panel has the whole list).
fn brief(c: &Ctx, record: &Value, p: Option<&Payload>, l: &Lookup) -> El {
    let tk = c.tk;
    let line = |s: String, color| text(s).font(tk.txs(400.0)).color(color).wrap_anywhere();
    let button = t("transactions:graph.lookupOnChain");
    let out = col().w_full().min_w(0.0).gap(2.0);
    match l {
        Lookup::Offer { .. } => {
            let list = targets(c.app, record, p);
            let second = match list.split_first() {
                None => sr(
                    "lookup.contactsNone",
                    &[
                        ("chain", chain_label(record)),
                        ("network", record["network"].as_str().unwrap_or("main")),
                        ("button", &button),
                    ],
                ),
                Some(((name, facts), rest)) => {
                    let host = facts.split(" · ").next().unwrap_or("");
                    let first = if host.is_empty() {
                        name.clone()
                    } else {
                        format!("{name} ({host})")
                    };
                    let more = if rest.is_empty() {
                        String::new()
                    } else {
                        sc("lookup.asksMore", rest.len(), &[])
                    };
                    sr(
                        "lookup.asks",
                        &[
                            ("button", &button),
                            ("txid", &txid_shown(c, record)),
                            ("first", &first),
                            ("rest", &more),
                        ],
                    )
                }
            };
            out.child(line(headline(l), tk.fg))
                .child(line(second, tk.muted_fg))
        }
        Lookup::Offline { .. } => out.child(line(
            sr(
                "lookup.offline",
                &[("online", &t("chrome:network.offlineMode.label"))],
            ),
            tk.fg,
        )),
        _ => out.child(line(headline(l), tk.fg)),
    }
}

/// Why "Look up on-chain" is disabled: offline mode, and where to turn it off.
pub fn offline_help() -> String {
    sr(
        "lookup.offline",
        &[("online", &t("chrome:network.offlineMode.label"))],
    )
}

// ---- Rendering -------------------------------------------------------------------------------

/// The lookup notice under the graph's header, for the states that need the user's attention
/// before or after they press "Look up on-chain".
pub fn notice(c: &Ctx, record: &Value, sh: &Shown, l: &Lookup) -> Option<El> {
    let tk = c.tk;
    let p = match &sh.local {
        Some(Entry::Ready(p)) => Some(p.clone()),
        _ => None,
    };
    let (glyph, tone): (&'static rune::Icon, rune::Color) = match l {
        Lookup::Offer { .. } => (&I::GLOBE, tk.muted_fg),
        // Offline: said on the disabled button's hover (`offline_help`), not in a box.
        Lookup::Running => (&I::GLOBE, tk.muted_fg),
        Lookup::Done(_) => (&I::CIRCLE_CHECK, tk.good.solid),
        Lookup::Failed(_) => (&I::TRIANGLE_ALERT, tk.warn.solid),
        _ => return None,
    };
    let icon = if matches!(l, Lookup::Running) {
        crate::ui::loading(tk.r(0.875), tone)
    } else {
        ic(glyph, tk.r(0.875), tone)
    };
    Some(
        row()
            .key("graph-lookup-notice")
            .w_full()
            .gap(tk.r(0.5))
            .px(tk.r(0.75))
            .py(tk.r(0.5))
            .radius(tk.r(0.375))
            .border(1.0, tk.border)
            .fill(tk.muted.alpha(0.35))
            .role("status")
            .busy(matches!(l, Lookup::Running))
            .child(row().mt(tk.r(0.125)).child(icon))
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(brief(c, record, p.as_deref(), l)),
            ),
    )
}

/// The wallet-backend lookup's one quiet line under the graph's header: a subtle loading state,
/// and only when the amounts could not be loaded, why. Nothing when it filled them in.
pub fn quiet(c: &Ctx, l: &Lookup) -> Option<El> {
    let tk = c.tk;
    let (key, busy) = match l {
        Lookup::Filling => ("quiet.loading", true),
        Lookup::WalletOffline => ("quiet.offline", false),
        Lookup::WalletFailed(_) => ("quiet.failed", false),
        _ => return None,
    };
    let mut line = row()
        .key("graph-auto-lookup")
        .w_full()
        .gap(tk.r(0.375))
        .center_y()
        .role("status")
        .busy(busy)
        .label(s(key));
    if busy {
        line = line.child(crate::ui::loading(tk.r(0.75), tk.muted_fg));
    }
    Some(
        line.child(
            text(s(key))
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .wrap()
                .shrink(),
        ),
    )
}

/// Where the shown graph's references came from.
fn data_source(sh: &Shown) -> (&'static str, String) {
    match &sh.entry {
        None | Some(Entry::Loading) => ("loading", s("data.loading")),
        Some(Entry::Failed(e)) => ("none", sr("data.error", &[("error", e)])),
        Some(Entry::Ready(p)) => {
            let from_public = matches!(&sh.public, Some(Entry::Ready(q)) if std::rc::Rc::ptr_eq(p, q))
                && stop_warning(p).is_none();
            let code = if from_public {
                "public"
            } else if sh.auto == AutoState::Filled {
                "wallet"
            } else if p.has_warning("cached_reference_graph") {
                "cache"
            } else if p.has_warning("local_transaction_reference") {
                "bookRefs"
            } else if p.support_level == "graphless" {
                "none"
            } else {
                "book"
            };
            (code, s(&format!("data.{code}")))
        }
    }
}

fn explorer_line(app: &App, record: &Value, hide: bool) -> (String, String) {
    if hide {
        return (s("short.explorer.hidden"), s("explorer.hidden"));
    }
    match explorer_for_record(app, record) {
        Ok(e) if e.configured => (
            sr("short.explorer", &[("host", &e.label)]),
            sr("explorer.configured", &[("host", &e.label)]),
        ),
        Ok(e) => (
            sr("short.explorer", &[("host", &e.label)]),
            sr("explorer.public", &[("host", &e.label)]),
        ),
        Err(why) => (
            s("short.explorer.none"),
            match why {
                NoExplorer::NotOnChain | NoExplorer::NoReference => s("explorer.notOnChain"),
                NoExplorer::UserOff => s("explorer.userOff"),
                NoExplorer::SetupOff | NoExplorer::BadUrl => s("explorer.setupOff"),
                NoExplorer::NotMainnet(n) => sr("explorer.notMainnet", &[("network", &n)]),
            },
        ),
    }
}

fn line(c: &Ctx, key: &str, label: &str, value: String) -> El {
    let v = text(value)
        .font(c.tk.txs(400.0))
        .color(c.tk.fg)
        .wrap_anywhere()
        .grow(1.0)
        .min_w(0.0);
    line_el(c, key, label, v)
}

fn line_el(c: &Ctx, key: &str, label: &str, value: El) -> El {
    let tk = c.tk;
    // Label above value below 34 rem of panel, side by side above (the facts grid's rhythm).
    row()
        .key(format!("graph-src-{key}"))
        .w_full()
        .flex_wrap()
        .gaps(tk.r(0.75), 2.0)
        .px(tk.r(0.75))
        .py(tk.r(0.5))
        .border_sides([1.0, 0.0, 0.0, 0.0], tk.border)
        .child(
            text(label.to_owned())
                .font(tk.txs(500.0))
                .color(tk.muted_fg)
                .wrap()
                .w(tk.r(8.5))
                .shrink(),
        )
        .child(row().grow(1.0).min_w(tk.r(14.0)).child(value))
}

/// "Network & data sources": a folded inset with one summary line, listing every path.
pub fn panel(c: &Ctx, record: &Value, sh: &Shown, l: &Lookup) -> El {
    let tk = c.tk;
    let app = c.app;
    let p = match &sh.entry {
        Some(Entry::Ready(p)) => Some(p.clone()),
        _ => None,
    };
    let local = match &sh.local {
        Some(Entry::Ready(p)) => Some(p.clone()),
        _ => None,
    };
    let (code, data) = data_source(sh);
    let (explorer_short, explorer_long) = explorer_line(app, record, c.hide);
    let summary = [
        s(&format!("short.data.{code}")).to_owned(),
        l.short().to_owned(),
        explorer_short,
    ]
    .join(" · ");
    let open = app.graph.sources_open;
    let head = row()
        .key("graph-src-toggle")
        .w_full()
        .gap(tk.r(0.5))
        .px(tk.r(0.75))
        .py(tk.r(0.5))
        .center_y()
        .role("button")
        .expanded(open)
        .label(s("title"))
        .focusable(true)
        .on_press(|a: &mut App| a.graph.sources_open = !a.graph.sources_open)
        .child(ic(
            if open {
                &I::CHEVRON_DOWN
            } else {
                &I::CHEVRON_RIGHT
            },
            tk.r(0.875),
            tk.muted_fg,
        ))
        .child(text(s("title")).font(tk.txs(500.0)).color(tk.fg).shrink())
        .child(
            text(summary.clone())
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .help_when_truncated(summary),
        );
    let mut out = col()
        .key("graph-src")
        .w_full()
        .radius(tk.r(0.5))
        .border(1.0, tk.border)
        .fill(tk.muted.alpha(0.2))
        .clip_rounded(tk.r(0.5))
        .child(head);
    if !open {
        return out;
    }
    let tx = p.as_ref().and_then(|p| p.transaction.clone());
    let inputs = match &p {
        Some(p) if p.is_liquid() && p.inputs.iter().any(|n| n.state() == "confidential") => {
            s("inputs.confidential")
        }
        Some(p) if !p.inputs.is_empty() => {
            let known = p.inputs.iter().filter(|n| n.state() != "missing").count();
            sr(
                "inputs.known",
                &[
                    ("known", &known.to_string()),
                    ("count", &p.inputs.len().to_string()),
                ],
            )
        }
        _ => s("inputs.none"),
    };
    let fee = match (&p, &tx) {
        _ if c.hide => t("transactions:graph.hidden"),
        (Some(p), Some(tx)) if tx.fee_rate_sat_vb.is_some() || tx.vsize.is_some() => {
            let mut facts = vec![];
            if let Some(r) = tx.fee_rate_sat_vb {
                facts.push(format!("{r} sat/vB"));
            }
            if let Some(v) = tx.vsize {
                facts.push(format!("{} vB", v as i64));
            }
            if let Some(f) = p
                .fee
                .as_ref()
                .and_then(|f| f.value_btc.or(f.value_sats.map(|s| s / 1e8)))
            {
                facts.insert(0, crate::txdetail::draft::btc_amount(f));
            }
            sr("fee.known", &[("facts", &facts.join(" · "))])
        }
        (Some(p), _) if p.missing_inputs() > 0 => s("fee.missing"),
        _ => s("fee.none"),
    };
    let confirm = match (
        tx.as_ref().and_then(|t| t.block_height),
        record["conf"].as_f64(),
    ) {
        (Some(h), _) => sr("confirm.block", &[("height", &format!("{}", h as i64))]),
        (None, Some(c)) if c > 0.0 => s("confirm.noHeight"),
        _ if tx.as_ref().is_some_and(|t| t.confirmed_at.is_some()) => s("confirm.noHeight"),
        _ => s("confirm.pending"),
    };
    let investigate = tx.as_ref().is_some_and(|t| {
        t.chain.is_some()
            && t.network.is_some()
            && [&t.txid, &t.external_id]
                .into_iter()
                .flatten()
                .any(|v| v.len() == 64)
    });
    let exposure = if investigate {
        sr(
            "exposure.local",
            &[("label", &t("privacyMirror:investigateTransaction"))],
        )
    } else {
        s("exposure.none")
    };
    let on_chain = lookup_chain(record).is_some();
    out = out
        .child(line(c, "data", &s("row.data"), data))
        .child(line_el(
            c,
            "lookup",
            &s("row.lookup"),
            body(c, record, local.as_deref().or(p.as_deref()), l),
        ))
        .child(line(c, "explorer", &s("row.explorer"), explorer_long));
    if on_chain {
        out = out
            .child(line(c, "inputs", &s("row.inputs"), inputs))
            .child(line(c, "fee", &s("row.fee"), fee))
            .child(line(c, "confirm", &s("row.confirm"), confirm));
    }
    out.child(line(c, "exposure", &s("row.exposure"), exposure))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;

    #[test]
    fn every_string_has_both_languages() {
        crate::i18n::set_lang(Lang::En);
        let en: Vec<_> = KEYS.iter().map(|k| s(k)).collect();
        crate::i18n::set_lang(Lang::De);
        let de: Vec<_> = KEYS.iter().map(|k| s(k)).collect();
        crate::i18n::set_lang(Lang::En);
        for (i, k) in KEYS.iter().enumerate() {
            assert!(!en[i].is_empty() && !de[i].is_empty(), "{k}");
            // Identical only where German uses the same word ("Explorer: {{host}}").
            if *k != "short.explorer" {
                assert_ne!(en[i], de[i], "{k} is not translated");
            }
        }
    }

    #[test]
    fn explorer_urls_follow_the_web() {
        assert_eq!(
            explorer_url("https://ex.example/api/", "tx", "ab"),
            Some("https://ex.example/tx/ab".into())
        );
        assert_eq!(
            explorer_url("https://ex.example/t/{txid}", "tx", "ab"),
            Some("https://ex.example/t/ab".into())
        );
        assert_eq!(explorer_url("ftp://ex.example", "tx", "ab"), None);
        assert!(
            is_mainnet("bitcoin", "main")
                && !is_mainnet("bitcoin", "regtest")
                && is_mainnet("liquid", "liquidv1")
        );
    }

    #[test]
    fn networks_normalise_like_the_daemon() {
        assert_eq!(norm_network("bitcoin", ""), "main");
        assert_eq!(norm_network("bitcoin", "regtest"), "regtest");
        assert_eq!(norm_network("liquid", "liquid"), "liquidv1");
    }
}
