//! Chart tool strings, backed by `overview:chartTools.*`.

use crate::i18n::{t, tr};

pub fn reset_zoom() -> String {
    t("overview:chartTools.resetZoom")
}
pub fn tools_group() -> String {
    t("overview:chartTools.toolsGroup")
}
pub fn crosshair() -> String {
    t("overview:chartTools.crosshair")
}
pub fn measure() -> String {
    t("overview:chartTools.measure")
}
pub fn measure_shortcut() -> String {
    t("overview:chartTools.measureShortcut")
}
pub fn percent_chip() -> String {
    "%".to_owned()
}
pub fn percent_title() -> String {
    t("overview:chartTools.percentTitle")
}
pub fn plot_label() -> String {
    t("overview:chartTools.plotLabel")
}
pub fn plot_keys() -> String {
    t("overview:chartTools.plotKeys")
}
pub fn days(n: i64) -> String {
    let count = n.to_string();
    tr("overview:chartTools.days", &[("count", &count)])
}
pub fn measure_balance() -> String {
    t("overview:chartTools.measureBalance")
}
pub fn measure_value() -> String {
    t("overview:chartTools.measureValue")
}
pub fn measure_hint() -> String {
    t("overview:chartTools.measureHint")
}
/// The brush handles' accessible names (Recharts names them "Min value: undefined, …").
pub fn brush_start() -> String {
    t("overview:chartTools.brushStart")
}
pub fn brush_end() -> String {
    t("overview:chartTools.brushEnd")
}
pub fn brush_window() -> String {
    t("overview:chartTools.brushWindow")
}
