//! The `NodeSnapshot` shape (mocks/seed.ts) as the daemon sends it, and the formatting helpers
//! of routes/NodeConnectionDetail.tsx.

use rune::Color;
use serde_json::Value;

use crate::i18n::t;
use crate::theme::Tk;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}
fn f(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(Value::as_f64)
}
fn b(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool).unwrap_or(false)
}

#[derive(Clone, Debug)]
pub struct Channel {
    pub id: String,
    pub short_channel_id: Option<String>,
    pub funding_outpoint: Option<String>,
    pub peer_pubkey: Option<String>,
    /// active | inactive | pending_open | pending_close | closed | force_closed
    pub state: String,
    pub is_private: bool,
    pub base_fee_msat: Option<f64>,
    pub fee_rate_ppm: Option<f64>,
    pub closed_at: Option<String>,
    pub close_kind: Option<String>,
    pub htlc_count: Option<f64>,
}

impl Channel {
    fn parse(v: &Value) -> Channel {
        Channel {
            id: s(v, "id").unwrap_or_default(),
            short_channel_id: s(v, "shortChannelId"),
            funding_outpoint: s(v, "fundingOutpoint"),
            peer_pubkey: s(v, "peerPubkey"),
            state: s(v, "state").unwrap_or_else(|| "inactive".into()),
            is_private: b(v, "isPrivate"),
            base_fee_msat: f(v, "baseFeeMsat"),
            fee_rate_ppm: f(v, "feeRatePpm"),
            closed_at: s(v, "closedAt"),
            close_kind: s(v, "closeKind"),
            htlc_count: f(v, "htlcCount"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Forward {
    pub occurred_at: String,
    pub in_peer_alias: String,
    pub in_short_channel_id: Option<String>,
    pub out_peer_alias: String,
    pub out_short_channel_id: Option<String>,
    pub amount_in_msat: f64,
    pub fee_msat: f64,
    /// settled | failed | offered
    pub status: String,
    pub failure_reason: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub alias: String,
    pub pubkey: String,
    pub network: String,
    pub implementation_version: Option<String>,
    pub block_height: Option<f64>,
    pub channels: Vec<Channel>,
    pub closed_channels: Vec<Channel>,
    pub forwards: Option<Vec<Forward>>,
}

impl Node {
    /// The live entry of a channel the book lists.
    pub fn channel(&self, of: &super::result::Channel) -> Option<&Channel> {
        self.channels.iter().chain(&self.closed_channels).find(|c| {
            c.id == of.id
                || c.funding_outpoint.as_deref() == Some(&of.id)
                || c.short_channel_id.as_deref() == Some(&of.short)
        })
    }
    pub fn parse(v: &Value) -> Node {
        let chans = |k: &str| {
            v.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().map(Channel::parse).collect())
                .unwrap_or_default()
        };
        Node {
            alias: s(v, "alias").unwrap_or_default(),
            pubkey: s(v, "pubkey").unwrap_or_default(),
            network: s(v, "network").unwrap_or_default(),
            implementation_version: s(v, "implementationVersion").filter(|x| !x.is_empty()),
            block_height: f(v, "blockHeight"),
            channels: chans("channels"),
            closed_channels: chans("closedChannels"),
            forwards: v.get("forwards").and_then(Value::as_array).map(|a| {
                a.iter()
                    .map(|x| Forward {
                        occurred_at: s(x, "occurredAt").unwrap_or_default(),
                        in_peer_alias: s(x, "inPeerAlias").unwrap_or_default(),
                        in_short_channel_id: s(x, "inShortChannelId"),
                        out_peer_alias: s(x, "outPeerAlias").unwrap_or_default(),
                        out_short_channel_id: s(x, "outShortChannelId"),
                        amount_in_msat: f(x, "amountInMsat").unwrap_or(0.0),
                        fee_msat: f(x, "feeMsat").unwrap_or(0.0),
                        status: s(x, "status").unwrap_or_else(|| "offered".into()),
                        failure_reason: s(x, "failureReason"),
                    })
                    .collect()
            }),
        }
    }
}

/// `formatCount`: rounded, grouped in the UI locale, signed when negative.
pub fn count(v: f64) -> String {
    let n = v.round();
    let body = crate::format::count(n.abs() as usize);
    if n < 0.0 { format!("-{body}") } else { body }
}

/// An amount as the rest of the app writes bitcoin: whole satoshis, and below one satoshi the
/// millisatoshis too.
pub fn btc(msat: i64) -> String {
    btc_signed(msat.saturating_abs())
        .trim_start_matches("+ ")
        .to_owned()
}

/// [`btc`] with the sign every booked amount has; nothing at all has none.
pub fn btc_signed(msat: i64) -> String {
    let msat = i128::from(msat);
    match msat.abs() {
        0 => crate::wallets::detail::btc(0.0, 8, false),
        1..1000 => crate::format::signed_msat_btc(msat),
        n => crate::format::signed_msat_btc(msat.signum() * ((n + 500) / 1000 * 1000)),
    }
}

pub fn short_date(v: Option<&str>) -> String {
    crate::format::short_date(v)
}

pub fn state_label(state: &str) -> String {
    t(match state {
        "active" => "connections:node.channelState.active",
        "pending_open" => "connections:node.channelState.pendingOpen",
        "pending_close" => "connections:node.channelState.pendingClose",
        "closed" => "connections:node.channelState.closed",
        "force_closed" => "connections:node.channelState.forceClosed",
        _ => "connections:node.channelState.inactive",
    })
}

pub fn close_kind_label(kind: Option<&str>) -> String {
    t(match kind {
        Some("cooperative") => "connections:node.closeKind.cooperative",
        Some("force") => "connections:node.closeKind.force",
        Some("breach") => "connections:node.closeKind.breach",
        _ => "connections:node.channels.closedFallback",
    })
}

pub fn forward_status_label(status: &str) -> String {
    t(match status {
        "settled" => "connections:node.forwardStatus.settled",
        "failed" => "connections:node.forwardStatus.failed",
        _ => "connections:node.forwardStatus.offered",
    })
}

/// `https://mempool.space/tx/<txid>` for a funding outpoint whose txid looks real.
pub fn explorer_href(outpoint: Option<&str>) -> Option<String> {
    let txid = outpoint?.split(':').next()?;
    (txid.len() >= 32).then(|| format!("https://mempool.space/tx/{txid}"))
}

fn h(s: &str) -> Color {
    rune::color::hex(s).expect("hex")
}

/// A forward's status label.
pub fn forward_ink(tk: &Tk, status: &str) -> Color {
    match status {
        "settled" => ink_emerald(tk),
        "failed" => ink_red(tk),
        _ => tk.warn.text,
    }
}

/// `text-emerald-700 dark:text-emerald-300` and friends.
pub fn ink_emerald(tk: &Tk) -> Color {
    if tk.dark { h("#6ee7b7") } else { h("#047857") }
}
pub fn ink_red(tk: &Tk) -> Color {
    if tk.dark { h("#fca5a5") } else { h("#b91c1c") }
}
/// Forward route arrows (`text-emerald-600 dark:text-emerald-400`, `text-sky-600 dark:text-sky-400`).
pub fn arrow_in(tk: &Tk) -> Color {
    if tk.dark { h("#34d399") } else { h("#059669") }
}
pub fn arrow_out(tk: &Tk) -> Color {
    if tk.dark { h("#38bdf8") } else { h("#0284c7") }
}

/// A SYNTHETIC node snapshot for headless scenes only: the demo book's Lightning wallet has
/// never synced (its snapshot is fetched from the node, which is egress), so the populated
/// states are shown from this fake regtest data. Every key/alias is invented.
pub fn synthetic() -> Value {
    let now = crate::format::now_secs();
    let iso = |ago: f64| {
        let t = (now - ago) as i64;
        let day = crate::format::Day::from_epoch_days(t.div_euclid(86_400));
        let sod = t.rem_euclid(86_400);
        format!(
            "{}T{:02}:{:02}:{:02}Z",
            day.iso(),
            sod / 3600,
            sod % 3600 / 60,
            sod % 60
        )
    };
    serde_json::json!({
        "alias": "regtest-lnd-demo",
        "pubkey": "02aa11bb22cc33dd44ee55ff66aa77bb88cc99dd00ee11ff22aa33bb44cc55dd66",
        "network": "regtest",
        "implementationVersion": "0.18.4-beta",
        "peerCount": 4,
        "blockHeight": 2112,
        "invoiceCount": 42,
        "paidInvoiceCount": 37,
        "expiredInvoiceCount": 3,
        "paymentCount": 19,
        "completedPaymentCount": 17,
        "failedPaymentCount": 2,
        "onchainBalanceSat": 1250000,
        "totalLocalBalanceSat": 6400000,
        "totalRemoteBalanceSat": 3600000,
        "totalCapacitySat": 10000000,
        "channels": [
            {"id": "ch-alpha", "shortChannelId": "101x1x0", "fundingOutpoint": "aa".repeat(32) + ":0", "peerAlias": "regtest-peer-alpha",
             "peerPubkey": "03bb22cc33dd44ee55ff66aa77bb88cc99dd00ee11ff22aa33bb44cc55dd66ee77", "capacitySat": 5000000, "localBalanceSat": 3100000,
             "remoteBalanceSat": 1900000, "state": "active", "isPrivate": false, "isInitiator": true, "baseFeeMsat": 1000, "feeRatePpm": 250,
             "openedAt": iso(86_400.0 * 120.0), "forwardCount": 58, "earnedRoutingSat": 4120, "htlcCount": 1, "lastActivityAt": iso(3_600.0 * 5.0)},
            {"id": "ch-beta", "shortChannelId": "140x2x1", "fundingOutpoint": "bb".repeat(32) + ":1", "peerAlias": "regtest-peer-beta",
             "peerPubkey": "02cc33dd44ee55ff66aa77bb88cc99dd00ee11ff22aa33bb44cc55dd66ee77ff88", "capacitySat": 3000000, "localBalanceSat": 2500000,
             "remoteBalanceSat": 500000, "state": "active", "isPrivate": false, "isInitiator": false, "baseFeeMsat": 0, "feeRatePpm": 100,
             "openedAt": iso(86_400.0 * 60.0), "forwardCount": 21, "earnedRoutingSat": 980, "htlcCount": 0, "lastActivityAt": iso(86_400.0 * 2.0)},
            {"id": "ch-gamma", "shortChannelId": "188x1x0", "peerAlias": "regtest-peer-gamma", "peerPubkey": null, "capacitySat": 2000000,
             "localBalanceSat": 800000, "remoteBalanceSat": 1200000, "state": "inactive", "isPrivate": true, "isInitiator": true,
             "baseFeeMsat": 500, "feeRatePpm": 50, "openedAt": iso(86_400.0 * 20.0), "forwardCount": 0, "earnedRoutingSat": 0},
            {"id": "ch-delta", "shortChannelId": null, "peerAlias": "regtest-peer-delta", "peerPubkey": "03dd44ee55ff66aa77bb88cc99dd00ee11ff22aa33bb44cc55dd66ee77ff8899",
             "capacitySat": 1000000, "localBalanceSat": 1000000, "remoteBalanceSat": 0, "state": "pending_open", "isPrivate": false, "isInitiator": true}
        ],
        "closedChannels": [
            {"id": "ch-old", "shortChannelId": "55x3x0", "fundingOutpoint": "cc".repeat(32) + ":0", "peerAlias": "regtest-peer-retired",
             "peerPubkey": "02ee55ff66aa77bb88cc99dd00ee11ff22aa33bb44cc55dd66ee77ff8899aa00", "capacitySat": 1500000, "localBalanceSat": 0,
             "remoteBalanceSat": 0, "state": "closed", "isPrivate": false, "isInitiator": true, "openedAt": iso(86_400.0 * 300.0),
             "closedAt": iso(86_400.0 * 150.0), "closeKind": "cooperative", "forwardCount": 12, "earnedRoutingSat": 3100}
        ],
        "forwards": [
            {"id": "fw-1", "occurredAt": iso(3_600.0 * 5.0), "inPeerAlias": "regtest-peer-beta", "inShortChannelId": "140x2x1",
             "outPeerAlias": "regtest-peer-alpha", "outShortChannelId": "101x1x0", "amountInMsat": 250_250_000, "amountOutMsat": 250_000_000,
             "feeMsat": 250_000, "status": "settled"},
            {"id": "fw-2", "occurredAt": iso(3_600.0 * 30.0), "inPeerAlias": "regtest-peer-alpha", "inShortChannelId": "101x1x0",
             "outPeerAlias": "regtest-peer-beta", "outShortChannelId": "140x2x1", "amountInMsat": 1_000_400, "amountOutMsat": 1_000_000,
             "feeMsat": 400, "status": "settled"},
            {"id": "fw-3", "occurredAt": iso(86_400.0 * 3.0), "inPeerAlias": "regtest-peer-alpha", "inShortChannelId": "101x1x0",
             "outPeerAlias": "regtest-peer-gamma", "outShortChannelId": "188x1x0", "amountInMsat": 50_000_000, "amountOutMsat": 50_000_000,
             "feeMsat": 0, "status": "failed", "failureReason": "temporary_channel_failure"},
            {"id": "fw-4", "occurredAt": iso(60.0 * 4.0), "inPeerAlias": "regtest-peer-beta", "inShortChannelId": "140x2x1",
             "outPeerAlias": "regtest-peer-alpha", "outShortChannelId": "101x1x0", "amountInMsat": 12_000_000, "amountOutMsat": 11_998_000,
             "feeMsat": 2_000, "status": "offered"}
        ]
    })
}
