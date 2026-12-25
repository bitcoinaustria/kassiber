//! Where the graph's data comes from and what each network path would contact, made explicit.
//!
//! The expanded technical details show the destinations and data involved when a
//! lookup is offered. A completed local graph needs only its technical facts.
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

fn s(key: &str) -> String {
    t(&format!("transactions:graph.sources.{key}"))
}

fn sr(key: &str, args: &[(&str, &str)]) -> String {
    tr(&format!("transactions:graph.sources.{key}"), args)
}

fn sc(key: &str, count: usize, args: &[(&str, &str)]) -> String {
    tc(&format!("transactions:graph.sources.{key}"), count, args)
}

// ---- Explorer links (lib/explorer.ts) ----------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Explorer {
    pub label: String,
    pub url: String,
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
    Ok(Explorer { label, url })
}

/// `explorerForTransaction` on a transaction row.
pub fn explorer_for_record(app: &App, r: &Value) -> Result<Explorer, NoExplorer> {
    let chain = r["chain"].as_str().unwrap_or("").trim().to_lowercase();
    let method = r["paymentMethod"].as_str().unwrap_or("");
    if crate::txdetail::off_chain(r) {
        return Err(NoExplorer::NotOnChain);
    }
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

/// Offline mode (the title bar's switch) or `KASSIBER_NO_EGRESS`: the daemon refuses every
/// lookup, so the button is disabled.
pub fn offline(app: &App) -> bool {
    app.read("ui.network.offline")
        .is_some_and(|v| v["offline"] == true || v["environment_blocked"] == true)
}

/// `graphLookupChain`: the chain a lookup for this row would ask (None for Lightning, exchange
/// and manual rows).
fn lookup_chain(r: &Value) -> Option<&'static str> {
    if crate::txdetail::off_chain(r) {
        return None;
    }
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
                // The request itself failed.
                None => match record["id"]
                    .as_str()
                    .and_then(|id| app.graph.entry_auto(id))
                {
                    Some(Entry::Failed(error)) => error.clone(),
                    _ => String::new(),
                },
            };
            return Lookup::WalletFailed(sr("lookup.walletFailed", &[("reason", reason.trim())]));
        }
        AutoState::NotAsked | AutoState::NoServer | AutoState::Unavailable => {}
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

/// Why "Look up on-chain" is disabled: offline mode, and where to turn it off.
pub fn offline_help() -> String {
    sr(
        "lookup.offline",
        &[("online", &t("chrome:network.offlineMode.label"))],
    )
}

// ---- Rendering -------------------------------------------------------------------------------

/// The notice under the graph's header about a lookup the user asked for in the technical
/// details. What loads by itself gets [`quiet`]'s one line at most, never a box or a button.
pub fn notice(c: &Ctx, l: &Lookup) -> Option<El> {
    let tk = c.tk;
    let (glyph, tone): (&'static rune::Icon, rune::Color) = match l {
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
                text(headline(l))
                    .font(tk.txs(400.0))
                    .color(tk.fg)
                    .wrap_anywhere()
                    .grow(1.0)
                    .min_w(0.0),
            ),
    )
}

/// The wallet-backend lookup's one quiet line under the graph's header: a subtle loading state,
/// and only when the amounts could not be loaded, why, with the step that changes it. Nothing
/// when it filled them in.
pub fn quiet(c: &Ctx, l: &Lookup, auto: &AutoState) -> Option<El> {
    let tk = c.tk;
    let (key, step) = match l {
        Lookup::Filling => ("quiet.loading", None),
        Lookup::WalletOffline => ("quiet.offline", Some(Step::Connection)),
        Lookup::WalletFailed(_) => ("quiet.failed", Some(Step::Retry)),
        Lookup::Offer { .. } if *auto == AutoState::NoServer => {
            ("quiet.noServer", Some(Step::server(c.app)))
        }
        _ => return None,
    };
    let busy = step.is_none();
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
        )
        .children(step.map(|step| step_button(c, step))),
    )
}

/// The step that helps, as a quiet link beside its line.
pub fn step_button(c: &Ctx, step: Step) -> El {
    crate::ui::button::button(
        c.tk,
        "graph-auto-step",
        crate::ui::button::Variant::Link,
        crate::ui::button::Size::Xs,
        None,
        &step.label(c.app),
        true,
    )
    .on_press(move |a: &mut App| step.take(a))
}

/// The shipped default server (id and name) for the open transaction, when the user added none:
/// after `wallet_backend_lookup_no_server` it is there but nobody chose it.
fn unchosen_default(a: &App) -> Option<(String, String)> {
    let record = a.detail.open.as_ref()?.record.as_ref()?;
    let network = norm_network("bitcoin", record["network"].as_str().unwrap_or(""));
    let mut default = None;
    for b in sm::backends(a.read("ui.backends.settings.list"), None) {
        if b.net_kind != sm::Net::Btc
            || norm_network("bitcoin", b.network.as_deref().unwrap_or("")) != network
        {
            continue;
        }
        if !["mempool", "fulcrum"].contains(&b.id.to_lowercase().as_str()) {
            return None;
        }
        if b.is_default {
            default = Some((b.id, b.name));
        }
    }
    default
}

/// The one thing that helps when the details could not be loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Server,
    /// The shipped default, which the user has not chosen yet: one click does.
    UseDefault,
    Retry,
    /// The connection panel, where offline mode is switched.
    Connection,
    Privacy,
}

impl Step {
    /// Choosing a server: right here when only the shipped default is there, else in Settings.
    pub fn server(a: &App) -> Self {
        if unchosen_default(a).is_some() {
            Step::UseDefault
        } else {
            Step::Server
        }
    }

    pub fn label(self, a: &App) -> String {
        s(match self {
            Step::UseDefault => {
                let name = unchosen_default(a).map(|(_, name)| name);
                return sr("quiet.useServer", &[("name", &name.unwrap_or_default())]);
            }
            Step::Server => "quiet.chooseServer",
            Step::Retry => "quiet.retry",
            Step::Connection => "quiet.connection",
            Step::Privacy => "quiet.privacy",
        })
    }

    pub fn take(self, a: &mut App) {
        match self {
            Step::Server => crate::settings::open_section(a, "bitcoin"),
            Step::UseDefault => match unchosen_default(a) {
                Some((id, _)) => crate::settings::choose_default(a, id),
                None => crate::settings::open_section(a, "bitcoin"),
            },
            Step::Privacy => crate::settings::open_section(a, "privacy"),
            Step::Connection => a.shell.popup = Some(crate::shell::Popup::Network),
            Step::Retry => super::retry(a),
        }
    }
}

/// Disclose an external source only when it contributed the references on screen.
fn external_source(sh: &Shown) -> Option<String> {
    let Some(Entry::Ready(p)) = &sh.entry else {
        return None;
    };
    if matches!(&sh.public, Some(Entry::Ready(q)) if std::rc::Rc::ptr_eq(p, q))
        && stop_warning(p).is_none()
    {
        Some(s("short.data.public"))
    } else if sh.auto == AutoState::Filled {
        Some(s("short.data.wallet"))
    } else if p.has_warning("cached_reference_graph") {
        Some(s("short.data.cache"))
    } else {
        None
    }
}

fn line_el(c: &Ctx, key: &str, label: &str, value: El) -> El {
    let tk = c.tk;
    // Label above value below 34 rem of panel, side by side above (the facts grid's rhythm).
    row()
        .key(format!("graph-src-{key}"))
        .w_full()
        .flex_wrap()
        .gaps(tk.r(0.125), tk.r(0.75))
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

/// Keep the graph's technical facts and provenance behind one toggle. Only a
/// lookup or a cached external source needs a cue while it is folded.
pub fn technical_details(
    c: &Ctx,
    record: &Value,
    sh: &Shown,
    l: &Lookup,
    show_sources: bool,
) -> Option<El> {
    let tk = c.tk;
    let app = c.app;
    let p = match &sh.entry {
        Some(Entry::Ready(p)) => Some(p.as_ref()),
        _ => None,
    };
    let open = app.graph.details_open;
    let technical = p.and_then(|p| super::warnings::technical(c, p));
    let lookup_details = show_sources
        && matches!(
            l,
            Lookup::Offer { .. }
                | Lookup::Offline { .. }
                | Lookup::WalletFailed(_)
                | Lookup::Failed(_)
        );
    let source = show_sources.then(|| external_source(sh)).flatten();
    if technical.is_none() && !lookup_details {
        return source.map(|source| text(source).font(tk.txs(400.0)).color(tk.muted_fg));
    }
    let title = t("transactions:details.technical");
    let head = row()
        .key("graph-tech-toggle")
        .w_full()
        .gap(tk.r(0.5))
        .px(tk.r(0.75))
        .py(tk.r(0.5))
        .center_y()
        .role("button")
        .expanded(open)
        .label(match &source {
            Some(source) => format!("{title} · {source}"),
            None => title.clone(),
        })
        .focusable(true)
        .on_press(|a: &mut App| a.graph.details_open = !a.graph.details_open)
        .child(ic(
            if open {
                &I::CHEVRON_DOWN
            } else {
                &I::CHEVRON_RIGHT
            },
            tk.r(0.875),
            tk.muted_fg,
        ))
        .child(text(title).font(tk.txs(500.0)).color(tk.fg).shrink())
        .children(source.map(|source| {
            text(source.clone())
                .font(tk.txs(400.0))
                .color(tk.muted_fg)
                .truncate()
                .grow(1.0)
                .min_w(0.0)
                .help_when_truncated(source)
        }));
    let mut out = col().key("graph-tech").w_full().child(
        head.hover(tk.accent)
            .focus_highlight(tk.accent)
            .radius(tk.r(0.375)),
    );
    if !open {
        return Some(out);
    }
    out = out.children(technical);
    if lookup_details {
        let local = match &sh.local {
            Some(Entry::Ready(local)) => Some(local.as_ref()),
            _ => p,
        };
        let id = record["id"].as_str().unwrap_or("");
        let button = (!matches!(l, Lookup::Offline { .. }))
            .then(|| super::lookup_button(tk, "graph-lookup", id.to_owned()));
        out = out.child(line_el(
            c,
            "lookup",
            &s("row.lookup"),
            body(c, record, local, l).child(row().children(button.filter(|_| !id.is_empty()))),
        ));
    }
    Some(out)
}

#[cfg(test)]
#[test]
fn technical_details_show_lookup_information_only_when_needed() {
    use super::{ctx, scene_local, shown};
    use serde_json::json;

    fn render(a: &App, _: &mut rune::Cx<App>) -> El {
        let record = json!({"id":"row","chain":"bitcoin","explorerId":"ab".repeat(32)});
        let graph = shown(a, "row");
        let tk = a.tk();
        let details = technical_details(
            &ctx(a, &tk, &record, &graph, ""),
            &record,
            &graph,
            &lookup(a, &record, &graph),
            true,
        );
        col().children(details)
    }

    let mut rt = rune::App::new(rune::AppSpec::new(
        "Details",
        (640., 600.),
        crate::app::tests::quiet_app,
        render,
    ))
    .headless_runtime((640., 600.), rune::Env::new(true, 1.));
    for (state, needs_lookup) in [("known", false), ("missing", true)] {
        rt.update(|a, _| {
            let payload = Payload::parse(&json!({
                "transaction":{"id":"row","inputCount":1,"outputCount":1},
                "supportLevel": "partial",
                "fee":{"valueSats":553},
                "inputs":[{"valueState":state}], "outputs":[{}]
            }))
            .unwrap();
            scene_local(a, "row", Entry::Ready(std::rc::Rc::new(payload)));
            a.graph.details_open = true;
        });
        rt.frame(1. / 60.);
        let elements = rt.elements();
        assert!(
            elements
                .iter()
                .any(|e| e.text.as_deref() == Some(&t("transactions:details.networkFee")))
        );
        assert_eq!(
            elements
                .iter()
                .any(|e| e.key.as_deref() == Some("graph-src-lookup")),
            needs_lookup
        );
        assert!(
            !elements
                .iter()
                .any(|e| e.text.as_deref() == Some(&t("transactions:details.inputCount")))
        );
    }
}

#[test]
fn graphless_lookup_exposes_its_targets_before_consent() {
    use serde_json::json;
    fn render(a: &App, cx: &mut rune::Cx<App>) -> El {
        let record =
            json!({"id":"row","chain":"bitcoin","network":"main","explorerId":"ab".repeat(32)});
        col().children(super::section(a, cx, &a.tk(), &record, &mut Vec::new()).graph)
    }
    let size = (640., 600.);
    let spec = rune::AppSpec::new("Details", size, crate::app::tests::quiet_app, render);
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    rt.update(|a, _| {
        let p = Payload::parse(&json!({"supportLevel":"graphless"})).unwrap();
        super::scene_local(a, "row", Entry::Ready(std::rc::Rc::new(p)));
    });
    rt.frame(1. / 60.);
    rt.click("graph-tech-toggle");
    rt.frame(1. / 60.);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("graph-src-lookup"))
    );
    assert!(rt.state.sent.is_empty());
}

#[cfg(test)]
#[test]
fn a_shipped_default_is_chosen_in_place_and_anything_else_in_settings() {
    use serde_json::json;

    let mut a = crate::app::tests::quiet_app();
    let mut open = crate::txdetail::Open::new("row", crate::txdetail::Tab::Details, vec![]);
    open.record = Some(json!({"id": "row", "chain": "bitcoin", "network": "main"}));
    a.detail.open = Some(Box::new(open));
    let mut servers = |list: Value| {
        a.reads.insert(
            "ui.backends.settings.list".into(),
            crate::app::Reply {
                kind: "ui.backends.settings.list".into(),
                data: json!({ "backends": list }),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        (Step::server(&a), Step::server(&a).label(&a))
    };
    let server = |name: &str, network: &str, default: bool| {
        json!({"name": name, "display_name": format!("{name} server"), "kind": "electrum",
               "chain": "bitcoin", "network": network, "url": "ssl://example.org:50002",
               "is_default": default})
    };
    let shipped = server("fulcrum", "main", true);
    let (step, label) = servers(json!([shipped.clone()]));
    assert_eq!(step, Step::UseDefault);
    assert!(label.contains("fulcrum server"), "{label}");
    // Another network's server is no alternative; one the user added is.
    let mut step = |list| servers(list).0;
    assert_eq!(
        step(json!([shipped.clone(), server("mine", "testnet", false)])),
        Step::UseDefault
    );
    assert_eq!(
        step(json!([shipped, server("mine", "main", false)])),
        Step::Server
    );
    assert_eq!(step(json!([])), Step::Server);
}
