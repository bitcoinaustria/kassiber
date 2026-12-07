//! The home screen's own copy, backed by `overview:widgets.grid.*`.

use super::model::Size;
use crate::i18n::{t, tr};

pub fn stats_title() -> String {
    t("overview:widgets.grid.statsTitle")
}
pub fn grid_aria() -> String {
    t("overview:widgets.grid.gridAria")
}
pub fn edit() -> String {
    t("overview:widgets.grid.edit")
}
pub fn edit_home() -> String {
    t("overview:widgets.grid.editHome")
}
pub fn editing() -> String {
    t("overview:widgets.grid.editing")
}
pub fn edit_done() -> String {
    t("overview:widgets.grid.editDone")
}
pub fn add_widget() -> String {
    t("overview:widgets.grid.addWidget")
}
pub fn add_widget_more() -> String {
    t("overview:widgets.grid.addWidgetMore")
}
pub fn change_size() -> String {
    t("overview:widgets.grid.changeSize")
}
pub fn reset() -> String {
    t("overview:widgets.grid.reset")
}
pub fn reset_done() -> String {
    t("overview:widgets.grid.resetDone")
}
pub fn size_label() -> String {
    t("overview:widgets.grid.sizeLabel")
}
pub fn size(s: Size) -> String {
    t(match s {
        Size::Small => "overview:widgets.grid.size.small",
        Size::Medium => "overview:widgets.grid.size.medium",
        Size::Large => "overview:widgets.grid.size.large",
        Size::XLarge => "overview:widgets.grid.size.xlarge",
    })
}
pub fn remove() -> String {
    t("overview:widgets.grid.remove")
}
pub fn remove_named(name: &str) -> String {
    tr("overview:widgets.grid.removeNamed", &[("name", name)])
}
pub fn removed(name: &str) -> String {
    tr("overview:widgets.grid.removed", &[("name", name)])
}
pub fn added(name: &str, size: Size) -> String {
    let sz = self::size(size);
    tr(
        "overview:widgets.grid.added",
        &[("name", name), ("size", &sz)],
    )
}
pub fn moved(name: &str, pos: usize, of: usize) -> String {
    let pos_s = pos.to_string();
    let of_s = of.to_string();
    tr(
        "overview:widgets.grid.moved",
        &[("name", name), ("pos", &pos_s), ("of", &of_s)],
    )
}
pub fn sized(name: &str, size: Size) -> String {
    let sz = self::size(size);
    tr(
        "overview:widgets.grid.sized",
        &[("name", name), ("size", &sz)],
    )
}
pub fn one_size(name: &str) -> String {
    tr("overview:widgets.grid.oneSize", &[("name", name)])
}
pub fn edge(name: &str) -> String {
    tr("overview:widgets.grid.edge", &[("name", name)])
}
/// A tile's name in edit mode: what it is, its size and its place.
pub fn tile(name: &str, size: Size, pos: usize, of: usize) -> String {
    let sz = self::size(size);
    let pos_s = pos.to_string();
    let of_s = of.to_string();
    tr(
        "overview:widgets.grid.tile",
        &[
            ("name", name),
            ("size", &sz),
            ("pos", &pos_s),
            ("of", &of_s),
        ],
    )
}
pub fn keys() -> String {
    t("overview:widgets.grid.keys")
}
pub fn size_of(name: &str, size: Size) -> String {
    let sz = self::size(size);
    tr(
        "overview:widgets.grid.sizeOf",
        &[("name", name), ("size", &sz)],
    )
}
pub fn gallery_title() -> String {
    t("overview:widgets.grid.galleryTitle")
}
pub fn gallery_hint() -> String {
    t("overview:widgets.grid.galleryHint")
}
pub fn on_home() -> String {
    t("overview:widgets.grid.onHome")
}
pub fn preview_of(name: &str, size: Size) -> String {
    let sz = self::size(size);
    tr(
        "overview:widgets.grid.previewOf",
        &[("name", name), ("size", &sz)],
    )
}
pub fn empty_home() -> String {
    t("overview:widgets.grid.emptyHome")
}
pub fn flows_empty() -> String {
    t("overview:widgets.grid.flowsEmpty")
}
pub fn open_named(name: &str, action: &str) -> String {
    format!("{name}: {action}")
}
pub fn description(id: super::model::WidgetId) -> String {
    use super::model::WidgetId as W;
    match id {
        W::Stats => t("overview:widgets.grid.desc.stats"),
        W::Chart => t("overview:widgets.grid.desc.chart"),
        W::Recent => t("overview:widgets.grid.desc.recent"),
        W::Holdings => t("overview:widgets.grid.desc.holdings"),
        W::TaxYear => t("overview:widgets.grid.desc.taxYear"),
        W::Flows => t("overview:widgets.grid.desc.flows"),
        W::Assets => t("overview:widgets.grid.desc.assets"),
        W::Attention => crate::overview::attention::description(),
        W::Age => crate::overview::age::description(),
        W::Goal => crate::overview::goal::description(),
    }
}
pub fn clear_goal() -> String {
    t("overview:widgets.grid.clearGoal")
}
