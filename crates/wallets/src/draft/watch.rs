//! A leased, read-only Electrum subscription. Notifications are hints only.
//! The normal scoped observer must independently verify every change.
use super::*;
use kassiber_chain::{genesis, Backend, Consent, ElectrumClient};
use kassiber_net::Gate;
use kassiber_setup::backends::Config;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

fn refused() -> AppError {
    AppError::new(
        "wallet_watch_unavailable",
        "Check the wallet, sync state and Electrum connection.",
    )
}

pub(crate) fn binding(profile: &str, id: &str, c: &Value, b: &Value) -> Option<String> {
    if c["descriptor"].as_str()?.is_empty()
        || c["chain"].as_str().unwrap_or("bitcoin") != "bitcoin"
        || b["kind"] != "electrum"
        || b["chain"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s != "bitcoin")
        || b["network"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && c["network"] != s)
        || [
            "deprecated",
            "sync_source",
            "source_file",
            "samourai",
            "btcpay_provenance",
        ]
        .iter()
        .any(|k| c.get(*k).is_some_and(descriptors::truthy))
    {
        return None;
    }
    let material = json!([
        "watch-v1",
        profile,
        id,
        c["descriptor"],
        c["change_descriptor"],
        c["network"],
        c["chain_instance_id"],
        c["gap_limit"],
        b
    ]);
    Some(
        Sha256::digest(material.to_string())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

struct Target {
    id: String,
    token: String,
    backend: Value,
    network: String,
}
fn targets(
    conn: &Connection,
    config: &Config,
    profile: &str,
    id: Option<&str>,
) -> Result<Vec<Target>> {
    let mut list = Vec::new();
    let mut servers = std::collections::HashMap::new();
    let mut stmt=conn.prepare("SELECT w.id,w.config_json FROM wallets w JOIN freshness_source_states f ON f.profile_id=w.profile_id AND f.source_key='onchain_wallet:' || w.id WHERE w.profile_id=?1 AND w.kind='descriptor' AND f.paused=0 AND f.last_success_at IS NOT NULL AND (?2 IS NULL OR w.id=?2) ORDER BY w.id").map_err(database_error)?;
    let mut rows = stmt.query(params![profile, id]).map_err(database_error)?;
    while let Some(row) = rows.next().map_err(database_error)? {
        let id: String = row.get(0).map_err(database_error)?;
        let raw: String = row.get(1).map_err(database_error)?;
        let Ok(c) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let name = c["backend"].as_str().unwrap_or_default();
        let Some(backend) = servers
            .entry(name.to_owned())
            .or_insert_with(|| crate::sync::resolve_backend(conn, config, name).ok())
            .clone()
        else {
            continue;
        };
        let Some(token) = binding(profile, &id, &c, &backend) else {
            continue;
        };
        let Some(network) = c["network"]
            .as_str()
            .filter(|n| genesis::hash("bitcoin", n).is_some())
        else {
            continue;
        };
        list.push(Target {
            id,
            token,
            backend,
            network: network.into(),
        });
    }
    Ok(list)
}

struct Range {
    wallet: Wallet,
    ends: [u32; 2],
}
fn scripts(conn: &Connection, profile: &str, t: &Target) -> Result<Range> {
    let (network, instance) = network::binding(conn, profile)?.ok_or_else(refused)?;
    if t.network != network {
        return Err(refused());
    }
    let (wallet, gap) =
        setup::synced_with_gap(conn, profile, &t.id, &network, instance.as_deref())?;
    let ends = branches().map(|chain| {
        let used = wallet
            .spk_index()
            .last_used_index(chain)
            .map_or(0, |n| n.saturating_add(1));
        used.saturating_add(gap).max(
            wallet
                .derivation_index(chain)
                .map_or(0, |n| n.saturating_add(1)),
        )
    });
    if ends.iter().any(|&n| n == 0 || n > 250_000) {
        return Err(refused());
    }
    Ok(Range { wallet, ends })
}
fn branches() -> [KeychainKind; 2] {
    [KeychainKind::External, KeychainKind::Internal]
}
#[derive(Default)]
struct Signal {
    cancelled: AtomicBool,
    ready: AtomicBool,
    changed: AtomicBool,
    failed: AtomicBool,
}
pub struct Session {
    token: String,
    grant: Consent,
    signal: Arc<Signal>,
    lease: std::sync::Arc<std::sync::Mutex<Instant>>,
    extend: mpsc::SyncSender<Range>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.signal.cancelled.store(true, Ordering::Release);
        self.grant.revoke();
    }
}
fn listen(
    target: Target,
    gate: Gate,
    grant: Consent,
    initial: Range,
    rx: mpsc::Receiver<Range>,
    signal: &Signal,
    lease: &std::sync::Mutex<Instant>,
) -> Result<()> {
    let check = || {
        if !signal.cancelled.load(Ordering::Acquire)
            && lease
                .lock()
                .is_ok_and(|at| at.elapsed() < Duration::from_secs(60))
        {
            Ok(())
        } else {
            Err(refused())
        }
    };
    let deadline = || Instant::now() + Duration::from_secs(15);
    let mut client = ElectrumClient::connect_checked(
        Backend::new(&target.backend, true)?,
        &gate,
        Some(grant),
        deadline(),
        &check,
    )?;
    let header = client.call("blockchain.block.header", Some(&json!([0])), deadline())?;
    if header
        .as_str()
        .and_then(genesis::bitcoin_header_hash)
        .as_deref()
        != genesis::hash("bitcoin", &target.network)
    {
        return Err(refused());
    }
    let mut tip = client.tip_fingerprint(deadline()).ok_or_else(refused)?;
    let mut last = Instant::now();
    let mut next = Some(initial);
    let mut watched = [0; 2];
    loop {
        check()?;
        if let Some(range) = next.take() {
            let mut extended = false;
            for (i, keychain) in branches().into_iter().enumerate() {
                if range.ends[i] <= watched[i] {
                    continue;
                }
                let mut scripts = range
                    .wallet
                    .unbounded_spk_iter(keychain)
                    .skip(watched[i] as usize);
                while watched[i] < range.ends[i] {
                    check()?;
                    let n = (range.ends[i] - watched[i]).min(128);
                    let hashes = scripts
                        .by_ref()
                        .take(n as usize)
                        .map(|(_, spk)| crate::scan::script_hash_bytes(spk.as_bytes()))
                        .collect::<Vec<_>>();
                    if hashes.len() != n as usize {
                        return Err(refused());
                    }
                    client.subscribe_scripts(&hashes, deadline(), &check)?;
                    watched[i] += n;
                    extended = true;
                }
            }
            // Include changes made before the first subscription response.
            if extended {
                signal.changed.store(true, Ordering::Release)
            }
            signal.ready.store(true, Ordering::Release);
        }
        if client.wait_for_change(Instant::now() + Duration::from_secs(1))? {
            signal.changed.store(true, Ordering::Release);
        }
        if last.elapsed() >= Duration::from_secs(30) {
            let hash = client.tip_fingerprint(deadline()).ok_or_else(refused)?;
            if hash != tip {
                tip = hash;
                signal.changed.store(true, Ordering::Release)
            }
            last = Instant::now();
        }
        match rx.try_recv() {
            Ok(range) => next = Some(range),
            Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
}

pub fn dispatch(
    conn: &Connection,
    config: &Config,
    session: &mut Option<Session>,
    args: &Value,
    gate: &Gate,
) -> Result<Value> {
    let action = args["action"].as_str().ok_or_else(refused)?;
    if action == "stop" {
        *session = None;
        return Ok(json!({"stopped":true}));
    }
    let ctx = kassiber_setup::context::snapshot(conn)?;
    let profile = py_str(get(&ctx, "profile_id").ok_or_else(refused)?);
    if action == "catalog" {
        let list = targets(conn, config, &profile, None)?;
        return Ok(
            json!({"wallets":list.into_iter().map(|t|json!({"id":t.id,"binding":t.token,"backend":t.backend["name"]})).collect::<Vec<_>>()}),
        );
    }
    let id = args["wallet"].as_str().ok_or_else(refused)?;
    let t = targets(conn, config, &profile, Some(id))?
        .pop()
        .filter(|t| args["binding"] == t.token);
    let Some(t) = t else {
        *session = None;
        return Err(refused());
    };
    if action == "start" && args["consent"] == true {
        *session = None;
        let range = scripts(conn, &profile, &t)?;
        let backend = Backend::new(&t.backend, true)?;
        let grant = Consent::narrowly_scoped(backend.request());
        let signal = Arc::new(Signal::default());
        let lease = Arc::new(std::sync::Mutex::new(Instant::now()));
        let (extend, rx) = mpsc::sync_channel(1);
        let state = Session {
            token: t.token.clone(),
            grant: grant.clone(),
            signal: signal.clone(),
            lease: lease.clone(),
            extend,
        };
        let gate = gate.clone();
        std::thread::Builder::new()
            .name("wallet-watch".into())
            .spawn(move || {
                let _ = listen(t, gate, grant, range, rx, &signal, &lease);
                signal.failed.store(true, Ordering::Release);
            })
            .map_err(|_| refused())?;
        *session = Some(state);
        return Ok(json!({"ready":false}));
    }
    let s = session
        .as_ref()
        .filter(|s| s.token == t.token && !s.signal.failed.load(Ordering::Acquire))
        .ok_or_else(refused)?;
    if action == "extend" {
        s.extend
            .try_send(scripts(conn, &profile, &t)?)
            .map_err(|_| refused())?
    } else if action != "poll" {
        return Err(refused());
    }
    *s.lease.lock().map_err(|_| refused())? = Instant::now();
    Ok(
        json!({"ready":s.signal.ready.load(Ordering::Acquire),"changed":s.signal.changed.swap(false,Ordering::AcqRel)}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_material_or_profile_change_revokes_binding() {
        let c = json!({"descriptor":"test","network":"signet"});
        let b = json!({"kind":"electrum","url":"ssl://local","network":"signet"});
        let old = binding("p", "w", &c, &b).unwrap();
        let mut moved = b.clone();
        moved["url"] = json!("ssl://other");
        assert_ne!(binding("p", "w", &c, &moved).unwrap(), old);
        assert_ne!(binding("other", "w", &c, &b).unwrap(), old);
        let mut linked = c.clone();
        linked["btcpay_provenance"] = json!([{}]);
        assert!(binding("p", "w", &linked, &b).is_none());
    }
}

#[cfg(test)]
#[test]
fn leased_watch_uses_only_bound_source_and_needs_consent() {
    use crate::freshness::planning::{Plan, Request, Scope};
    use kassiber_net::{test_support::FakeElectrum, Ledger, Offline};
    let conn = super::observed_tests::empty();
    super::fixture::seed(&conn, false, Some("signet"));
    let header = bitcoin::consensus::encode::serialize_hex(
        &bitcoin::blockdata::constants::genesis_block(bitcoin::Network::Signet).header,
    );
    let sample = Target {
        id: "w".into(),
        network: "signet".into(),
        backend: Value::Null,
        token: String::new(),
    };
    let total = scripts(&conn, "p", &sample)
        .unwrap()
        .ends
        .iter()
        .sum::<u32>();
    let mut replies = vec![
        json!(["Fulcrum", "1.4"]),
        json!(header),
        json!({"height":100,"hex":header}),
    ];
    replies.resize(3 + total as usize, Value::Null);
    let mut steps = replies
        .iter()
        .enumerate()
        .map(|(i, r)| (1, format!("{}\n", json!({"id":i+1,"result":r}))))
        .collect::<Vec<_>>();
    steps.push((1, String::new()));
    let server = FakeElectrum::script(steps).unwrap();
    conn.execute("INSERT INTO backends(name,kind,url,created_at,updated_at) VALUES('testserver','electrum',?,'fixed','fixed')",[server.url()]).unwrap();
    let config = Config::load_with_env(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/vectors/sync-service-missing.env")
            .as_path(),
        &Default::default(),
    )
    .unwrap();
    let gate = Gate::new(|| Offline::Online, Ledger::default());
    let mut session = None;
    let v = dispatch(
        &conn,
        &config,
        &mut session,
        &json!({"action":"catalog"}),
        &gate,
    )
    .unwrap();
    let token = v["wallets"][0]["binding"].as_str().unwrap();
    assert!(!v.to_string().contains("tpub"));
    let plan = Plan::new(
        &conn,
        &Request {
            scope: Scope::ActiveProfile,
            wallet: Some("w".into()),
            rates: Some(false),
            journals: Some(false),
            force_full: false,
            auto_pair: true,
            wallets_sync: true,
        },
        "test",
        |db, name| crate::sync::resolve_backend(db, &config, name),
    )
    .unwrap();
    assert!(plan.matches_watch(token));
    assert!(crate::freshness::native::Consent::wallet_watch(&plan, token).is_ok());
    assert!(crate::freshness::native::Consent::wallet_watch(&plan, "changed").is_err());
    assert!(!plan.matches_watch("changed"));
    drop(plan);
    let mut args = json!({"action":"start","wallet":"w","binding":token});
    assert!(dispatch(&conn, &config, &mut session, &args, &gate).is_err());
    assert!(session.is_none() && server.requests().is_empty());
    args["consent"] = json!(true);
    dispatch(&conn, &config, &mut session, &args, &gate).unwrap();
    args["action"] = json!("poll");
    let start = Instant::now();
    loop {
        let r = dispatch(&conn, &config, &mut session, &args, &gate).unwrap();
        if r["ready"] == true {
            assert_eq!(r["changed"], true);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(server.requests().len(), 3 + total as usize);
    assert!(server.requests()[3..]
        .iter()
        .all(|v| v.contains("blockchain.scripthash.subscribe")));
    std::thread::sleep(Duration::from_millis(1080));
    assert_eq!(
        dispatch(&conn, &config, &mut session, &args, &gate).unwrap()["changed"],
        false
    );
    conn.execute("UPDATE freshness_source_states SET paused=1", [])
        .unwrap();
    assert!(dispatch(&conn, &config, &mut session, &args, &gate).is_err());
    assert!(session.is_none());
}
