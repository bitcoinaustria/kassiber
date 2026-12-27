//! Resolve a recognized file to its name and artwork in Wallets & sources.
use crate::app::App;
use crate::overview::add_connection::Source;
use crate::overview::catalog::SOURCES;
use crate::wallets::add;

/// The sources a file can be set up with (dev-only ones need developer tools).
pub(super) fn available(app: &App) -> impl Iterator<Item = &'static Source> + use<> {
    let early = app.prefs.developer_tools;
    let shown = SOURCES.iter().filter(move |s| early || !s.dev_only);
    shown.filter(|s| !add::meta::history_only(s.id))
}

/// The entry that stands for `src` in the list: an exchange has one, for its key and its files.
pub(super) fn entry_of(src: &'static Source) -> &'static Source {
    let id = add::meta::listed_under(src.id);
    let entry = id.and_then(|id| SOURCES.iter().find(|s| s.id == id));
    entry.unwrap_or(src)
}
