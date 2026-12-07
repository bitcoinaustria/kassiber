//! Export dialog strings, backed by `transactions:exportDialog.*`.

use crate::i18n::{t, tc, tr};

/// `992 rows · 23 columns · Excel workbook`'s middle part.
pub fn columns(n: usize) -> String {
    tc("transactions:exportDialog.columns", n, &[])
}

pub fn show_all_columns() -> String {
    t("transactions:exportDialog.showAllColumns")
}

pub fn show_summary() -> String {
    t("transactions:exportDialog.showSummary")
}

pub fn value() -> String {
    t("transactions:exportDialog.value")
}

pub fn wallet() -> String {
    t("transactions:exportDialog.wallet")
}

pub fn direction() -> String {
    t("transactions:exportDialog.direction")
}

pub fn reference() -> String {
    t("transactions:exportDialog.reference")
}

pub fn summary_table() -> String {
    t("transactions:exportDialog.summaryTable")
}

pub fn edit_wallets() -> String {
    t("transactions:exportDialog.editWallets")
}

pub fn timezone_of(zone: &str) -> String {
    tr("transactions:exportDialog.timezoneOf", &[("zone", zone)])
}

pub fn invalid_range() -> String {
    t("transactions:exportDialog.invalidRange")
}

pub fn first_rows(n: usize) -> String {
    let f = crate::format::count(n);
    tr("transactions:exportDialog.firstRows", &[("count", &f)])
}
