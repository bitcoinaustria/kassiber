//! Kassiber's PDF renderers. They receive finished report models: no tax,
//! journal or custody decision is made here.
//!
//! `engine` lays out the shared report design with a sealed Typst world.
pub mod engine;

/// Shared by the PDF template and the workbook styles.
pub mod palette {
    pub const ORANGE: &str = "#F7931A";
    pub(crate) const PRINT_INK: &str = "#18181B";
    pub(crate) const PRINT_MUTED: &str = "#58585F";
    pub(crate) const PRINT_HEADER: &str = "#F4F4F5";
    pub(crate) const PRINT_TOTAL: &str = "#FFF6E9";
    pub const NAVY: &str = "#132C48";
    pub const BLUE: &str = "#2354B8";
    pub const TEAL: &str = "#007569";
    pub const VIOLET: &str = "#7041AE";
    pub const AMBER: &str = "#974407";
    pub const ALERT: &str = "#C8102E";
    pub const MUTED: &str = "#526174";
    pub const HEADER: &str = "#EDF3FA";
    pub const TOTAL: &str = "#E3F5EF";
    pub const WARNING: &str = "#FFF4E1";
}
