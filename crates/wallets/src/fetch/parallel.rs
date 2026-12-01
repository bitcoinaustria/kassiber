//! How many wallets one sync run fetches at once, per backend host.
//!
//! A multi-wallet sync groups its prepared fetches into waves. Each wave runs
//! at most [`MAX_PARALLEL_WALLETS`] fetches, and at most the host's limit
//! against any one backend host. Wallets are grouped by the host their
//! backend connects to, whatever the backend's name, kind, port or proxy, so
//! two backend entries for the same server share one limit. A host's limit is
//! the smallest one among the wallets that use it in this run: the backend's
//! `parallel_wallets` setting where one is set, otherwise the default for its
//! kind and host (see `docs/reference/backends.md#parallel-wallet-syncs`).
//!
//! The limit holds for one sync run only. Separate runs, books or processes
//! are not coordinated with each other; the process-wide cap of in-flight
//! HTTP requests per host in `kassiber-chain` still applies to Esplora reads.
use super::Fetch;
use kassiber_setup::backends::MAX_PARALLEL_WALLETS;
use serde_json::Value;
use std::collections::BTreeMap;

/// A public Electrum server holds one wallet's subscriptions at a time.
const PUBLIC_ELECTRUM: usize = 1;
/// A public Esplora host also shares the process-wide in-flight request cap.
const PUBLIC_ESPLORA: usize = 2;
/// The user's own node, unless its `parallel_wallets` setting raises it.
const OWN_NODE: usize = 6;

/// The backend host a fetch connects to and how many wallets may fetch from
/// it at once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lane {
    host: String,
    limit: usize,
}

impl Fetch {
    /// `None` for a fetch that makes no request: a local scanner file, or a
    /// wallet whose every target another wallet already covers.
    pub(crate) fn parallel_lane(&self) -> Option<Lane> {
        if self.skip.is_some() {
            return None;
        }
        let transport = self.transport.as_ref()?;
        let host = host_key(transport.request().endpoint().host());
        let kind = self.backend["kind"].as_str().unwrap_or_default();
        let limit = configured(&self.backend).unwrap_or_else(|| default_limit(kind, &host));
        Some(Lane { host, limit })
    }
}

/// Endpoint already canonicalizes DNS names. Group equivalent IP literals
/// without changing the address bound into the transport consent.
fn host_key(host: &str) -> String {
    host.parse::<std::net::IpAddr>()
        .map_or_else(|_| host.to_owned(), |ip| ip.to_canonical().to_string())
}

/// The backend's `parallel_wallets`, as a database row's config or an env
/// file's string carries it. A value outside 1..=21 that bypassed the
/// configuration surfaces (a hand-edited env file) falls back to one wallet.
fn configured(backend: &Value) -> Option<usize> {
    let raw = [
        backend.get("parallel_wallets"),
        backend
            .get("config")
            .and_then(|c| c.get("parallel_wallets")),
    ]
    .into_iter()
    .flatten()
    .find(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.trim().is_empty()))?;
    let parsed = match raw {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    };
    let bounded = parsed
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=MAX_PARALLEL_WALLETS).contains(n));
    Some(bounded.unwrap_or(1))
}

fn default_limit(kind: &str, host: &str) -> usize {
    // Bitcoin Core is always the user's own node, as is a private host.
    if kind == "bitcoinrpc" || private_host(host) {
        OWN_NODE
    } else if kind == "electrum" {
        PUBLIC_ELECTRUM
    } else {
        PUBLIC_ESPLORA
    }
}

/// A host that can only be the user's own machine or network: loopback,
/// private, link-local, shared (CGNAT, tailnets) or unique-local addresses,
/// single-label names and local-only suffixes. Classified from the configured
/// text alone; nothing is resolved. An onion service counts as public.
fn private_host(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).trim_end_matches('.');
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => {
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || (ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64)
        }
        Ok(std::net::IpAddr::V6(ip)) => {
            ip.is_loopback()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|v4| private_host(&v4.to_string()))
                || (ip.segments()[0] & 0xfe00) == 0xfc00
                || (ip.segments()[0] & 0xffc0) == 0xfe80
        }
        Err(_) => {
            let host = host.to_ascii_lowercase();
            !host.is_empty()
                && (!host.contains('.')
                    || [".localhost", ".local", ".lan", ".home.arpa", ".internal"]
                        .iter()
                        .any(|suffix| host.ends_with(suffix)))
        }
    }
}

/// Group `lanes`, in order, into waves. A wave holds at most
/// [`MAX_PARALLEL_WALLETS`] entries and, per host, at most the smallest limit
/// any of this run's wallets on that host carries. A later wallet on another
/// host may join an earlier wave; each host's wallets keep their order.
/// `None` (no request) only counts toward the overall bound.
pub(crate) fn waves(lanes: &[Option<Lane>]) -> Vec<Vec<usize>> {
    let mut limits: BTreeMap<&str, usize> = BTreeMap::new();
    for lane in lanes.iter().flatten() {
        let limit = limits.entry(&lane.host).or_insert(lane.limit);
        *limit = (*limit).min(lane.limit);
    }
    let mut pending: Vec<usize> = (0..lanes.len()).collect();
    let mut waves = Vec::new();
    while !pending.is_empty() {
        let mut wave = Vec::new();
        let mut used: BTreeMap<&str, usize> = BTreeMap::new();
        pending.retain(|&index| {
            if wave.len() == MAX_PARALLEL_WALLETS {
                return true;
            }
            if let Some(lane) = &lanes[index] {
                // A full host stays full for the rest of the wave, so its
                // later wallets never overtake an earlier one.
                let count = used.entry(&lane.host).or_default();
                if *count >= limits[lane.host.as_str()] {
                    return true;
                }
                *count += 1;
            }
            wave.push(index);
            false
        });
        waves.push(wave);
    }
    waves
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lane(host: &str, limit: usize) -> Option<Lane> {
        Some(Lane {
            host: host_key(host),
            limit,
        })
    }

    #[test]
    fn public_hosts_default_to_few_wallets_and_own_nodes_to_many() {
        assert_eq!(default_limit("electrum", "electrum.example.org"), 1);
        assert_eq!(default_limit("esplora", "mempool.example.org"), 2);
        assert_eq!(default_limit("electrum", "abcdef.onion"), 1);
        for host in [
            "127.0.0.1",
            "localhost",
            "::1",
            "192.168.1.5",
            "10.0.0.2",
            "172.20.0.3",
            "100.101.102.103",
            "fd00::5",
            "fe80::1",
            "::ffff:192.168.1.5",
            "umbrel.local",
            "node.home.arpa",
            "fulcrum",
        ] {
            assert_eq!(default_limit("electrum", host), 6, "{host}");
        }
        assert_eq!(default_limit("bitcoinrpc", "core.example.org"), 6);
        assert_eq!(default_limit("electrum", "8.8.8.8"), 1);
        assert_eq!(default_limit("electrum", "100.128.0.1"), 1);
    }

    #[test]
    fn the_configured_limit_is_bounded_and_wins_over_the_default() {
        assert_eq!(configured(&json!({"parallel_wallets": 4})), Some(4));
        assert_eq!(configured(&json!({"parallel_wallets": " 3 "})), Some(3));
        assert_eq!(
            configured(&json!({"config": {"parallel_wallets": 2}})),
            Some(2)
        );
        assert_eq!(configured(&json!({"parallel_wallets": ""})), None);
        assert_eq!(configured(&json!({"parallel_wallets": null})), None);
        assert_eq!(configured(&json!({})), None);
        for invalid in [json!(0), json!(22), json!("many"), json!(-1), json!(2.5)] {
            assert_eq!(configured(&json!({"parallel_wallets": invalid})), Some(1));
        }
    }

    #[test]
    fn one_public_electrum_host_runs_one_wallet_per_wave() {
        let lanes = vec![
            lane("e.example", 1),
            lane("e.example", 1),
            lane("e.example", 1),
        ];
        assert_eq!(waves(&lanes), vec![vec![0], vec![1], vec![2]]);
    }

    #[test]
    fn unrelated_hosts_share_waves_up_to_the_overall_bound() {
        let lanes = vec![
            lane("e.example", 1),
            lane("e.example", 1),
            lane("127.0.0.1", 6),
            lane("127.0.0.1", 6),
            lane("m.example", 2),
            lane("m.example", 2),
            lane("m.example", 2),
            None,
        ];
        assert_eq!(waves(&lanes), vec![vec![0, 2, 3, 4, 5, 7], vec![1, 6]]);
        let local: Vec<_> = (0..8).map(|_| lane("127.0.0.1", 6)).collect();
        assert_eq!(waves(&local), vec![vec![0, 1, 2, 3, 4, 5], vec![6, 7]]);
        let raised: Vec<_> = (0..23).map(|_| lane("127.0.0.1", 21)).collect();
        assert_eq!(
            waves(&raised),
            vec![(0..21).collect::<Vec<_>>(), vec![21, 22]]
        );
        let hosts: Vec<_> = (0..23).map(|i| lane(&format!("h{i}"), 6)).collect();
        assert_eq!(
            waves(&hosts),
            vec![(0..21).collect::<Vec<_>>(), vec![21, 22]]
        );
    }

    /// Two backend entries for one host do not double its allowance: the
    /// smallest limit among the run's wallets on that host applies.
    #[test]
    fn aliases_of_one_host_share_the_smallest_limit() {
        let lanes = vec![
            lane("h.example", 4),
            lane("h.example", 1),
            lane("h.example", 4),
        ];
        assert_eq!(waves(&lanes), vec![vec![0], vec![1], vec![2]]);
        let lanes = vec![
            lane("h.example", 3),
            lane("h.example", 2),
            lane("h.example", 3),
        ];
        assert_eq!(waves(&lanes), vec![vec![0, 1], vec![2]]);
    }

    #[test]
    fn equivalent_ip_literals_share_one_limit() {
        let lanes = [
            lane("0:0:0:0:0:0:0:1", 1),
            lane("::1", 6),
            lane("::ffff:127.0.0.1", 1),
            lane("127.0.0.1", 6),
        ];
        assert_eq!(waves(&lanes), vec![vec![0, 2], vec![1, 3]]);
    }

    /// A full host keeps its order: no later wallet of it joins the wave.
    #[test]
    fn a_full_host_never_lets_a_later_wallet_overtake() {
        let lanes = vec![lane("a", 1), lane("a", 1), lane("b", 6), lane("a", 1)];
        assert_eq!(waves(&lanes), vec![vec![0, 2], vec![1], vec![3]]);
        assert!(waves(&[]).is_empty());
    }
}
