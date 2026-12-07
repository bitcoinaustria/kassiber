//! Transfer route card strings, backed by `transactions:graph.route.*`.

use crate::i18n::{t, tc, tr};

/// The gap node between two linked transactions.
pub fn not_recorded() -> String {
    t("transactions:graph.route.notRecorded")
}

/// The gap node's hover help.
pub fn not_recorded_help() -> String {
    t("transactions:graph.route.notRecordedHelp")
}

/// Under an owner-made link: what the link is.
pub fn owner_caveat() -> String {
    t("transactions:graph.route.ownerCaveat")
}

/// The leg pills' group name: they pick which leg the graph below shows.
pub fn graph_of() -> String {
    t("transactions:graph.route.graphOf")
}

/// Hover help on the leg pill not drawn: pressing it draws that leg's graph.
pub fn show_graph() -> String {
    t("transactions:graph.route.showGraph")
}

/// "3 days later": the time from the send to the receipt.
pub fn later(secs: f64) -> String {
    let d = duration(secs);
    tr("transactions:graph.route.later", &[("duration", &d)])
}

/// A coarse duration: minutes, hours, days, months or years.
pub fn duration(secs: f64) -> String {
    let secs = secs.max(0.0);
    let (n, key) = if secs < 3600.0 {
        (
            (secs / 60.0).round().max(1.0),
            "transactions:graph.route.minutes",
        )
    } else if secs < 86_400.0 {
        ((secs / 3600.0).floor(), "transactions:graph.route.hours")
    } else if secs < 60.0 * 86_400.0 {
        ((secs / 86_400.0).floor(), "transactions:graph.route.days")
    } else if secs < 730.0 * 86_400.0 {
        (
            (secs / (30.44 * 86_400.0)).floor(),
            "transactions:graph.route.months",
        )
    } else {
        (
            (secs / (365.25 * 86_400.0)).floor(),
            "transactions:graph.route.years",
        )
    };
    tc(key, n as usize, &[])
}

#[cfg(test)]
mod tests {
    use super::duration;

    #[test]
    fn durations_are_coarse() {
        assert_eq!(duration(30.0), "1 min");
        assert_eq!(duration(68.0 * 60.0), "1 hour");
        assert_eq!(duration(3.0 * 86_400.0 + 5.0), "3 days");
        assert_eq!(duration(208.0 * 86_400.0), "6 months");
        assert_eq!(duration(800.0 * 86_400.0), "2 years");
    }
}
