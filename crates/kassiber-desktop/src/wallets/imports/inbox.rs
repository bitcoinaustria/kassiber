//! Local inspection, reviewed batch application and single-file setup. Only numbered results appear on screen. For an explicit
//! selection the daemon checks the original bytes again before opening file setup.
use std::path::PathBuf;
use std::sync::Arc;

use rune::{Cx, El, FileDialogOptions, Tx, col, row, text};
use serde::Deserialize;
use serde_json::json;

use super::{items, meta};
use crate::app::{App, Reply, Ticket};
use crate::i18n::{t, tc, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{
    button::{Size, Variant, button},
    ic,
    reveal::Reveal,
    tag,
};

mod batch;

const KIND: &str = "ui.wallets.inbox_preview";
const SELECT: &str = "ui.wallets.inbox_select";
const TAG: &str = "wallets.inbox.preview";
const PAGE: usize = 6;

#[derive(Default)]
pub(super) struct State {
    picker: Option<Arc<()>>,
    ticket: Option<Ticket>,
    paths: Vec<String>,
    selecting: Option<usize>,
    preview: Option<Preview>,
    page: usize,
    show_alternatives: bool,
    show_details: bool,
    completed: Vec<usize>,
    plan: Option<batch::Plan>,
    plan_scope: Option<serde_json::Value>,
    receipt: Option<batch::Receipt>,
    pub(super) applying: Option<Ticket>,
    failed: bool,
    hover: bool,
}

#[derive(Deserialize)]
struct Preview {
    files: Vec<Item>,
    truncated: bool,
}

#[derive(Deserialize)]
struct Item {
    index: usize,
    format: String,
    status: String,
    reason: String,
    duplicate_of: Option<usize>,
    suggested_source: Option<usize>,
    #[serde(default)]
    suggested_sources: Vec<usize>,
    #[serde(default)]
    export_group: Vec<usize>,
    rows: Option<usize>,
    coverage: Option<Coverage>,
    digest: Option<String>,
    #[serde(default)]
    overlaps: Vec<Overlap>,
}

#[derive(Deserialize)]
struct Coverage {
    first_date: String,
    last_date: String,
    asset_count: usize,
}

#[derive(Deserialize)]
struct Overlap {
    index: usize,
    matches: usize,
    conflicts: usize,
    #[serde(default)]
    reasons: Vec<String>,
}

fn active(app: &App) -> bool {
    app.route.path() == "/imports"
        && !app.locked
        && !app.switching()
        && !app.ov.add_open
        && !crate::wallets::add::submitting(app)
        && !app.shell.settings_open
        && !app.prefs.hide_shares()
}

impl State {
    pub(super) fn reviewing(&self) -> bool {
        self.plan.is_some()
    }

    pub(super) fn title(&self) -> String {
        t(if self.reviewing() || self.applying.is_some() {
            "connections:inbox.batch.plan"
        } else {
            "connections:inbox.title"
        })
    }

    pub(super) fn previewing(&self) -> bool {
        self.preview.is_some() || self.applying.is_some()
    }
    fn busy(&self) -> bool {
        self.picker.is_some() || self.ticket.is_some() || self.applying.is_some()
    }
    fn has_selection(&self) -> bool {
        self.busy() || self.preview.is_some() || self.failed
    }
}

pub(super) fn dismiss(app: &mut App) -> bool {
    if app.route.path() != "/imports" || !app.wallets.imports.inbox.has_selection() {
        return false;
    }
    let inbox = &mut app.wallets.imports.inbox;
    if inbox.applying.is_none() && inbox.plan.take().is_none() {
        *inbox = State::default();
    }
    true
}

fn inspect(app: &mut App, paths: &[PathBuf]) {
    if !active(app) || app.wallets.imports.inbox.busy() || paths.is_empty() {
        return;
    }
    // Never use lossy conversion for a path. It could name another file.
    let paths = paths
        .iter()
        .map(|p| p.to_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>();
    app.wallets.imports.inbox = State::default();
    if let Some(paths) = paths {
        let ticket = app.send_ticket(KIND, json!({"paths": paths}), TAG);
        app.wallets.imports.inbox.paths = paths;
        app.wallets.imports.inbox.ticket = Some(ticket);
    } else {
        app.wallets.imports.inbox.failed = true;
    }
}

fn picked(app: &mut App, token: Arc<()>, selection: rune::FileDialogFilesResult) {
    if !app
        .wallets
        .imports
        .inbox
        .picker
        .as_ref()
        .is_some_and(|p| Arc::ptr_eq(p, &token))
    {
        return;
    }
    app.wallets.imports.inbox.picker = None;
    if active(app) {
        match selection {
            Ok(Some(paths)) => inspect(app, &paths),
            Ok(None) => (),
            Err(_) => app.wallets.imports.inbox.failed = true,
        }
    }
}

fn pick(app: &mut App, tx: &mut Tx, folder: bool) {
    if !active(app) || app.wallets.imports.inbox.busy() {
        return;
    }
    let token = Arc::new(());
    app.wallets.imports.inbox.picker = Some(token.clone());
    let opts = FileDialogOptions {
        title: t(if folder {
            "connections:inbox.folder"
        } else {
            "connections:inbox.files"
        }),
        ..Default::default()
    };
    if folder {
        tx.open_folder(opts, move |a: &mut App, answer, _: &mut Tx| {
            picked(a, token, answer.map(|one| one.map(|p| vec![p])))
        });
    } else {
        tx.open_files(opts, move |a: &mut App, answer, _: &mut Tx| {
            picked(a, token, answer)
        });
    }
}

fn setup(app: &mut App, index: usize) {
    let inbox = &app.wallets.imports.inbox;
    if !active(app) || inbox.busy() || inbox.plan.is_some() {
        return;
    }
    let Some(item) = inbox
        .preview
        .as_ref()
        .and_then(|p| p.files.iter().find(|f| f.index == index))
    else {
        return;
    };
    if inbox.completed.contains(&index) {
        return;
    }
    if !item.actionable(app) {
        return;
    }
    if item.format == "sparrow_wallet" {
        crate::wallets::add::open_sparrow_export(app);
        return;
    }
    let Some(digest) = item.binding() else {
        let Some(src) = source(app, &item.format) else {
            return;
        };
        if item.status != "needs_input" {
            return;
        }
        let public_wallet = item.format == "wallet_material";
        super::select(app, src.id);
        if public_wallet {
            app.wallets.add.form.sync_after = false;
        }
        return;
    };
    if inbox.paths.is_empty() || (!item.bank() && source(app, &item.format).is_none()) {
        return;
    }
    let args = json!({"paths":inbox.paths,"index":index,"digest":digest,"expected_scope":app.expected_scope()});
    let ticket = app.send_ticket(SELECT, args, TAG);
    let inbox = &mut app.wallets.imports.inbox;
    inbox.ticket = Some(ticket);
    inbox.selecting = Some(index);
    inbox.failed = false;
}

impl Item {
    fn binding(&self) -> Option<&str> {
        if self.bank()
            || self.public_export()
            || matches!(
                self.format.as_str(),
                "bitstamp_csv"
                    | "bitvavo_csv"
                    | "binance_history_csv"
                    | "bitcoinde_csv"
                    | "bitfinex_csv"
                    | "ledgerlive_csv"
                    | "cointracking_csv"
                    | "blockpit_csv"
            ) && self.status == "ready"
                && matches!(self.reason.as_str(), "recognized" | "crypto_history")
        {
            self.digest.as_deref().filter(|d| !d.is_empty())
        } else {
            None
        }
    }
}

fn selected(app: &mut App, index: usize, r: &Reply) -> Option<()> {
    if r.error.is_some() || r.kind != SELECT {
        return None;
    }
    let format = r.data["source_format"].as_str()?;
    let item = app
        .wallets
        .imports
        .inbox
        .preview
        .as_ref()?
        .files
        .iter()
        .find(|f| f.index == index)?;
    if item.binding().is_none() || item.format != format {
        return None;
    }
    if (item.bank() || item.public_export()) && app.prefs.hide_sensitive() {
        return None;
    }
    if item.public_export() {
        let public = r.data["wallet_material"]
            .as_str()
            .filter(|s| !s.is_empty())?;
        let src = source(app, format)?;
        super::select(app, src.id);
        app.wallets.add.form.sync_after = false;
        crate::wallets::add::accept_export(app, public.to_owned());
        return Some(());
    }
    if item.bank() {
        crate::review::open_statement(app, &r.data["payment_rows"]);
        return Some(());
    }
    let src = source(app, format)?;
    let path = r.data["source_file"].as_str()?;
    if !std::path::Path::new(path).is_absolute() || path.trim() != path {
        return None;
    }
    let token = r.data["preview_token"].as_str().filter(|s| !s.is_empty())?;
    let crypto_history = item.reason == "crypto_history";
    use crate::wallets::{add::InboxTarget, assets::model::Scope};
    let hidden = app.prefs.hide_sensitive();
    if crypto_history && hidden {
        return None;
    }
    // A narrow match needs its own wallet change. Ambiguity must never
    // turn into an offer to create a new wallet by default.
    let id = |name: &str| {
        r.data[name]
            .as_str()
            .filter(|id| !hidden && !id.is_empty() && *id != "__new__")
    };
    let matched = id("suggested_wallet").filter(|_| {
        matches!(
            r.data["match_reason"].as_str(),
            Some("same_file" | "provider_id" | "same_export_row")
        )
    });
    let narrow = id("scope_wallet").filter(|_| crypto_history);
    let mut target = InboxTarget::default();
    if let Some(candidates) = r.data.get("scope_candidates") {
        if !crypto_history {
            return None;
        }
        for item in candidates.as_array()? {
            let id = item["id"]
                .as_str()
                .filter(|s| !s.is_empty() && *s != "__new__")?;
            let scope = if item["needs_scope"].as_bool()? {
                Scope::Bitcoin
            } else {
                Scope::Crypto
            };
            if target.scopes.insert(id.to_owned(), scope).is_some() {
                return None;
            }
        }
        if narrow.is_some_and(|id| target.scopes.get(id) != Some(&Scope::Bitcoin))
            || matched.is_some_and(|id| target.scopes.get(id) != Some(&Scope::Crypto))
        {
            return None;
        }
    } else if crypto_history {
        if let Some(id) = narrow {
            target.scopes.insert(id.into(), Scope::Bitcoin);
        } else if let Some(id) = matched {
            target.scopes.insert(id.into(), Scope::Crypto);
        }
    }
    target.review = r.data.get("review_target").is_some()
        || (r.data.get("suggested_wallet").is_some()
            && (matched.is_none() || r.data.get("scope_wallet").is_some()))
        || (r.data.get("scope_wallet").is_some() && narrow.is_none())
        || (matched.is_none() && narrow.is_none() && !target.scopes.is_empty());
    let destination = if target.review {
        ""
    } else {
        narrow.or(matched).unwrap_or_default()
    };
    if crypto_history && destination.is_empty() && !target.review {
        super::select(app, src.id);
    } else {
        app.wallets.imports.category = Some(src.category);
        crate::wallets::add::open_history_on(app, destination.to_owned(), Some(src));
    }
    let form = &mut app.wallets.add.form;
    form.source_file = rune::TextEdit::new(path);
    form.inbox_file = Some(crate::wallets::add::InboxFile {
        index,
        crypto_history,
        token: token.to_owned(),
        target,
    });
    Some(())
}

pub(super) fn reply(app: &mut App, tag: &str, r: &Reply) {
    if batch::reply(app, tag, r) {
        return;
    }
    if tag != TAG
        || !app
            .wallets
            .imports
            .inbox
            .ticket
            .as_ref()
            .is_some_and(|t| t.answers(app))
    {
        return;
    }
    app.wallets.imports.inbox.ticket = None;
    if !active(app) {
        app.wallets.imports.inbox = State::default();
        return;
    }
    if let Some(index) = app.wallets.imports.inbox.selecting.take() {
        app.wallets.imports.inbox.failed = selected(app, index, r).is_none();
        return;
    }
    let inbox = &mut app.wallets.imports.inbox;
    if r.error.is_none() && r.kind == KIND {
        inbox.preview = Preview::deserialize(&r.data).ok();
    }
    inbox.failed = inbox.preview.is_none();
    if !inbox
        .preview
        .as_ref()
        .is_some_and(|p| p.files.iter().any(|f| f.binding().is_some()))
    {
        inbox.paths.clear();
    }
}

/// Resolve only through the user's available catalog. A status or format sent by the daemon
/// can never select an arbitrary action or a network source.
fn source(app: &App, format: &str) -> Option<&'static crate::overview::add_connection::Source> {
    items(app).into_iter().find(|src| {
        !src.planned
            && match format {
                "wallet_material" => src.id == "descriptor",
                "sparrow_wallet" => src.id == "sparrow",
                "bip329" => src.id == "bip329",
                "coinosv3_csv" => src.id == "coinos",
                _ => meta(src.id).source_format == Some(format),
            }
    })
}

fn reason(item: &Item) -> String {
    if let ("duplicate", Some(first)) = (item.status.as_str(), item.duplicate_of) {
        return tr(
            if item.reason == "same_descriptor" {
                "connections:inbox.sameWallet"
            } else {
                "connections:inbox.identical"
            },
            &[("index", &first.to_string())],
        );
    }
    t(match item.reason.as_str() {
        "recognized" => "connections:inbox.recognized",
        "crypto_history" => "connections:inbox.assets",
        "review_rows" => "connections:inbox.reviewRows",
        "public_only" => "connections:inbox.publicOnly",
        "unlock_sparrow" => "connections:inbox.unlockSparrow",
        "check_sparrow" => "connections:inbox.checkSparrow",
        "setup_wallet" if item.public_export() => "connections:inbox.public",
        "setup_wallet" => "connections:inbox.wallet",
        "match_labels" => "connections:inbox.labels",
        "review_evidence" if matches!(item.format.as_str(), "bank_csv" | "camt053") => {
            "connections:inbox.bank"
        }
        "review_evidence" => "connections:inbox.evidence",
        "map_columns" => "connections:inbox.columns",
        "choose_timezone" => "connections:inbox.timezone",
        "ambiguous" => "connections:inbox.ambiguous",
        "private_material" | "opaque_backup" => "connections:inbox.private",
        "unsupported_archive" => "connections:inbox.archive",
        "unreadable" | "unsafe_path" => "connections:inbox.unreadable",
        "limit" => "connections:inbox.limit",
        _ => "connections:inbox.unknown",
    })
}

impl Item {
    fn candidate(&self) -> bool {
        matches!(self.status.as_str(), "ready" | "needs_input")
    }

    fn public_export(&self) -> bool {
        self.status == "needs_input"
            && self.format == "wallet_material"
            && matches!(self.reason.as_str(), "setup_wallet" | "public_only")
            && self.digest.as_ref().is_some_and(|d| !d.is_empty())
    }

    fn actionable(&self, app: &App) -> bool {
        let hidden = app.prefs.hide_sensitive();
        if self.bank() {
            return !hidden && self.binding().is_some();
        }
        if source(app, &self.format).is_none() {
            return false;
        }
        match self.format.as_str() {
            "sparrow_wallet" => {
                !hidden
                    && self.status == "needs_input"
                    && self.digest.is_none()
                    && matches!(self.reason.as_str(), "unlock_sparrow" | "check_sparrow")
            }
            "wallet_material" => {
                self.public_export() && !hidden
                    || self.status == "needs_input"
                        && self.reason == "setup_wallet"
                        && self.digest.is_none()
            }
            _ => self.binding().is_some() || self.status == "needs_input",
        }
    }

    fn alternative(&self) -> bool {
        self.suggested_source.is_some_and(|i| i != self.index)
            || (!self.suggested_sources.is_empty() && !self.suggested_sources.contains(&self.index))
    }

    // Link only the files in the same daemon suggestion, never files that
    // merely share dates or have unresolved overlaps. Use no path or digest.
    fn suggestion_group(&self, hidden: bool) -> Option<String> {
        if hidden {
            return None;
        }
        let mut sources = if self.export_group.is_empty() {
            self.suggested_sources.clone()
        } else {
            self.export_group.clone()
        };
        if sources.is_empty() {
            sources.push(self.suggested_source?);
        }
        sources.sort_unstable();
        sources.dedup();
        Some(format!("inbox-sources-{sources:?}"))
    }

    fn bank(&self) -> bool {
        self.status == "needs_input"
            && self.reason == "review_evidence"
            && matches!(self.format.as_str(), "bank_csv" | "camt053")
    }
}

impl Coverage {
    fn range(&self) -> Option<(i64, i64)> {
        use crate::format::Day;
        Some((
            Day::parse(&self.first_date)?.epoch_days(),
            Day::parse(&self.last_date)?.epoch_days(),
        ))
    }
}

// One common time scale across all files, including those on other pages.
// Endpoints are observations. The line between them does not imply continuity.
fn period(tk: &Tk, c: &Coverage, bounds: (i64, i64), color: rune::Color) -> El {
    let (a, b) = c.range().unwrap_or(bounds);
    let dates = if c.first_date == c.last_date {
        c.first_date.clone()
    } else {
        format!("{} – {}", c.first_date, c.last_date)
    };
    let endpoint = || crate::ui::dot(tk.r(0.5), color).group_scale(1.35);
    let mut bar = row().w_full().center_y().a11y_hidden();
    for (n, active) in [(a - bounds.0, false), (b - a, true), (bounds.1 - b, false)] {
        if active {
            bar = bar.child(endpoint());
        }
        if n > 0 {
            bar = bar.child(
                rune::el()
                    .grow(n as f32)
                    .h(if active { 3. } else { 1. })
                    .fill(if active { color.alpha(0.65) } else { tk.input })
                    .group_fill(if active { color } else { tk.input }),
            );
            if active {
                bar = bar.child(endpoint());
            }
        }
    }
    col().gap(tk.r(0.5)).child(bar).child(
        text(tc(
            "connections:inbox.coverage",
            c.asset_count,
            &[("dates", &dates)],
        ))
        .font(tk.txs(400.))
        .color(tk.muted_fg)
        .group_color(tk.fg)
        .wrap(),
    )
}

fn file_numbers(files: &[usize]) -> String {
    let mut indices = files
        .iter()
        .take(5)
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    if files.len() > 5 {
        indices.push_str(" …");
    }
    indices
}

fn result_row(app: &App, cx: &Cx<App>, tk: &Tk, item: &Item, bounds: Option<(i64, i64)>) -> El {
    let inbox = &app.wallets.imports.inbox;
    let hidden = app.prefs.hide_sensitive();
    let done = inbox.completed.contains(&item.index);
    let alternative = !hidden && item.alternative();
    let proposed = !hidden
        && (item.suggested_source == Some(item.index)
            || item.suggested_sources.contains(&item.index)
            || item.export_group.contains(&item.index));
    let (label, glyph, ink) = match item.status.as_str() {
        "ready" if done => ("connections:inbox.imported", &I::CIRCLE_CHECK, tk.good.text),
        "ready" if alternative => ("connections:inbox.alternative", &I::COPY, tk.muted_fg),
        "ready" if proposed => (
            "connections:inbox.suggested",
            &I::CIRCLE_CHECK,
            tk.good.text,
        ),
        "ready" if !hidden && !item.overlaps.is_empty() => {
            ("connections:inbox.input", &I::CIRCLE_HELP, tk.warn.text)
        }
        "ready" => ("connections:inbox.ready", &I::CIRCLE_CHECK, tk.good.text),
        _ if item.public_export() => ("connections:inbox.ready", &I::CIRCLE_CHECK, tk.good.text),
        _ => ("connections:inbox.input", &I::CIRCLE_HELP, tk.warn.text),
    };
    let src = source(app, &item.format);
    let number = tr(
        "connections:inbox.number",
        &[("index", &item.index.to_string())],
    );
    let name = match item.format.as_str() {
        "bank_csv" | "camt053" => t("connections:inbox.statement"),
        "document" => t("connections:inbox.document"),
        _ => src.map(|s| s.title()).unwrap_or_else(|| number.clone()),
    };
    let logo = src
        .map(|s| super::artwork(app, cx, tk, s))
        .unwrap_or_else(|| {
            row()
                .center()
                .size(tk.r(2.5), tk.r(2.5))
                .radius(tk.r(0.6))
                .fill(ink.alpha(0.09))
                .child(ic(glyph, tk.r(1.3), ink))
                .a11y_hidden()
        });
    let mut meta = vec![];
    if name != number {
        meta.push(number.clone());
    }
    if !hidden && let Some(n) = item.rows {
        meta.push(tc("connections:inbox.rows", n, &[]));
    }
    let mut source = col()
        .min_w(0.)
        .grow(1.)
        .gap(tk.r(0.2))
        .child(text(name).font(tk.tbase(600.)).color(tk.fg).wrap());
    if !meta.is_empty() {
        source = source.child(
            text(meta.join(" · "))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    let mut line = row()
        .w_full()
        .center_y()
        .flex_wrap()
        .gaps(tk.r(1.), tk.r(0.75))
        .child(
            row()
                .center_y()
                .gap(tk.r(0.75))
                .w(tk.r(13.))
                .shrink()
                .child(logo.a11y_hidden())
                .child(source),
        );
    if let (Some(c), Some(bounds)) = (&item.coverage, bounds) {
        line = line.child(
            period(
                tk,
                c,
                bounds,
                if alternative {
                    tk.muted_fg
                } else if proposed {
                    tk.good.solid
                } else {
                    tk.sky.solid
                },
            )
            .grow(1.)
            .w(tk.r(16.))
            .shrink(),
        );
    }
    let mut info = col()
        .gap(tk.r(0.25))
        .grow(1.)
        .w(tk.r(12.))
        .shrink()
        .child(tag(tk, ink, Some(glyph), t(label)));
    let note = if done {
        None
    } else if !hidden && !item.export_group.is_empty() {
        Some(tr(
            "connections:inbox.exportGroup",
            &[("indices", &file_numbers(&item.export_group))],
        ))
    } else if !hidden && !item.suggested_sources.is_empty() {
        let indices = file_numbers(&item.suggested_sources);
        Some(tr(
            if alternative {
                "connections:inbox.coveredTogether"
            } else {
                "connections:inbox.useTogether"
            },
            &[("indices", &indices)],
        ))
    } else if alternative {
        Some(tr(
            "connections:inbox.covered",
            &[(
                "index",
                &item.suggested_source.unwrap_or_default().to_string(),
            )],
        ))
    } else if proposed {
        Some(tc("connections:inbox.includes", item.overlaps.len(), &[]))
    } else if !hidden && !item.overlaps.is_empty() {
        Some(t("connections:inbox.overlap"))
    } else if item.status != "ready" || item.reason == "crypto_history" {
        Some(reason(item))
    } else {
        None
    };
    if let Some(message) = note {
        info = info.child(
            text(message)
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .group_color(tk.fg)
                .wrap(),
        );
    }
    line = line.child(info);
    let bound = item.binding().is_some();
    if done || inbox.busy() {
        if item.coverage.is_some() && !hidden {
            line = line.child(rune::el().w(tk.r(5.75)).a11y_hidden());
        }
    } else if item.actionable(app) {
        let index = item.index;
        let action = t(if item.bank() {
            "connections:inbox.compare"
        } else if item.format == "sparrow_wallet" {
            "connections:inbox.addDescriptor"
        } else if bound {
            "connections:inbox.review"
        } else {
            "connections:inbox.setup"
        });
        line = line.child(
            button(
                tk,
                format!("imports-setup-{index}"),
                if proposed {
                    Variant::Default
                } else {
                    Variant::Outline
                },
                Size::Sm,
                Some(&I::ARROW_RIGHT),
                &action,
                true,
            )
            .label(format!("{action} · {number}"))
            .on_press(move |a: &mut App| setup(a, index)),
        );
    }
    let mut card = crate::ui::surface(tk)
        .w_full()
        .group_border(tk.sky.solid.alpha(0.55))
        .padding(tk.r(1.))
        .gap(tk.r(0.5))
        .child(line);
    if !hidden && !done && !proposed && !alternative {
        for other in item.overlaps.iter().take(3) {
            let mut summary = tr(
                "connections:inbox.overlapDetail",
                &[
                    ("index", &other.index.to_string()),
                    ("matches", &other.matches.to_string()),
                    ("conflicts", &other.conflicts.to_string()),
                ],
            );
            for reason in &other.reasons {
                let key = match reason.as_str() {
                    "time" => "connections:inbox.timeConflict",
                    "source" => "connections:inbox.sourceConflict",
                    "reference" => "connections:inbox.referenceConflict",
                    "amount" => "connections:inbox.amountConflict",
                    "fee" => "connections:inbox.feeConflict",
                    "currency" => "connections:inbox.currencyConflict",
                    "execution_value" => "connections:inbox.valueConflict",
                    "multiple_records" => "connections:inbox.multipleConflict",
                    "kind" => "connections:inbox.kindConflict",
                    _ => continue,
                };
                summary.push_str(" · ");
                summary.push_str(&t(key));
            }
            card = card.child(text(summary).font(tk.txs(500.)).color(tk.warn.text).wrap());
        }
        if item.overlaps.len() > 3 {
            card = card.child(
                text(tc(
                    "connections:inbox.moreFiles",
                    item.overlaps.len() - 3,
                    &[],
                ))
                .font(tk.txs(500.))
                .color(tk.warn.text)
                .wrap(),
            );
        }
    }
    let host = col().key(format!("inbox-file-{}", item.index)).w_full();
    match item.suggestion_group(hidden) {
        Some(group) => host.reveal_shared(group),
        None => host.reveal_group(),
    }
    .child(card)
}

pub(in crate::wallets) fn completed(app: &mut App, index: usize) {
    let inbox = &mut app.wallets.imports.inbox;
    if inbox.preview.is_some() && !inbox.completed.contains(&index) {
        inbox.completed.push(index);
    }
}

fn results(app: &App, cx: &Cx<App>, tk: &Tk, preview: &Preview) -> El {
    let inbox = &app.wallets.imports.inbox;
    let hidden = app.prefs.hide_sensitive();
    let alternatives = if hidden {
        0
    } else {
        preview.files.iter().filter(|i| i.alternative()).count()
    };
    let mut visible: Vec<_> = preview
        .files
        .iter()
        .filter(|i| i.candidate() && (hidden || inbox.show_alternatives || !i.alternative()))
        .collect();
    visible.sort_by_key(|i| {
        if inbox.completed.contains(&i.index) {
            3
        } else if !hidden && i.alternative() {
            2
        } else if i.binding().is_some() {
            0
        } else {
            1
        }
    });
    let count = visible.len();
    let page = inbox.page.min(count.saturating_sub(1) / PAGE);
    let bounds = (!hidden)
        .then(|| {
            preview
                .files
                .iter()
                .filter_map(|i| i.coverage.as_ref()?.range())
                .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
        })
        .flatten();
    let summary = if preview.files.is_empty() {
        t("connections:inbox.empty")
    } else if count == 0 {
        t("connections:inbox.noSources")
    } else {
        tc("connections:inbox.sources", count, &[])
    };
    let mut header = row()
        .center_y()
        .flex_wrap()
        .justify_between()
        .gap(tk.r(0.5))
        .child(
            text(summary)
                .font(tk.tsm(600.))
                .color(tk.fg)
                .role("status")
                .wrap(),
        );
    if alternatives > 0 {
        let label = if inbox.show_alternatives {
            t("connections:inbox.hideAlternatives")
        } else {
            tc("connections:inbox.showAlternatives", alternatives, &[])
        };
        header = header.child(
            button(
                tk,
                "inbox-alternatives",
                Variant::Outline,
                Size::Sm,
                Some(&I::COPY),
                &label,
                true,
            )
            .on_press(|a: &mut App| {
                let inbox = &mut a.wallets.imports.inbox;
                inbox.show_alternatives = !inbox.show_alternatives;
                inbox.page = 0;
            }),
        );
    }
    if let Some(action) = batch::action(app, tk, preview) {
        header = header.child(action);
    }
    let mut section = col().w_full().gap(tk.r(0.75)).child(header);
    if preview.truncated {
        section = section.child(
            text(t("connections:inbox.truncated"))
                .font(tk.tsm(500.))
                .color(tk.warn.text)
                .wrap(),
        );
    }
    for item in visible.into_iter().skip(page * PAGE).take(PAGE) {
        section = section.child(result_row(app, cx, tk, item, bounds));
    }
    if count > PAGE {
        section = section.child(pager(tk, page, count, false));
    }
    if let Some(details) = filtered_files(tk, preview, inbox.show_details, count == 0) {
        section = section.child(details);
    }
    section
}

fn pager(tk: &Tk, page: usize, count: usize, plan_mode: bool) -> El {
    let pages = count.div_ceil(PAGE);
    let mut controls = row().w_full().center_y().justify_between();
    for (next, key) in [
        (page.checked_sub(1), "connections:inbox.previous"),
        (
            (page + 1 < pages).then_some(page + 1),
            "common:actions.next",
        ),
    ] {
        let b = button(
            tk,
            key,
            Variant::Outline,
            Size::Xs,
            None,
            &t(key),
            next.is_some(),
        );
        controls = controls.child(if let Some(p) = next {
            b.on_press(move |a: &mut App| {
                let st = &mut a.wallets.imports.inbox;
                if plan_mode {
                    if let Some(plan) = &mut st.plan {
                        plan.page = p;
                    }
                } else {
                    st.page = p;
                }
            })
        } else {
            b
        });
        if key == "connections:inbox.previous" {
            controls = controls.child(
                text(tr(
                    "connections:inbox.page",
                    &[
                        ("page", &(page + 1).to_string()),
                        ("total", &pages.to_string()),
                    ],
                ))
                .font(tk.tsm(500.))
                .color(tk.fg),
            );
        }
    }

    controls
}

/// Non-actionable files never consume a result slot. Group identical
/// recovery guidance so even a whole folder of backups needs no decisions.
fn filtered_files(tk: &Tk, preview: &Preview, expanded: bool, empty: bool) -> Option<El> {
    let omitted: Vec<_> = preview.files.iter().filter(|i| !i.candidate()).collect();
    if omitted.is_empty() {
        return None;
    }
    let copies = omitted.iter().filter(|i| i.status == "duplicate").count();
    let mut summary = Vec::new();
    if copies > 0 {
        summary.push(tc("connections:inbox.copies", copies, &[]));
    }
    if copies < omitted.len() {
        summary.push(tc("connections:inbox.omitted", omitted.len() - copies, &[]));
    }
    let mut details = col().w_full().gap(tk.r(0.375));
    if !empty {
        details = details.child(
            row().child(
                button(
                    tk,
                    "inbox-details",
                    Variant::Ghost,
                    Size::Sm,
                    Some(if expanded {
                        &I::CHEVRON_DOWN
                    } else {
                        &I::CHEVRON_RIGHT
                    }),
                    &summary.join(" · "),
                    true,
                )
                .expanded(expanded)
                .on_press(|a: &mut App| {
                    let st = &mut a.wallets.imports.inbox;
                    st.show_details = !st.show_details;
                }),
            ),
        );
    }
    if expanded || empty {
        let mut groups = std::collections::BTreeMap::<String, Vec<String>>::new();
        for item in omitted {
            groups
                .entry(reason(item))
                .or_default()
                .push(item.index.to_string());
        }
        for (message, indices) in groups {
            let files = tc(
                "connections:inbox.indices",
                indices.len(),
                &[("indices", &indices.join(", "))],
            );
            details = details.child(
                text(format!("{files} · {message}"))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .wrap(),
            );
        }
    }
    Some(details.key("inbox-filtered"))
}

pub(super) fn view(app: &App, cx: &Cx<App>, tk: &Tk) -> El {
    let st = &app.wallets.imports.inbox;
    if app.prefs.hide_shares() {
        return text(t("connections:inbox.hidden"))
            .font(tk.tsm(400.))
            .color(tk.muted_fg)
            .wrap();
    }
    if let Some(plan) = batch::view(app, cx, tk) {
        return plan;
    }
    let mut controls = row()
        .key("inbox-actions")
        .center_y()
        .flex_wrap()
        .gaps(tk.r(0.5), tk.r(0.5));
    if !st.busy() {
        controls = controls
            .child(
                button(
                    tk,
                    "inbox-files",
                    Variant::Default,
                    Size::Sm,
                    Some(&I::FILE_UP),
                    &t("connections:inbox.files"),
                    true,
                )
                .on_press(|a: &mut App, tx: &mut Tx| pick(a, tx, false)),
            )
            .child(
                button(
                    tk,
                    "inbox-folder",
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::FOLDER_OPEN),
                    &t("connections:inbox.folder"),
                    true,
                )
                .on_press(|a: &mut App, tx: &mut Tx| pick(a, tx, true)),
            );
    }
    if st.has_selection() {
        controls = controls.child(
            button(
                tk,
                "inbox-clear",
                Variant::Ghost,
                Size::Sm,
                Some(&I::X),
                &t(if st.busy() {
                    "common:actions.cancel"
                } else {
                    "connections:inbox.clear"
                }),
                true,
            )
            .on_press(|a: &mut App| {
                dismiss(a);
            }),
        );
    }
    let compact = st.preview.is_some();
    let mut drop = (if compact {
        row().center_y().flex_wrap().justify_between()
    } else {
        col().items_center()
    })
    .key("inbox-drop")
    .w_full()
    .padding(if compact {
        tk.card_gap()
    } else {
        tk.page_pad().max(tk.r(1.25))
    })
    .gap(tk.r(0.625))
    .radius(tk.r(0.75))
    .border(1., if st.hover { tk.ring } else { tk.border })
    .border_dash(4., 3.)
    .fill(if st.hover {
        tk.accent
    } else {
        tk.muted.alpha(0.35)
    })
    .child(
        row()
            .center_y()
            .gap(tk.r(0.625))
            .child(ic(&I::INBOX, tk.r(1.5), tk.fg))
            .child(
                text(t(if st.ticket.is_some() {
                    "connections:inbox.busy"
                } else if st.picker.is_some() {
                    "connections:inbox.choosing"
                } else {
                    "connections:inbox.drop"
                }))
                .font(tk.tbase(600.))
                .color(tk.fg)
                .wrap(),
            ),
    )
    .child(controls);
    if !compact {
        drop = drop.child(
            text(t("connections:inbox.local"))
                .key("inbox-local")
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap(),
        );
    }
    if !st.busy() {
        drop = drop
            .on_drop_files(|a: &mut App, paths: &[PathBuf], _: &mut Tx| {
                a.wallets.imports.inbox.hover = false;
                inspect(a, paths);
            })
            .on_drop_hover(|a: &mut App, hover: bool, _: &mut Tx| {
                a.wallets.imports.inbox.hover = hover && active(a);
            });
    }
    let mut body = col()
        .key("inbox-body")
        .w_full()
        .gap(tk.section_gap())
        .child(drop);
    if let Some(receipt) = &st.receipt
        && !app.prefs.hide_sensitive()
    {
        body = body.child(receipt.view(tk));
    }
    if st.failed {
        body = body.child(
            text(t("connections:inbox.error"))
                .font(tk.tsm(400.))
                .color(tk.destructive)
                .role("alert")
                .wrap(),
        );
    }
    if let Some(preview) = &st.preview {
        body = body.child(results(app, cx, tk, preview));
    }
    body
}

// SYNTHETIC. The scene uses the same numbered, redacted projection as the daemon.
pub(super) fn scene(app: &mut App) {
    crate::wallets::scene_route(app, "/imports");
    app.wallets.imports.inbox.preview = Some(serde_json::from_value(json!({
        "files":[
            {"index":1,"format":"bitstamp_csv","status":"ready","reason":"recognized","rows":1,"digest":"fixture","suggested_source":3,"overlaps":[{"index":3,"matches":1,"conflicts":0}]},
            {"index":2,"format":"bitstamp_csv","status":"duplicate","reason":"identical","duplicate_of":1},
            {"index":3,"format":"blockpit_csv","status":"ready","reason":"recognized","digest":"fixture-2","suggested_source":3,"rows":2,"coverage":{"first_date":"2023-02-01","last_date":"2024-01-02","asset_count":1},"overlaps":[{"index":1,"matches":1,"conflicts":0}]},
            {"index":4,"format":"unknown","status":"blocked","reason":"opaque_backup"},
            {"index":5,"format":"unknown","status":"unsupported","reason":"unknown"},
            {"index":6,"format":"cointracking_csv","status":"ready","reason":"crypto_history","rows":2,"digest":"fixture-3","coverage":{"first_date":"2021-03-08","last_date":"2022-10-12","asset_count":4}},
            {"index":7,"format":"wallet_material","status":"needs_input","reason":"setup_wallet","digest":"fixture-4"}
        ],"truncated":false
    })).expect("synthetic inbox scene"));
}

pub(super) fn scene_hot(app: &mut App) {
    crate::wallets::scene_route(app, "/imports");
    app.wallets.imports.inbox.preview = Some(serde_json::from_value(json!({
        "files":[
            {"index":1,"format":"wallet_material","status":"needs_input","reason":"public_only","digest":"fixture-1"},
            {"index":2,"format":"sparrow_wallet","status":"needs_input","reason":"unlock_sparrow"},
            {"index":3,"format":"wallet_material","status":"duplicate","reason":"same_descriptor","duplicate_of":1},
            {"index":4,"format":"bitstamp_csv","status":"ready","reason":"recognized","rows":518,"digest":"fixture-4"}
        ],"truncated":false
    })).expect("synthetic wallet preview"));
}

pub(super) fn scene_coverage(app: &mut App) {
    crate::wallets::scene_route(app, "/imports");
    complementary_exports(app);
}

fn complementary_exports(app: &mut App) {
    app.wallets.imports.inbox.preview = Some(serde_json::from_value(json!({
        "files":[
        {"index":1,"format":"cointracking_csv","status":"ready","reason":"recognized","rows":362,"digest":"example-1","suggested_sources":[1,3],"coverage":{"first_date":"2019-01-03","last_date":"2022-10-12","asset_count":1}},
        {"index":2,"format":"blockpit_csv","status":"ready","reason":"recognized","rows":219,"digest":"example-2","suggested_sources":[1,3],"coverage":{"first_date":"2022-07-12","last_date":"2023-08-03","asset_count":1}},
        {"index":3,"format":"bitstamp_csv","status":"ready","reason":"recognized","rows":543,"digest":"example-3","suggested_sources":[1,3],"coverage":{"first_date":"2023-01-02","last_date":"2025-12-01","asset_count":1}},
        {"index":4,"format":"bitvavo_csv","status":"ready","reason":"crypto_history","rows":107,"digest":"example-4","coverage":{"first_date":"2024-01-02","last_date":"2025-12-01","asset_count":3}},
        {"index":5,"format":"bitvavo_csv","status":"duplicate","reason":"identical","duplicate_of":4}
        ],"truncated":false
    })).expect("synthetic complementary sources"));
}

pub(super) fn scene_plan(app: &mut App) {
    scene_coverage(app);
    batch::scene(app);
}

pub(super) fn scene_sparrow(app: &mut App) {
    scene_hot(app);
    setup(app, 2);
}

pub(super) fn scene_details(app: &mut App, empty: bool) {
    scene(app);
    let st = &mut app.wallets.imports.inbox;
    st.show_details = true;
    if empty {
        st.preview
            .as_mut()
            .unwrap()
            .files
            .retain(|i| matches!(i.status.as_str(), "blocked" | "unsupported"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{
        Privacy, Route,
        tests::{answer, drop_answers, quiet_app},
    };
    use serde_json::Value;

    fn start() -> App {
        let mut a = quiet_app();
        a.route = Route("/imports".into());
        a.locked = false;
        a.sent.clear();
        a
    }

    #[test]
    fn only_explicit_suggestions_link_coverage_in_visible_mode() {
        let mut a = start();
        complementary_exports(&mut a);
        let files = &mut a.wallets.imports.inbox.preview.as_mut().unwrap().files;
        files[2].suggested_sources.reverse();
        let group = files[0].suggestion_group(false);
        assert!(group.is_some());
        assert_eq!(group, files[1].suggestion_group(false));
        assert_eq!(group, files[2].suggestion_group(false));
        assert!(files[3].suggestion_group(false).is_none());
        assert!(files.iter().all(|i| i.suggestion_group(true).is_none()));
        files[0].suggested_sources.clear();
        files[0].suggested_source = Some(1);
        assert_ne!(group, files[0].suggestion_group(false));
    }

    fn pending(a: &App, kind: &str) -> String {
        a.pending
            .iter()
            .find(|(_, (_, k, _))| k == kind)
            .unwrap()
            .0
            .clone()
    }

    fn deliver(a: &mut App, kind: &str, data: Value) {
        let id = pending(a, kind);
        drop_answers(a);
        answer(a, &id, kind, data);
        a.pump();
        assert!(a.read(kind).is_none());
    }

    fn preview(a: &mut App) {
        inspect(a, &[PathBuf::from("chosen-directory")]);
        assert_eq!(
            a.sent,
            vec![(KIND.to_owned(), json!({"paths":["chosen-directory"]}))]
        );
        deliver(
            a,
            KIND,
            json!({"files":[
            {"index":1,"format":"bitstamp_csv","status":"ready","reason":"recognized","rows":1,"coverage":{"first_date":"2021-08-15","last_date":"2024-10-12","asset_count":1},"digest":"test-hash","overlaps":[{"index":3,"matches":2,"conflicts":1,"reasons":["fee","multiple_records"]}]},
            {"index":2,"format":"bitstamp_csv","status":"duplicate","reason":"identical","duplicate_of":1},
            {"index":3,"format":"cointracking_csv","status":"needs_input","reason":"review_rows"},
            {"index":4,"format":"blockpit_csv","status":"blocked","reason":"withheld"}
        ],"truncated":false}),
        );
    }

    const PLAN: &str = "ui.wallets.inbox_plan";
    const APPLY: &str = "ui.wallets.inbox_apply";

    fn proposed() -> Value {
        json!({"token":"verified","items":[
            {"index":1,"format":"cointracking_csv","label":"Original wallet","new_wallet":false,"crypto":false,"imported":3,"updated":1,"skipped":4},
            {"index":3,"format":"bitstamp_csv","label":"Bitstamp","new_wallet":true,"crypto":false,"imported":5,"updated":0,"skipped":0}
        ],"review":[2]})
    }

    fn folder() -> App {
        let mut a = start();
        complementary_exports(&mut a);
        a.wallets.imports.inbox.paths = vec!["private-path".to_string()];
        completed(&mut a, 4);
        a
    }

    #[test]
    fn rolling_exports_are_selected_together_only_for_the_reviewed_group() {
        for missing in [true, false] {
            let mut a = start();
            inspect(&mut a, &[PathBuf::from("chosen-directory")]);
            let rows = [1, 2].map(|i| {
                json!({"index":i,"format":"bitstamp_csv",
                "status":"ready","reason":"recognized","rows":3,"digest":"test-hash",
                "export_group":[1,2],"overlaps":[{"index":3-i,"matches":2,"conflicts":0}]})
            });
            deliver(&mut a, KIND, json!({"files":rows,"truncated":false}));
            batch::request(&mut a);
            let mut items = [1, 2]
                .map(|i| {
                    json!({"index":i,"format":"bitstamp_csv",
                "label":"Bitstamp","new_wallet":true,"crypto":false,"export_group":[1,2],
                "imported":if i == 1 {3} else {1},"updated":0,"skipped":if i==1 {0} else {2}})
                })
                .to_vec();
            if missing {
                items.pop();
            }
            deliver(&mut a, PLAN, json!({"items":items,"token":"bound"}));
            if missing {
                assert!(a.wallets.imports.inbox.plan.is_none());
                continue;
            }
            batch::toggle(&mut a, Some(2));
            batch::apply(&mut a);
            assert!(a.sent.iter().all(|(kind, _)| kind != APPLY));
            batch::toggle(&mut a, Some(1));
            batch::apply(&mut a);
            assert_eq!(a.sent.last().unwrap().1["selected"], json!([1, 2]));
        }
    }

    #[test]
    fn folder_sends_hidden_alternatives_but_only_approved_files_once() {
        let mut a = folder();
        batch::request(&mut a);
        let scope = a.expected_scope();
        let refs = json!([{"index":1,"digest":"example-1"},{"index":2,"digest":"example-2"},{"index":3,"digest":"example-3"}]);
        assert_eq!(
            a.sent,
            vec![(
                PLAN.to_string(),
                json!({"paths":["private-path"],"expected_scope":scope,"files":refs})
            )]
        );
        deliver(&mut a, PLAN, proposed());
        batch::toggle(&mut a, None);
        batch::apply(&mut a);
        assert_eq!(a.sent.len(), 1);
        batch::toggle(&mut a, None);
        batch::toggle(&mut a, Some(3));
        batch::apply(&mut a);
        assert!(dismiss(&mut a));
        batch::apply(&mut a);
        assert_eq!(a.sent.len(), 2);
        assert_eq!(
            a.sent[1],
            (
                APPLY.to_owned(),
                json!({"paths":["private-path"],"expected_scope":scope,"files":refs,"token":"verified","selected":[1],"confirm":true})
            )
        );
        deliver(
            &mut a,
            APPLY,
            json!({"items":[{"index":1,"batch_id":"run"}],"imported":3,"updated":1,"skipped":4,"journals":{"status":"failed","error":{"message":"Journal unavailable"}}}),
        );
        assert_eq!(a.wallets.imports.inbox.completed, vec![4, 1]);
        assert!(a.wallets.imports.inbox.receipt.is_some());
        assert!(a.shell.journals_failed.is_some());
        assert!(a.sent.iter().any(|(kind, _)| kind == "status"));
    }

    #[test]
    fn folder_selection_covers_every_page_and_discards_refused_approval() {
        let mut a = start();
        inspect(&mut a, &[PathBuf::from("folder")]);
        let files=(1..=120).map(|i|json!({"index":i,"format":"cointracking_csv","status":"ready","reason":"recognized","digest":format!("source-{i}")})).collect::<Vec<_>>();
        deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
        batch::request(&mut a);
        let items=(1..=120).map(|i|json!({"index":i,"format":"cointracking_csv","new_wallet":true,"label":format!("History {i}"),"crypto":false,"imported":1,"updated":0,"skipped":0})).collect::<Vec<_>>();
        deliver(
            &mut a,
            PLAN,
            json!({"token":"verified","items":items,"review":[]}),
        );
        batch::toggle(&mut a, None);
        batch::toggle(&mut a, None);
        batch::toggle(&mut a, Some(119));
        batch::apply(&mut a);
        let selected = a.sent.last().unwrap().1["selected"].as_array().unwrap();
        assert_eq!(selected.len(), 119);
        assert!(selected.contains(&json!(120)) && !selected.contains(&json!(119)));
        let id = pending(&a, APPLY);
        drop_answers(&mut a);
        crate::app::tests::refuse(&mut a, &id, "import_preview_stale");
        a.pump();
        assert!(a.wallets.imports.inbox.plan.is_none());
        assert!(a.wallets.imports.inbox.paths.is_empty());
        batch::apply(&mut a);
        assert_eq!(a.sent.iter().filter(|(kind, _)| kind == APPLY).count(), 1);
    }

    #[test]
    fn folder_masks_and_rejects_late_or_invalid_plans() {
        let mut a = folder();
        a.prefs.privacy = Privacy::HideAmounts;
        batch::request(&mut a);
        a.prefs.privacy = Privacy::Normal;
        a.wallets.imports.inbox.preview.as_mut().unwrap().truncated = true;
        batch::request(&mut a);
        assert!(a.sent.is_empty());
        a.wallets.imports.inbox.preview.as_mut().unwrap().truncated = false;
        batch::request(&mut a);
        let mut bad = proposed();
        bad["items"][0]["index"] = json!(4);
        deliver(&mut a, PLAN, bad);
        assert!(a.wallets.imports.inbox.plan.is_none());
        batch::request(&mut a);
        a.prefs.privacy = Privacy::HideAmounts;
        deliver(&mut a, PLAN, proposed());
        assert!(a.wallets.imports.inbox.plan.is_none());
        a.prefs.privacy = Privacy::Normal;
        batch::request(&mut a);
        crate::wallets::on_leave(&mut a, "/imports");
        deliver(&mut a, PLAN, proposed());
        assert!(!a.wallets.imports.inbox.has_selection());
        assert!(a.sent.iter().all(|(kind, _)| kind != APPLY));
    }

    #[test]
    fn leaving_drops_private_files_but_keeps_submitted_journal_followup() {
        let mut a = folder();
        batch::request(&mut a);
        deliver(&mut a, PLAN, proposed());
        a.prefs.privacy = Privacy::HideAmounts;
        batch::apply(&mut a);
        assert!(a.sent.iter().all(|(kind, _)| kind != APPLY));
        a.prefs.privacy = Privacy::Normal;
        batch::apply(&mut a);
        crate::wallets::on_leave(&mut a, "/imports");
        assert!(a.wallets.imports.inbox.paths.is_empty());
        deliver(
            &mut a,
            APPLY,
            json!({"items":[{"index":1},{"index":3}],"imported":8,"updated":1,"skipped":4,"journals":{"status":"failed","error":{"message":"Journal unavailable"}}}),
        );
        assert!(a.shell.journals_failed.is_some());
        assert!(!a.wallets.imports.inbox.has_selection());
        assert!(a.wallets.imports.inbox.receipt.is_none());
    }
    #[test]
    fn only_a_reviewed_ready_export_hands_a_bound_path_to_setup() {
        let mut a = start();
        preview(&mut a);
        setup(&mut a, 2);
        setup(&mut a, 4);
        assert_eq!(a.sent.len(), 1);
        assert!(!a.ov.add_open);
        setup(&mut a, 1);
        let scope = a.expected_scope();
        assert_eq!(
            a.sent.last(),
            Some(&(
                SELECT.into(),
                json!({"paths":["chosen-directory"],"index":1,"digest":"test-hash","expected_scope":scope})
            ))
        );
        assert!(!a.ov.add_open);
        let path = std::env::temp_dir().join("synthetic-statement.csv");
        deliver(
            &mut a,
            SELECT,
            json!({"source_file":path,"source_format":"bitstamp_csv","preview_token":"bound"}),
        );
        assert!(a.ov.add_open);
        assert_eq!(a.wallets.add.form_for, "bitstamp");
        assert!(a.wallets.add.history.as_ref().unwrap().target.is_empty());
        assert_eq!(a.wallets.add.form.source_file.text, path.to_str().unwrap());
        assert_eq!(
            a.wallets.add.form.inbox_file.as_ref().unwrap().token,
            "bound"
        );
        assert!(a.sent.iter().all(|(k, _)| matches!(
            k.as_str(),
            KIND | SELECT | "ui.backends.options" | "ui.backends.settings.list" | "ui.wallets.list"
        )));
        crate::wallets::add::close(&mut a);
        assert!(a.wallets.add.form.source_file.text.is_empty());
        assert!(a.wallets.add.form.inbox_file.is_none());
        assert!(dismiss(&mut a));
        assert!(a.wallets.imports.inbox.paths.is_empty());
    }

    #[test]
    fn only_a_recognized_explicit_match_prefills_the_target_without_importing() {
        for (reason, hidden, expected) in [
            ("same_file", false, "existing"),
            ("provider_id", false, "existing"),
            ("same_export_row", false, "existing"),
            ("same_export_row", true, ""),
            ("guessed", false, ""),
            ("same_file", true, ""),
        ] {
            let mut a = start();
            preview(&mut a);
            setup(&mut a, 1);
            if hidden {
                a.prefs.privacy = Privacy::HideAmounts;
            }
            deliver(
                &mut a,
                SELECT,
                json!({"source_file":std::env::temp_dir().join("picked.csv"),
                "source_format":"bitstamp_csv","preview_token":"bound",
                "suggested_wallet":"existing","match_reason":reason}),
            );
            assert_eq!(a.wallets.add.history.as_ref().unwrap().target, expected);
            assert!(!a.sent.iter().any(|(k, _)| matches!(
                k.as_str(),
                "ui.wallets.create" | "ui.wallets.import_file"
            )));
        }
    }

    #[test]
    fn mismatched_handoff_fails_closed_and_manual_setup_receives_no_file() {
        let mut a = start();
        preview(&mut a);
        setup(&mut a, 1);
        deliver(
            &mut a,
            SELECT,
            json!({"source_file":std::env::temp_dir().join("synthetic.csv"),"source_format":"cointracking_csv","preview_token":"other"}),
        );
        assert!(!a.ov.add_open);
        assert!(a.wallets.imports.inbox.failed);
        setup(&mut a, 3);
        assert!(a.ov.add_open);
        assert_eq!(a.wallets.add.form_for, "cointracking");
        assert!(a.wallets.add.form.source_file.text.is_empty());
        assert!(a.wallets.add.form.inbox_file.is_none());
    }

    #[test]
    fn private_and_stale_picker_selections_are_ignored_and_leaving_discards_answers() {
        let mut a = start();
        let token = Arc::new(());
        a.wallets.imports.inbox.picker = Some(token.clone());
        assert!(dismiss(&mut a));
        a.wallets.imports.inbox.picker = Some(Arc::new(()));
        picked(&mut a, token, Ok(Some(vec![PathBuf::from("old")])));
        assert!(dismiss(&mut a));
        a.prefs.privacy = Privacy::HideAll;
        inspect(&mut a, &[PathBuf::from("hidden")]);
        assert!(a.sent.is_empty());
        a.prefs.privacy = Privacy::Normal;
        preview(&mut a);
        setup(&mut a, 1);
        crate::wallets::on_leave(&mut a, "/imports");
        deliver(
            &mut a,
            SELECT,
            json!({"source_file":std::env::temp_dir().join("old.csv"),"source_format":"bitstamp_csv","preview_token":"old"}),
        );
        assert!(!a.ov.add_open);
        assert!(!a.wallets.imports.inbox.has_selection());
        assert!(a.wallets.imports.inbox.paths.is_empty());
    }

    #[test]
    fn a_narrow_or_uncertain_match_never_defaults_to_a_second_wallet() {
        for (signal, hidden, expected) in [
            (json!({"scope_wallet":"w"}), false, Some(("w", false))),
            (json!({"review_target":true}), false, Some(("", true))),
            (
                json!({"suggested_wallet":"w","match_reason":"unrecognized"}),
                false,
                Some(("", true)),
            ),
            (
                json!({"scope_wallet":"w","scope_candidates":[{"id":"w","needs_scope":false}]}),
                false,
                None,
            ),
            (
                json!({"review_target":true,"scope_candidates":[{"id":"w","needs_scope":true},{"id":"w","needs_scope":false}]}),
                false,
                None,
            ),
            (json!({"scope_wallet":"w"}), true, None),
            (
                json!({"suggested_wallet":"w","match_reason":"same_export_row"}),
                true,
                None,
            ),
        ] {
            let mut a = start();
            inspect(&mut a, &[PathBuf::from("chosen-directory")]);
            deliver(
                &mut a,
                KIND,
                json!({"files":[{"index":1,"format":"blockpit_csv","status":"ready","reason":"crypto_history","digest":"mixed"}],"truncated":false}),
            );
            setup(&mut a, 1);
            if hidden {
                a.prefs.privacy = Privacy::HideAmounts;
            }
            let mut data = json!({"source_file":std::env::temp_dir().join("picked.csv"),"source_format":"blockpit_csv","preview_token":"bound"});
            data.as_object_mut()
                .unwrap()
                .extend(signal.as_object().unwrap().clone());
            deliver(&mut a, SELECT, data);
            if let Some((id, target)) = expected {
                assert_eq!(a.wallets.add.history.as_ref().unwrap().target, id);
                assert_eq!(
                    a.wallets
                        .add
                        .form
                        .inbox_file
                        .as_ref()
                        .unwrap()
                        .target
                        .review,
                    target
                );
            } else {
                assert!(!a.ov.add_open);
                assert!(a.wallets.add.form.inbox_file.is_none());
            }
            assert!(a.sent.iter().all(|(k, _)| !matches!(
                k.as_str(),
                "ui.wallets.create" | "ui.wallets.import_file" | "ui.wallets.update"
            )));
        }
    }

    #[test]
    fn a_mixed_export_opens_new_wallet_setup_with_crypto_history() {
        let mut a = start();
        inspect(&mut a, &[PathBuf::from("chosen-directory")]);
        deliver(
            &mut a,
            KIND,
            json!({"files":[{"index":1,"format":"blockpit_csv","status":"ready","reason":"crypto_history","digest":"mixed"}],"truncated":false}),
        );
        setup(&mut a, 1);
        assert_eq!(a.sent.last().unwrap().1["digest"], "mixed");
        let path = std::env::temp_dir().join("synthetic-multi.csv");
        deliver(
            &mut a,
            SELECT,
            json!({"source_file":path,"source_format":"blockpit_csv","preview_token":"bound"}),
        );
        assert!(a.ov.add_open);
        assert!(a.wallets.add.history.is_none());
        assert!(
            a.wallets
                .add
                .form
                .inbox_file
                .as_ref()
                .unwrap()
                .crypto_history
        );
        assert_eq!(a.wallets.add.form.source_file.text, path.to_str().unwrap());
        assert!(
            !a.sent
                .iter()
                .any(|(k, _)| matches!(k.as_str(), "ui.wallets.create" | "ui.wallets.import_file"))
        );
    }

    #[test]
    fn page_spacing_follows_the_available_area_and_aligns_the_title() {
        for (size, inset, gap) in [
            ((980., 700.), 16., 16.),
            ((1250., 820.), 20., 16.),
            ((2000., 1255.), 24., 16.),
            ((1800., 680.), 16., 16.),
        ] {
            let spec = rune::App::new(rune::AppSpec::<App> {
                fonts: crate::FONTS,
                families: (crate::sans_stack(), crate::MONO),
                ..rune::AppSpec::new("Kassiber", size, start, crate::view)
            });
            let mut rt = spec.headless_runtime(size, rune::Env::new(true, 1.));
            rt.state.onboarding.identity = Some(Default::default());
            rt.state.prefs.nav_collapsed = false;
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            let rect = |key| rt.presented(key).unwrap().0;
            let [x, y, w, _] = rect("app-main");
            let [left, top, width, height] = rect("inbox-drop");
            assert_eq!([left - x, top - y, x + w - left - width], [inset; 3]);
            assert_eq!(rect("imports-manual")[1] - top - height, gap);
            if size.0 >= 1100. {
                assert_eq!(rect("sh-page-title")[0], left);
            }
        }
    }

    #[test]
    #[cfg(feature = "tooling")]
    fn navigation_returns_to_the_same_sources_before_consuming_history() {
        let spec = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            ..rune::AppSpec::new("Kassiber", (980., 700.), start, crate::view)
        });
        let mut rt = spec.headless_runtime((980., 700.), rune::Env::new(true, 1.));
        rt.state.onboarding.identity = Some(Default::default());
        rt.state.back = vec![Route("/connections".into())];
        complementary_exports(&mut rt.state);
        rt.state.wallets.imports.inbox.show_alternatives = true;
        batch::scene(&mut rt.state);
        let render = |rt: &mut rune::Runtime<App>| {
            rt.invalidate();
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            rt.accessibility_json().to_string()
        };
        let tree = render(&mut rt);
        assert!(tree.contains(&t("connections:inbox.batch.plan")));
        assert!(!tree.contains(&t("connections:inbox.title")));
        rt.click("inbox-plan-all");
        assert!(render(&mut rt).contains(&t("connections:inbox.batch.all")));
        rt.click("sh-back");
        assert!(render(&mut rt).contains(&t("connections:inbox.title")));
        let inbox = &rt.state.wallets.imports.inbox;
        assert!(inbox.plan.is_none() && inbox.preview.is_some() && inbox.show_alternatives);
        rt.click("sh-back");
        assert_eq!(rt.state.route.path(), "/connections");
    }

    #[test]
    #[cfg(feature = "tooling")]
    fn complementary_exports_can_be_expanded_and_masked() {
        let spec = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            ..rune::AppSpec::new("Kassiber", (1250., 820.), start, crate::view)
        });
        let mut rt = spec.headless_runtime((1250., 820.), rune::Env::new(true, 1.));
        complementary_exports(&mut rt.state);
        let render = |rt: &mut rune::Runtime<App>| {
            rt.invalidate();
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            rt.accessibility_json().to_string()
        };
        let tree = render(&mut rt);
        let note = tr("connections:inbox.useTogether", &[("indices", "1, 3")]);
        let alternative = tr("connections:inbox.coveredTogether", &[("indices", "1, 3")]);
        assert!(
            tree.contains(&note) && !tree.contains(&alternative),
            "{note} {tree}"
        );
        rt.click("inbox-alternatives");
        assert!(render(&mut rt).contains(&alternative));
        rt.state.prefs.privacy = Privacy::HideAmounts;
        let tree = render(&mut rt);
        assert!(
            !tree.contains(&note) && !tree.contains(&alternative) && !tree.contains("2019-01-03")
        );
    }

    #[test]
    #[cfg(feature = "tooling")]
    fn a_mixed_export_can_target_either_scope_and_an_open_menu_respects_privacy() {
        use crate::wallets::add;
        let spec = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            on_key: Some(crate::on_key),
            ..rune::AppSpec::new("Kassiber", (1440., 900.), start, crate::view)
        });
        let mut rt = spec.headless_runtime((1440., 900.), rune::Env::new(true, 1.));
        let a = &mut rt.state;
        inspect(a, &[PathBuf::from("chosen-directory")]);
        deliver(
            a,
            KIND,
            json!({"files":[{"index":1,"format":"blockpit_csv","status":"ready","reason":"crypto_history","digest":"mixed"}],"truncated":false}),
        );
        setup(a, 1);
        deliver(
            a,
            SELECT,
            json!({
                "source_file":std::env::temp_dir().join("picked.csv"),
                "source_format":"blockpit_csv","preview_token":"bound","review_target":true,
                "scope_candidates":[{"id":"a","needs_scope":true},{"id":"b","needs_scope":false}]
            }),
        );
        // As in the daemon's ui.wallets.list, no wallet exposes its config.
        a.reads.insert(
            "ui.wallets.list".into(),
            Reply {
                kind: "ui.wallets.list".into(),
                data: json!({"wallets":[
                    {"id":"a","label":"Original Wallet","kind":"blockpit"},
                    {"id":"b","label":"Other Wallet","kind":"blockpit"},
                    {"id":"c","label":"Unrelated Wallet","kind":"address"}
                ]}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        assert!(add::history_target(a).is_none());
        for (id, eligible, narrow) in [
            ("c", false, None),
            ("b", true, None),
            ("a", true, Some("a")),
        ] {
            a.wallets.add.history.as_mut().unwrap().target = id.into();
            assert_eq!(add::history_target(a).is_some(), eligible);
            assert_eq!(add::inbox_scope_wallet(a), narrow);
        }
        let render = |rt: &mut rune::Runtime<App>| {
            rt.invalidate();
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            rt.accessibility_json().to_string()
        };
        assert!(render(&mut rt).contains("Original Wallet"));
        rt.click("review-history-target");
        let menu = render(&mut rt);
        assert!(menu.contains("Other Wallet") && !menu.contains("Unrelated Wallet"));
        rt.state.prefs.privacy = Privacy::HideAmounts;
        let private = render(&mut rt);
        assert!(private.contains(&t("connections:inbox.targetHidden")));
        assert!(!private.contains("Original Wallet") && !private.contains("Other Wallet"));
        add::submit_setup(&mut rt.state);
        assert!(!rt.state.sent.iter().any(|(k, _)| matches!(
            k.as_str(),
            "ui.wallets.create" | "ui.wallets.import_file" | "ui.wallets.update"
        )));
    }

    #[test]
    #[cfg(feature = "tooling")]
    fn preview_and_target_picker_hide_paths_and_respect_privacy() {
        let spec = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            on_key: Some(crate::on_key),
            ..rune::AppSpec::new("Kassiber", (1440., 900.), start, crate::view)
        });
        let mut rt = spec.headless_runtime((1440., 900.), rune::Env::new(true, 1.));
        preview(&mut rt.state);
        let render = |rt: &mut rune::Runtime<App>| {
            rt.invalidate();
            for _ in 0..3 {
                rt.frame(1. / 60.);
            }
            let tree = rt.accessibility_json();
            let findings = crate::checks::a11y_findings(rt, &rt.elements());
            assert!(findings.is_empty(), "{findings:?}");
            assert!(!tree.to_string().contains("chosen-directory"));
            assert!(!tree.to_string().contains("synthetic-statement.csv"));
        };
        let has = |rt: &rune::Runtime<App>, k: &str| {
            rt.elements().iter().any(|e| e.key.as_deref() == Some(k))
        };
        render(&mut rt);
        assert!(has(&rt, "imports-setup-1"));
        assert!(!has(&rt, "imports-setup-2"));
        assert!(!has(&rt, "inbox-file-2") && !has(&rt, "inbox-file-4"));
        assert!(has(&rt, "inbox-details") && !has(&rt, "imports-tabs"));
        rt.click("inbox-details");
        render(&mut rt);
        assert!(rt.state.wallets.imports.inbox.show_details);
        assert!(
            rt.accessibility_json().to_string().contains(&reason(
                &rt.state
                    .wallets
                    .imports
                    .inbox
                    .preview
                    .as_ref()
                    .unwrap()
                    .files[1]
            ))
        );
        assert!(!has(&rt, "inbox-file-2") && !has(&rt, "imports-setup-4"));
        let visible = rt.accessibility_json().to_string();
        assert!(visible.contains("2021-08-15"));
        assert!(visible.contains(&t("connections:inbox.feeConflict")));
        assert!(visible.contains(&t("connections:inbox.multipleConflict")));
        rt.state.prefs.privacy = Privacy::HideAmounts;
        render(&mut rt);
        let masked = rt.accessibility_json().to_string();
        assert!(!masked.contains("2021-08-15"));
        assert!(!masked.contains(&t("connections:inbox.feeConflict")));
        assert!(!masked.contains(&t("connections:inbox.multipleConflict")));
        rt.state.prefs.privacy = Privacy::HideAll;
        render(&mut rt);
        assert!(!has(&rt, "inbox-drop"));
        assert!(!has(&rt, "imports-setup-1"));
        rt.state.prefs.privacy = Privacy::HideAmounts;
        setup(&mut rt.state, 1);
        let path = std::env::temp_dir().join("synthetic-statement.csv");
        deliver(
            &mut rt.state,
            SELECT,
            json!({"source_file":path,"source_format":"bitstamp_csv","preview_token":"bound"}),
        );
        render(&mut rt);
        assert!(has(&rt, "review-history-target-block"));
        assert!(!has(&rt, "connection-source-file"));
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        render(&mut rt);
        assert!(!rt.state.ov.add_open);
        rt.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        render(&mut rt);
        assert!(rt.state.wallets.imports.inbox.paths.is_empty());
    }

    #[test]
    fn bank_handoff_rechecks_the_selection_and_never_opens_a_retained_import() {
        let mut a = start();
        a.onboarding.identity = Some(Default::default());
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeWorkspaceId":"w","activeProfileId":"p"}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
        inspect(&mut a, &[PathBuf::from("chosen-directory")]);
        deliver(
            &mut a,
            KIND,
            json!({"files":[{"index":1,"format":"bank_csv","status":"needs_input","reason":"review_evidence","digest":"sample"}],"truncated":false}),
        );
        a.prefs.privacy = Privacy::HideAmounts;
        setup(&mut a, 1);
        assert_eq!(a.sent.len(), 1);
        a.prefs.privacy = Privacy::Normal;
        setup(&mut a, 1);
        assert_eq!(a.sent.last().unwrap().1["digest"], "sample");
        deliver(
            &mut a,
            SELECT,
            json!({"source_format":"bank_csv","payment_rows":[
                {"position":2,"booking_date":"2025-04-03","amount":"-395.00","currency":"EUR"},
                {"position":3,"booking_date":"2025-04-04","amount":"200.00","currency":"EUR"}
            ]}),
        );
        assert_eq!(a.route.0, crate::custody::route::STATEMENT);
        let bank_calls = a
            .sent
            .iter()
            .filter(|(k, _)| k.starts_with("ui.source_funds."))
            .collect::<Vec<_>>();
        assert_eq!(bank_calls.len(), 1);
        assert_eq!(bank_calls[0].0, "ui.source_funds.bank_lines.p2p");
        assert_eq!(
            bank_calls[0].1,
            json!({"expected_scope":a.expected_scope(),"days":3,"payments":[
                {"booking_date":"2025-04-03","amount":"-395.00","currency":"EUR"},
                {"booking_date":"2025-04-04","amount":"200.00","currency":"EUR"}
            ]})
        );
    }

    #[test]
    fn successful_handoff_is_not_offered_again_in_the_same_preview() {
        let mut a = start();
        preview(&mut a);
        completed(&mut a, 1);
        setup(&mut a, 1);
        assert_eq!(a.sent.len(), 1);
        assert!(dismiss(&mut a));
        assert!(a.wallets.imports.inbox.completed.is_empty());
    }

    #[test]
    fn discarded_files_do_not_consume_pages_or_reopen_the_catalog() {
        let mut a = start();
        inspect(&mut a, &[PathBuf::from("chosen-directory")]);
        let mut files: Vec<_> = (1..=200).map(|index| json!({"index":index,"format":"unknown","status":"unsupported","reason":"unknown"})).collect();
        files.push(
            json!({"index":201,"format":"unknown","status":"blocked","reason":"private_material"}),
        );
        deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
        let st = &a.wallets.imports.inbox;
        assert!(st.previewing() && st.paths.is_empty());
        let preview = st.preview.as_ref().unwrap();
        assert!(!preview.files.iter().any(Item::candidate));
        assert!(filtered_files(&a.tk(), preview, false, true).is_some());
        setup(&mut a, 201);
        assert_eq!(a.sent.len(), 1);
    }

    #[test]
    fn public_selection_prefills_local_review_and_respects_privacy_at_delivery() {
        for reason in ["setup_wallet", "public_only"] {
            let mut a = start();
            let public = "wpkh(xpub6CFtfy4QXsEUW5CtgE7mZe1Lvs15Yw7ctjdyaDRy89JdhtyM1wFf8uY2BdyJ3JmAFfrHdw77hEit1ebVXxB2dytGAvq9mmQJ2c83G1q8P7A/0/*)";
            inspect(&mut a, &[PathBuf::from("chosen-directory")]);
            deliver(
                &mut a,
                KIND,
                json!({"files":[{"index":1,"format":"wallet_material","status":"needs_input","reason":reason,"digest":"test-hash"}],"truncated":false}),
            );
            a.prefs.privacy = Privacy::HideAmounts;
            setup(&mut a, 1);
            assert_eq!(a.sent.len(), 1);
            a.prefs.privacy = Privacy::Normal;
            setup(&mut a, 1);
            assert_eq!(a.sent.last().unwrap().1["digest"], "test-hash");
            let answer = json!({"source_format":"wallet_material","wallet_material":public});
            a.prefs.privacy = Privacy::HideAmounts;
            deliver(&mut a, SELECT, answer.clone());
            assert!(!a.ov.add_open);
            a.prefs.privacy = Privacy::Normal;
            setup(&mut a, 1);
            deliver(&mut a, SELECT, answer);
            assert!(a.ov.add_open);
            assert_eq!(a.wallets.add.form_for, "descriptor");
            assert!(!a.wallets.add.form.sync_after);
            assert_eq!(a.wallets.add.form.wallet_material.text, public);
            assert!(a.wallets.add.form.source_file.text.is_empty());
            assert!(
                a.sent
                    .iter()
                    .any(|(k, args)| k == "ui.wallets.configuration"
                        && args["action"] == "import_preview")
            );
            assert!(
                !a.sent
                    .iter()
                    .any(|(k, _)| k.contains("sync") || k.contains("create"))
            );
        }
    }

    #[test]
    fn sparrow_only_opens_empty_descriptor_setup_and_preserves_the_batch() {
        let mut a = start();
        inspect(&mut a, &[PathBuf::from("chosen-directory")]);
        deliver(
            &mut a,
            KIND,
            json!({"files":[
            {"index":1,"format":"sparrow_wallet","status":"needs_input","reason":"unlock_sparrow"},
            {"index":2,"format":"bitstamp_csv","status":"ready","reason":"recognized","digest":"other"},
            {"index":3,"format":"wallet_material","status":"needs_input","reason":"public_only"},
            {"index":4,"format":"sparrow_wallet","status":"needs_input","reason":"check_sparrow","digest":"unexpected"}
        ],"truncated":false}),
        );
        setup(&mut a, 3);
        setup(&mut a, 4);
        a.prefs.privacy = Privacy::HideAmounts;
        setup(&mut a, 1);
        assert!(!a.ov.add_open);
        a.prefs.privacy = Privacy::Normal;
        setup(&mut a, 1);
        assert!(a.ov.add_open);
        assert_eq!(a.wallets.add.form_for, "descriptor");
        assert!(!a.wallets.add.form.sync_after);
        assert!(a.wallets.add.form.wallet_material.text.is_empty());
        assert!(a.wallets.add.form.source_file.text.is_empty());
        assert!(
            !a.sent
                .iter()
                .any(|(k, _)| k == SELECT || k.contains("sync") || k.contains("create"))
        );
        crate::wallets::add::close(&mut a);
        setup(&mut a, 2);
        assert_eq!(a.sent.last().unwrap().1["digest"], "other");
    }

    #[test]
    fn public_wallet_setup_does_not_opt_in_to_a_scan() {
        let mut a = start();
        inspect(&mut a, &[PathBuf::from("chosen-directory")]);
        deliver(
            &mut a,
            KIND,
            json!({"files":[{"index":1,"format":"wallet_material","status":"needs_input","reason":"setup_wallet"}],"truncated":false}),
        );
        assert!(a.wallets.imports.inbox.paths.is_empty());
        setup(&mut a, 1);
        assert!(a.ov.add_open);
        assert_eq!(a.wallets.add.form_for, "descriptor");
        assert!(!a.wallets.add.form.sync_after);
        assert!(a.wallets.add.form.wallet_material.text.is_empty());
    }

    #[test]
    fn reviewed_providers_only_open_file_setup_and_keep_the_same_selection() {
        for (format, source_id, mixed) in [
            ("binance_history_csv", "binance-history", true),
            ("bitfinex_csv", "bitfinex-csv", false),
            ("bitcoinde_csv", "bitcoinde", false),
            ("bitvavo_csv", "bitvavo", true),
            ("ledgerlive_csv", "ledger", true),
        ] {
            let mut a = start();
            inspect(&mut a, &[PathBuf::from("chosen-directory")]);
            let reason = if mixed {
                "crypto_history"
            } else {
                "recognized"
            };
            deliver(
                &mut a,
                KIND,
                json!({"files":[{"index":1,"format":format,"status":"ready","reason":reason,"digest":"test-hash"}],"truncated":false}),
            );
            setup(&mut a, 1);
            let path = std::env::temp_dir().join("synthetic-statement.csv");
            deliver(
                &mut a,
                SELECT,
                json!({"source_file":path,"source_format":format,"preview_token":"bound"}),
            );
            assert_eq!(a.wallets.add.form_for, source_id);
            assert_eq!(meta(source_id).source_format, Some(format));
            assert_eq!(
                crate::wallets::asset_choice::FILE_FORMATS.contains(&format),
                mixed
            );
            let file = a.wallets.add.form.inbox_file.as_ref().unwrap();
            assert_eq!(file.token, "bound");
            assert_eq!(file.crypto_history, mixed);
            assert!(a.sent.iter().all(|(k, _)| matches!(
                k.as_str(),
                KIND | SELECT
                    | "ui.backends.options"
                    | "ui.backends.settings.list"
                    | "ui.wallets.list"
            )));
        }
    }

    #[test]
    fn format_and_reason_are_never_daemon_supplied_ui_or_arbitrary_actions() {
        let a = start();
        assert_eq!(source(&a, "wallet_material").unwrap().id, "descriptor");
        assert_eq!(source(&a, "coinosv3_csv").unwrap().id, "coinos");
        assert!(source(&a, "bitstamp-api").is_none());
        let item:Item=serde_json::from_value(json!({"index":1,"format":"sensitive path","status":"unsupported","reason":"sensitive path"})).unwrap();
        assert!(source(&a, &item.format).is_none());
        assert_eq!(reason(&item), t("connections:inbox.unknown"));
    }
}
