//! What the node page reads from the synced book: the Lightning result with the node's
//! balances at its last sync (`ui.reports.lightning_profitability`,
//! docs/reference/lightning-opsec.md) and its latest transactions. Local reads: opening the
//! page, or another range, contacts no node.

use serde_json::{Value, json};

use crate::app::{App, Reply, Ticket};
use crate::format::Day;
use crate::wallets::conn::Conn;
use crate::wallets::detail::Read;

pub const TAG: &str = "wallets.node.result";
pub const ACTIVITY_TAG: &str = "wallets.node.activity";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    Month,
    ThisYear,
    #[default]
    Year,
    All,
}

impl Range {
    pub const ALL: [Range; 4] = [Range::Month, Range::ThisYear, Range::Year, Range::All];
    pub fn key(self) -> &'static str {
        match self {
            Range::Month => "30d",
            Range::ThisYear => "ytd",
            Range::Year => "1y",
            Range::All => "all",
        }
    }
    /// The first UTC day the range covers, `today` included.
    fn start(self, today: i64) -> Option<String> {
        Some(match self {
            Range::Month => Day::from_epoch_days(today - 29).iso(),
            Range::ThisYear => format!("{:04}-01-01", Day::from_epoch_days(today).y),
            Range::Year => Day::from_epoch_days(today - 364).iso(),
            Range::All => return None,
        })
    }
}

/// Fees in msat: of one channel, of one step of the chart, or of the whole node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fees {
    pub earned: i64,
    pub rebalance: i64,
    pub onchain: i64,
    pub result: i64,
    /// Opening and closing fees the node has no record of.
    pub unknown: i64,
}

impl Fees {
    fn parse(v: &Value) -> Fees {
        let n = |key: &str| int(v, key).unwrap_or(0);
        Fees {
            earned: n("routingIncomeMsat"),
            rebalance: n("rebalanceFeesMsat"),
            onchain: n("onchainFeesMsat"),
            result: n("resultMsat"),
            unknown: n("unknownOnchainFees"),
        }
    }
    /// What makes up the result, as signed msat under the name of each: the fees earned, then
    /// each cost that was paid.
    pub fn parts(&self) -> impl Iterator<Item = (&'static str, i64)> + use<> {
        let costs = [("rebalancing", self.rebalance), ("mining", self.onchain)];
        std::iter::once(("earned", self.earned)).chain(
            (costs.into_iter())
                .filter(|(_, paid)| *paid != 0)
                .map(|(key, paid)| (key, -paid)),
        )
    }
    pub fn any(&self) -> bool {
        self.earned != 0 || self.rebalance != 0 || self.onchain != 0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Open,
    /// Its close is under way: the node lists it neither as open nor as closed.
    Closing,
    Closed,
}

#[derive(Clone, Debug, Default)]
pub struct Channel {
    pub id: String,
    pub short: String,
    pub peer: Option<String>,
    pub size_sat: i64,
    pub by_peer: bool,
    pub opened_at: Option<String>,
    pub state: State,
    /// What it could move at the last sync, in msat.
    pub send: Option<i64>,
    pub receive: Option<i64>,
    pub connected: bool,
    pub fees: Fees,
}

impl Channel {
    fn parse(v: &Value) -> Channel {
        let word = |key: &str| v[key].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let id = word("id").unwrap_or_default();
        Channel {
            short: word("shortChannelId").unwrap_or_else(|| id.clone()),
            id,
            peer: word("peer"),
            size_sat: int(v, "capacitySat").unwrap_or(0),
            by_peer: v["openedBy"] == "peer",
            opened_at: word("openedAt"),
            state: match v["state"].as_str() {
                Some("closed") => State::Closed,
                Some("closing") => State::Closing,
                _ => State::Open,
            },
            send: int(v, "sendMsat"),
            receive: int(v, "receiveMsat"),
            connected: v["connected"] == true,
            fees: Fees::parse(v),
        }
    }
    /// The peer's name, or the channel's own id where the peer has none. The id leads to the
    /// funding transaction, so it is masked with the amounts.
    pub fn name(&self, hide: bool) -> &str {
        match &self.peer {
            Some(peer) => peer,
            None if hide => crate::theme::MASK,
            None => &self.short,
        }
    }
}

/// The node at its last sync, in msat.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now {
    pub in_channels: i64,
    pub onchain: Option<i64>,
    pub send: Option<i64>,
    pub receive: Option<i64>,
    pub open: usize,
    pub connected: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    Day,
    Week,
    #[default]
    Month,
    Quarter,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    /// The node was synced within the range; otherwise nothing is known of it.
    pub covered: bool,
    pub total: Fees,
    pub funds: Option<i64>,
    pub rate: Option<String>,
    pub now: Now,
    pub step: Step,
    pub steps: Vec<(Day, Fees)>,
    /// The best result first.
    pub channels: Vec<Channel>,
    /// Fees no listed channel explains.
    pub other: Fees,
}

impl Report {
    /// `None` until a sync stored what the report needs.
    pub fn parse(v: &Value) -> Option<Report> {
        let now = v.get("now").filter(|now| now.is_object())?;
        let summary = &v["summary"];
        let mut channels: Vec<Channel> = v["channels"]
            .as_array()
            .map(|rows| rows.iter().map(Channel::parse).collect())
            .unwrap_or_default();
        channels.sort_by_key(|c| {
            (
                std::cmp::Reverse(c.fees.result),
                std::cmp::Reverse(c.size_sat),
            )
        });
        Some(Report {
            covered: summary.is_object(),
            total: Fees::parse(summary),
            funds: int(summary, "averageFundsMsat"),
            rate: summary["yearlyRatePercent"].as_str().map(str::to_owned),
            now: Now {
                in_channels: int(now, "inChannelsMsat").unwrap_or(0),
                onchain: int(now, "onchainMsat"),
                send: int(now, "sendMsat"),
                receive: int(now, "receiveMsat"),
                open: int(now, "openChannels").unwrap_or(0) as usize,
                connected: int(now, "connectedChannels").unwrap_or(0) as usize,
            },
            step: match v["series"]["step"].as_str() {
                Some("day") => Step::Day,
                Some("week") => Step::Week,
                Some("quarter") => Step::Quarter,
                _ => Step::Month,
            },
            steps: v["series"]["rows"]
                .as_array()
                .map(|rows| {
                    rows.iter()
                        .filter_map(|r| Some((Day::parse(r["start"].as_str()?)?, Fees::parse(r))))
                        .collect()
                })
                .unwrap_or_default(),
            channels,
            other: Fees::parse(&v["unattributed"]),
        })
    }
    pub fn channel(&self, id: &str) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id == id)
    }
}

/// One read of the book, asked once for `key`; its last answer stays drawn while a newer one
/// is under way, and a slow answer to an older question is dropped.
pub struct Asked<K, T> {
    pub read: Read<T>,
    ticket: Option<Ticket>,
    key: Option<K>,
}

impl<K, T> Default for Asked<K, T> {
    fn default() -> Self {
        Asked {
            read: Read::Loading,
            ticket: None,
            key: None,
        }
    }
}

impl<K, T> Asked<K, T> {
    fn answered(&mut self, r: &Reply, parse: impl FnOnce(&Value) -> T) {
        self.ticket = None;
        self.read = match &r.error {
            Some(e) => Read::Failed(e.clone()),
            None => Read::Ready(parse(&r.data)),
        };
    }
}

/// What the page's reads depend on: the node, the range and the book's refresh cycle.
#[derive(Default)]
pub struct Card {
    pub range: Range,
    pub report: Asked<(String, Range, u64), Option<Report>>,
    pub activity: Asked<(String, u64), Vec<Value>>,
}

/// Every frame on a node's page: read once for this node, range and book state.
pub fn poll(app: &mut App, c: &Conn) -> bool {
    let generation = app.book_generation;
    let mut asked = false;
    let want = (c.id.clone(), app.wallets.node.result.range, generation);
    if app.wallets.node.result.report.key.as_ref() != Some(&want) {
        let mut args = json!({ "connection": c.id });
        let today = (crate::format::now_secs() / 86_400.0) as i64;
        if let Some(start) = want.1.start(today) {
            args["start"] = json!(start);
        }
        let ticket = app.send_ticket("ui.reports.lightning_profitability", args, TAG);
        let read = &mut app.wallets.node.result.report;
        (read.ticket, read.key) = (Some(ticket), Some(want));
        asked = true;
    }
    let want = (c.id.clone(), generation);
    if app.wallets.node.result.activity.key.as_ref() != Some(&want) {
        let args = json!({ "wallet": c.id, "limit": super::overview::MOST });
        let ticket = app.send_ticket("ui.transactions.list", args, ACTIVITY_TAG);
        let read = &mut app.wallets.node.result.activity;
        (read.ticket, read.key) = (Some(ticket), Some(want));
        asked = true;
    }
    asked
}

/// Read again although nothing the reads depend on changed: the node was just synced.
pub fn stale(app: &mut App) {
    let card = &mut app.wallets.node.result;
    (card.report.key, card.activity.key) = (None, None);
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    let card = &app.wallets.node.result;
    let ticket = match tag {
        TAG => &card.report.ticket,
        _ => &card.activity.ticket,
    };
    if !ticket.as_ref().is_some_and(|t| t.answers(app)) {
        return;
    }
    let card = &mut app.wallets.node.result;
    if tag == TAG {
        card.report.answered(r, Report::parse);
    } else {
        (card.activity).answered(r, |data| {
            data["txs"].as_array().cloned().unwrap_or_default()
        });
    }
}

fn int(v: &Value, key: &str) -> Option<i64> {
    v.get(key).and_then(Value::as_i64)
}

/// Headless: `report` as if the read for the page's node had answered.
pub fn show(app: &mut App, id: &str, report: &Value) {
    let generation = app.book_generation;
    let card = &mut app.wallets.node.result;
    card.report.read = Read::Ready(Report::parse(report));
    card.report.key = Some((id.to_owned(), card.range, generation));
}

/// A SYNTHETIC result for headless scenes: three open channels, one of them offline, one
/// closed at a loss, and an opening fee the node has no record of. Every name is invented.
pub fn synthetic() -> Value {
    let channel = |name: [&str; 2],
                   size: i64,
                   by: &str,
                   now: Option<(i64, i64, bool)>,
                   fees: [i64; 4]| {
        json!({
            "id": name[1], "shortChannelId": name[1], "peer": name[0], "capacitySat": size,
            "openedBy": by, "openedAt": "2026-02-11T09:00:00Z", "state": if now.is_none() { "closed" } else { "open" },
            "sendMsat": now.map(|n| n.0 * 1000), "receiveMsat": now.map(|n| n.1 * 1000),
            "connected": now.map(|n| n.2),
            "routingIncomeMsat": fees[0], "rebalanceFeesMsat": fees[1], "onchainFeesMsat": fees[2],
            "resultMsat": fees[0] - fees[1] - fees[2], "unknownOnchainFees": fees[3],
        })
    };
    let month = |m: i64, fees: [i64; 3]| {
        json!({
            "start": format!("2026-{m:02}-01T00:00:00Z"), "routingIncomeMsat": fees[0],
            "rebalanceFeesMsat": fees[1], "onchainFeesMsat": fees[2],
            "resultMsat": fees[0] - fees[1] - fees[2], "unknownOnchainFees": 0,
        })
    };
    json!({
        "summary": {
            "routingIncomeMsat": 289_788_184i64, "rebalanceFeesMsat": 6_094_000, "onchainFeesMsat": 8_354_000,
            "resultMsat": 275_340_184i64, "paymentFeesMsat": 721_000, "unknownOnchainFees": 1,
            "averageFundsMsat": 24_310_176_290i64, "yearlyRatePercent": "2.98",
        },
        "now": {
            "inChannelsMsat": 16_402_811_000i64, "onchainMsat": 3_250_000_000i64, "sendMsat": 12_350_000_000i64,
            "receiveMsat": 7_250_000_000i64, "openChannels": 3, "connectedChannels": 2,
        },
        "series": {"step": "month", "rows": [
            month(2, [18_000_000, 0, 1_726_000]), month(3, [52_000_000, 1_200_000, 0]), month(4, [71_500_000, 2_900_000, 6_628_000]),
            month(5, [44_000_000, 0, 0]), month(6, [61_288_184, 1_994_000, 0]), month(7, [43_000_000, 0, 0]),
        ]},
        "channels": [
            channel(["regtest-peer-alpha", "101x1x0"], 20_000_000, "you", Some((12_350_000, 7_250_000, true)), [288_184_643, 6_094_000, 1_726_000, 0]),
            channel(["", "140x2x1"], 5_000_000, "you", Some((0, 4_950_000, true)), [0, 0, 0, 1]),
            channel(["regtest-peer-gamma", "188x1x0"], 4_000_000, "peer", Some((3_100_000, 820_000, false)), [0, 0, 0, 0]),
            channel(["regtest-peer-retired", "55x3x0"], 5_000_000, "you", None, [1_603_541, 0, 6_628_000, 0]),
        ],
        "unattributed": {"routingIncomeMsat": 0, "rebalanceFeesMsat": 0, "onchainFeesMsat": 0},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_range_starts_so_that_today_is_its_last_day() {
        // 2026-03-01.
        let today = 20_513;
        let start = |range: Range| range.start(today);
        assert_eq!(start(Range::Month).as_deref(), Some("2026-01-31"));
        assert_eq!(start(Range::ThisYear).as_deref(), Some("2026-01-01"));
        assert_eq!(start(Range::Year).as_deref(), Some("2025-03-02"));
        assert_eq!(start(Range::All), None);
    }

    /// The page asks once per node, range and refresh cycle, and only its latest question is
    /// answered: a slow answer for another range never lands on the one shown.
    #[test]
    fn only_the_latest_range_is_shown() {
        use crate::app::tests::{answer, drop_answers, quiet_app};
        let mut app = quiet_app();
        let conn = Conn {
            id: "node".into(),
            ..Conn::default()
        };
        let asked = |app: &App| {
            app.pending
                .iter()
                .filter(|(_, asked)| asked.0 == TAG)
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>()
        };
        assert!(poll(&mut app, &conn));
        assert!(!poll(&mut app, &conn));
        let year = asked(&app);
        app.wallets.node.result.range = Range::All;
        assert!(poll(&mut app, &conn));
        let all: Vec<_> = asked(&app)
            .into_iter()
            .filter(|id| !year.contains(id))
            .collect();
        drop_answers(&mut app);
        for (id, result) in [(&all[0], 2), (&year[0], 1)] {
            let kind = "ui.reports.lightning_profitability";
            let report = json!({"now": {}, "summary": {"resultMsat": result}});
            answer(&mut app, id, kind, report);
        }
        app.pump();
        let shown = app.wallets.node.result.report.read.ready().unwrap();
        assert_eq!(shown.as_ref().unwrap().total.result, 2);
        stale(&mut app);
        assert!(poll(&mut app, &conn));
    }
}
