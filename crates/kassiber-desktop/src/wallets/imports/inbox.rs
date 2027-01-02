//! Native selections stay in this screen until navigation or dismissal.
//! Show numbered files and confirm only the destinations proposed by the book.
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
    ic, tag,
};

mod batch;
mod statement;

const KIND: &str = "ui.wallets.inbox_preview";
const TAG: &str = "wallets.inbox.preview";
const PAGE: usize = 6;

#[derive(Default)]
pub(super) struct State {
    picker: Option<Arc<()>>,
    ticket: Option<Ticket>,
    paths: Vec<String>,
    // Direct picker selections only. A scan index may instead name a nested
    // file in a directory, so never use it to index the picker paths.
    documents: Arc<Vec<PathBuf>>,
    preview: Option<Preview>,
    page: usize,
    show_alternatives: bool,
    show_details: bool,
    completed: Vec<usize>,
    plan: Option<batch::Plan>,
    plan_scope: Option<serde_json::Value>,
    receipt: Option<batch::Receipt>,
    /// An import the owner confirmed: its answer still counts after leaving.
    pub(super) applying: Option<Ticket>,
    statement: Option<statement::Form>,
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
        app.wallets.imports.inbox.documents = Arc::new(
            paths
                .iter()
                .map(PathBuf::from)
                .filter(|p| {
                    p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                        matches!(e.to_ascii_lowercase().as_str(), "pdf" | "xlsx" | "csv")
                    })
                })
                .collect(),
        );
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

impl Item {
    fn binding(&self) -> Option<&str> {
        if matches!(
            self.format.as_str(),
            "bitstamp_csv"
                | "bitpanda_csv"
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

    /// The digest of a file that opens its own review instead of the plan.
    fn reviewed_apart(&self) -> Option<&str> {
        (self.status == "needs_input" && (self.statement() || self.format == "wallet_export"))
            .then_some(self.digest.as_deref()?)
            .filter(|d| !d.is_empty())
    }

    fn statement(&self) -> bool {
        matches!(self.format.as_str(), "bank_csv" | "camt053")
    }
}

/// The previewed file for the daemon to read again. No path is shown or kept
/// anywhere else.
fn selection(app: &App, index: usize) -> Option<serde_json::Value> {
    let inbox = &app.wallets.imports.inbox;
    if !active(app) || app.prefs.hide_sensitive() || inbox.busy() {
        return None;
    }
    let item = inbox.preview.as_ref()?.files.iter();
    let digest = item
        .filter(|i| i.index == index)
        .find_map(Item::reviewed_apart)?;
    Some(json!({"paths":inbox.paths,"index":index,"digest":digest}))
}

/// What a file that never joins the plan opens.
fn review(app: &mut App, index: usize) {
    let Some(selection) = selection(app, index) else {
        return;
    };
    let inbox = &mut app.wallets.imports.inbox;
    let files = inbox.preview.iter().flat_map(|p| &p.files);
    if files.filter(|i| i.index == index).any(Item::statement) {
        inbox.statement = Some(statement::Form::new(index));
    } else {
        crate::wallets::add::open_inbox_export(app, selection);
    }
}

pub(super) fn reply(app: &mut App, tag: &str, r: &Reply) {
    if batch::reply(app, tag, r) || statement::reply(app, tag, r) {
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
    let inbox = &mut app.wallets.imports.inbox;
    if r.error.is_none() && r.kind == KIND {
        inbox.preview = Preview::deserialize(&r.data).ok();
    }
    inbox.failed = inbox.preview.is_none();
    if !inbox.preview.as_ref().is_some_and(|p| {
        p.files
            .iter()
            .any(|f| f.binding().or(f.reviewed_apart()).is_some())
    }) {
        inbox.paths.clear();
    }
}

/// Resolve only through the user's available catalog. A status or format sent by the daemon
/// can never select an arbitrary action or a network source.
fn source(app: &App, format: &str) -> Option<&'static crate::overview::add_connection::Source> {
    items(app).into_iter().find(|src| {
        !src.planned
            && match format {
                "bip329" => src.id == "bip329",
                "wallet_export" | "sparrow_wallet" => src.id == "descriptor",
                "coinosv3_csv" => src.id == "coinos",
                _ => meta(src.id).source_format == Some(format),
            }
    })
}

fn open_file_setup(app: &mut App, source_id: &'static str) {
    super::select(app, source_id);
    // Opening setup can bring an ongoing submission back to the front.
    // Leave that form alone, including any pasted RPC responses.
    if source_id == "wasabi" && !crate::wallets::add::submitting(app) {
        app.wallets.add.form.wasabi_mode = "bundle-file";
    }
}

fn reason(item: &Item) -> String {
    if let ("duplicate", Some(first)) = (item.status.as_str(), item.duplicate_of) {
        return tr(
            "connections:inbox.identical",
            &[("index", &first.to_string())],
        );
    }
    t(match item.reason.as_str() {
        "recognized" => "connections:inbox.recognized",
        "crypto_history" => "connections:inbox.assets",
        "review_rows" => "connections:inbox.reviewRows",
        "match_labels" => "connections:inbox.labels",
        "review_evidence" if matches!(item.format.as_str(), "bank_csv" | "camt053") => {
            "connections:inbox.bank"
        }
        "review_evidence" => "connections:inbox.evidence",
        "wallet_export" => "connections:inbox.walletExport",
        "own_wallet_file" => "connections:inbox.sparrow",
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

    fn alternative(&self) -> bool {
        self.suggested_source.is_some_and(|i| i != self.index)
            || (!self.suggested_sources.is_empty() && !self.suggested_sources.contains(&self.index))
    }
}

impl Coverage {
    fn dates(&self) -> String {
        use crate::format::Day;
        let display = |s: &str| {
            Day::parse(s)
                .map(Day::numeric_ui)
                .unwrap_or_else(|| s.to_owned())
        };
        let first = display(&self.first_date);
        if self.first_date == self.last_date {
            first
        } else {
            format!("{first} – {}", display(&self.last_date))
        }
    }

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
    let dates = c.dates();
    let mut bar = row().w_full().center_y().a11y_hidden();
    for (n, active) in [(a - bounds.0, false), (b - a, true), (bounds.1 - b, false)] {
        if active {
            bar = bar.child(crate::ui::dot(tk.r(0.5), color));
        }
        if n > 0 {
            bar = bar.child(
                rune::el()
                    .grow(n as f32)
                    .h(if active { 3. } else { 1. })
                    .fill(if active { color } else { tk.input }),
            );
            if active {
                bar = bar.child(crate::ui::dot(tk.r(0.5), color));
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
                .radius(tk.r(0.625))
                .fill(ink.alpha(0.09))
                .child(ic(glyph, tk.r(1.3), ink))
                .a11y_hidden()
        });
    let mut details = vec![];
    if name != number {
        details.push(number.clone());
    }
    if !hidden && let Some(n) = item.rows {
        details.push(tc("connections:inbox.rows", n, &[]));
    }
    let mut source = col()
        .min_w(0.)
        .grow(1.)
        .gap(tk.r(0.25))
        .child(text(name).font(tk.tbase(600.)).color(tk.fg).wrap());
    if !details.is_empty() {
        source = source.child(
            text(details.join(" · "))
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
        info = info.child(text(message).font(tk.txs(400.)).color(tk.muted_fg).wrap());
    }
    line = line.child(info);
    // Manual setup starts empty. A detected heading never grants access
    // to the original file or enables a connection.
    if !done && !hidden && !inbox.busy() && item.reviewed_apart().is_some() {
        let (index, action) = (item.index, t("connections:inbox.review"));
        if inbox.statement.as_ref().is_none_or(|s| s.index != index) {
            line = line.child(
                button(
                    tk,
                    format!("imports-review-{index}"),
                    Variant::Outline,
                    Size::Sm,
                    Some(&I::ARROW_RIGHT),
                    &action,
                    true,
                )
                .label(format!("{action} · {number}"))
                .on_press(move |a: &mut App| review(a, index)),
            );
        }
    } else if !done
        && !inbox.busy()
        && (item.status == "needs_input" || (!hidden && !item.overlaps.is_empty() && !proposed))
        && let Some(src) = src
        && (meta(src.id).source_format.is_some() || item.format == "sparrow_wallet")
    {
        let action = t("connections:inbox.setup");
        line = line.child(
            button(
                tk,
                format!("imports-setup-{}", item.index),
                Variant::Outline,
                Size::Sm,
                Some(&I::ARROW_RIGHT),
                &action,
                true,
            )
            .label(format!("{action} · {number}"))
            .on_press(move |a: &mut App| open_file_setup(a, src.id)),
        );
    }
    let mut card = crate::ui::surface(tk)
        .key(format!("inbox-file-{}", item.index))
        .w_full()
        .padding(tk.r(1.))
        .gap(tk.r(0.5))
        .child(line);
    if !hidden && let Some(form) = inbox.statement.as_ref().filter(|s| s.index == item.index) {
        card = card.child(form.view(tk, item.format == "bank_csv"));
    }
    if !hidden
        && !done
        && item.suggested_source.is_none()
        && item.suggested_sources.is_empty()
        && item.export_group.is_empty()
    {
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
    card
}

fn completed(app: &mut App, index: usize) {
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
    .padding(tk.r(if compact { 0.75 } else { 1.25 }))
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
    let mut body = col().key("inbox-body").w_full().gap(tk.r(0.75)).child(drop);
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
        if !app.prefs.hide_sensitive() && !st.busy() && !st.documents.is_empty() {
            let mut docs = row().w_full().flex_wrap().gap(tk.r(0.5));
            for (i, path) in st.documents.iter().enumerate() {
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let token = Arc::downgrade(&st.documents);
                docs = docs.child(
                    button(
                        tk,
                        format!("inbox-document-{i}"),
                        Variant::Outline,
                        Size::Sm,
                        Some(&I::FILE_TEXT),
                        name,
                        true,
                    )
                    .on_press(move |a: &mut App| {
                        let state = &a.wallets.imports.inbox;
                        if active(a)
                            && !state.busy()
                            && state.preview.is_some()
                            && token.ptr_eq(&Arc::downgrade(&state.documents))
                        {
                            crate::reports::viewer::document::open(
                                a,
                                state.documents[i].clone(),
                                None,
                            );
                        }
                    }),
                );
            }
            body = body.child(docs);
        }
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
            {"index":7,"format":"generic_ledger","status":"needs_input","reason":"map_columns"}
        ],"truncated":false
    })).expect("synthetic inbox scene"));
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

/// The files that open their own review, with the statement's form open.
pub(super) fn scene_reviews(app: &mut App) {
    crate::wallets::scene_route(app, "/imports");
    app.wallets.imports.inbox.paths = vec!["example".into()];
    app.wallets.imports.inbox.preview = Some(serde_json::from_value(json!({
        "files":[
        {"index":1,"format":"bank_csv","status":"needs_input","reason":"review_evidence","rows":84,"digest":"example-1"},
        {"index":2,"format":"wallet_export","status":"needs_input","reason":"wallet_export","digest":"example-2"},
        {"index":3,"format":"sparrow_wallet","status":"needs_input","reason":"own_wallet_file"}
        ],"truncated":false
    })).expect("synthetic reviews"));
    app.wallets.imports.inbox.statement = Some(statement::Form::new(1));
}

pub(super) fn scene_plan(app: &mut App) {
    scene_coverage(app);
    batch::scene(app);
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

    #[test]
    fn coverage_localizes_both_endpoints_and_shows_a_single_day_once() {
        use crate::i18n::{Lang, lang, set_lang};
        let original = lang();
        let mut coverage = Coverage {
            first_date: "2023-02-01".into(),
            last_date: "2024-01-02".into(),
            asset_count: 1,
        };
        set_lang(Lang::De);
        assert_eq!(coverage.dates(), "01.02.2023 – 02.01.2024");
        set_lang(Lang::En);
        assert_eq!(coverage.dates(), "2023-02-01 – 2024-01-02");
        coverage.last_date.clone_from(&coverage.first_date);
        assert_eq!(coverage.dates(), "2023-02-01");
        set_lang(Lang::De);
        assert_eq!(coverage.dates(), "01.02.2023");
        set_lang(original);
    }

    fn start() -> App {
        let mut a = quiet_app();
        a.route = Route("/imports".into());
        a.locked = false;
        a.sent.clear();
        a
    }

    #[test]
    fn wasabi_history_opens_the_file_picker_without_reusing_a_path() {
        let mut a = start();
        let src = source(&a, "wasabi_bundle").unwrap();
        open_file_setup(&mut a, src.id);
        assert_eq!(a.wallets.add.form_for, "wasabi");
        assert_eq!(a.wallets.add.form.wasabi_mode, "bundle-file");
        assert!(a.wallets.add.form.source_file.text.is_empty());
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

    #[test]
    fn opening_an_import_and_asking_stages_the_viewed_file_without_sending() {
        use crate::reports::viewer::document;
        use std::{
            fs,
            time::{Duration, Instant},
        };
        let size = (960., 600.);
        let spec = rune::AppSpec::new("Imports", size, start, |a, cx| {
            let tk = a.tk();
            if document::active(a) {
                document::view(a, cx, &tk)
            } else {
                view(a, cx, &tk)
            }
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        let a = &mut rt.state;
        a.prefs.ai_features = true;
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeWorkspaceId":"w","activeProfileId":"p"}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        let path = std::env::temp_dir().join(format!("chat-import-{}.csv", std::process::id()));
        let data = b"date,amount\n2026-04-04,1250\n2026-04-05,1350\n";
        fs::write(&path, data).unwrap();
        inspect(a, std::slice::from_ref(&path));
        deliver(
            a,
            KIND,
            json!({"files":[{"index":1,"format":"bank_csv","status":"needs_input","reason":"review_evidence","rows":2,"digest":"test"}],"truncated":false}),
        );
        a.sent.clear();
        rt.try_click("inbox-document-0").unwrap();
        assert!(document::active(&rt.state));
        let start = Instant::now();
        while rt.find("document-ask").is_none() {
            assert!(start.elapsed() < Duration::from_secs(5));
            rt.update(|a, tx| {
                document::poll(a, tx);
            });
            rt.frame(0.1);
        }
        fs::remove_file(path).unwrap();
        assert!(rt.state.sent.is_empty());
        let tk = rt.state.tk();
        let x = tk.r(4.);
        let y = tk.r(2.5 + 2.25 + 1.55 * 2.5);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + tk.r(1.55));
        rt.pointer_up(x, y + tk.r(1.55));
        rt.frame(0.1);
        rt.try_click("asst-ask-range").unwrap();
        assert!(rt.state.assistant.draft.text.contains("A2:A3"));
        assert_eq!(rt.state.assistant.uploads[0].bytes.as_slice(), data);
        assert!(
            rt.state
                .sent
                .iter()
                .all(|(k, _)| k == "ui.chat.attachments.upload")
        );
        rt.try_click("document-close").unwrap();
        assert!(rt.state.wallets.imports.inbox.previewing());
        assert!(!document::active(&rt.state));
    }

    fn reviews() -> App {
        let mut a = start();
        inspect(&mut a, &[PathBuf::from("private-path")]);
        deliver(
            &mut a,
            KIND,
            json!({"files":[
            {"index":1,"format":"bank_csv","status":"needs_input","reason":"review_evidence","rows":2,"digest":"bank-hash"},
            {"index":2,"format":"wallet_export","status":"needs_input","reason":"wallet_export","digest":"wallet-hash"},
            {"index":3,"format":"sparrow_wallet","status":"needs_input","reason":"own_wallet_file"}
        ],"truncated":false}),
        );
        a.sent.clear();
        a
    }

    #[test]
    fn a_statement_imports_once_by_its_reviewed_digest_and_only_when_confirmed() {
        const IMPORT: &str = "ui.documents.import_statement";
        let mut a = reviews();
        // The bank panel was open before: its reads outlive leaving the page.
        let reads = &mut a.provenance.sof.bank;
        for q in [&mut reads.suggest, &mut reads.lines] {
            q.current = "asked".into();
            q.cache.insert("asked".into(), json!({}));
        }
        let stale = |a: &App| {
            let reads = &a.provenance.sof.bank;
            [&reads.suggest, &reads.lines].map(|q| q.stale.contains("asked"))
        };
        review(&mut a, 1);
        assert!(a.sent.is_empty());
        let form = a.wallets.imports.inbox.statement.as_mut().unwrap();
        form.account = rune::TextEdit::new(" Giro ");
        statement::submit(&mut a);
        statement::submit(&mut a);
        let scope = a.expected_scope();
        assert_eq!(
            a.sent,
            vec![(
                IMPORT.to_owned(),
                json!({"inbox":{"paths":["private-path"],"index":1,"digest":"bank-hash"},"account":"Giro","expected_scope":scope})
            )]
        );
        // A refusal keeps the form open for another try.
        let id = pending(&a, IMPORT);
        drop_answers(&mut a);
        crate::app::tests::refuse(&mut a, &id, "validation");
        a.pump();
        assert!(a.wallets.imports.inbox.completed.is_empty());
        assert!(a.wallets.imports.inbox.statement.is_some());
        assert_eq!(stale(&a), [false, false]);
        statement::submit(&mut a);
        let id = pending(&a, IMPORT);
        drop_answers(&mut a);
        let done = json!({"lines_new":2,"lines_existing":0,"already_imported":false});
        answer(&mut a, &id, IMPORT, done);
        a.pump();
        assert_eq!(a.wallets.imports.inbox.completed, vec![1]);
        assert!(a.wallets.imports.inbox.statement.is_none());
        assert_eq!(stale(&a), [true, true]);
    }

    #[test]
    fn a_wallet_export_opens_the_descriptor_review_without_its_path() {
        const READ: &str = "ui.wallets.read_public_export";
        let mut a = reviews();
        a.prefs.privacy = Privacy::HideAmounts;
        review(&mut a, 2);
        assert!(a.sent.is_empty());
        a.prefs.privacy = Privacy::Normal;
        review(&mut a, 2);
        let (kind, args) = a.sent.last().unwrap();
        assert_eq!(kind, READ);
        assert_eq!(
            args["inbox"],
            json!({"paths":["private-path"],"index":2,"digest":"wallet-hash"})
        );
        assert!(a.ov.add_open && a.wallets.add.form.source_file.text.is_empty());
        assert!(!a.wallets.add.form.sync_after);
    }

    #[test]
    fn a_sparrow_wallet_file_opens_an_empty_descriptor_form_and_is_never_sent() {
        let mut a = reviews();
        review(&mut a, 3);
        assert!(a.sent.is_empty() && !a.ov.add_open);
        let src = source(&a, "sparrow_wallet").unwrap();
        open_file_setup(&mut a, src.id);
        assert_eq!(a.wallets.add.form_for, "descriptor");
        assert!(a.wallets.add.form.wallet_material.text.is_empty());
        assert!(
            !a.sent
                .iter()
                .any(|(_, args)| args.to_string().contains("private-path"))
        );
    }

    const PLAN: &str = "ui.wallets.inbox_plan";
    const APPLY: &str = "ui.wallets.inbox_apply";

    fn proposed() -> Value {
        json!({"token":"verified","items":[
            {"index":1,"format":"cointracking_csv","label":"Original wallet","new_wallet":false,"save_sync_path":false,"crypto":false,"imported":3,"updated":1,"skipped":4},
            {"index":3,"format":"bitstamp_csv","label":"Bitstamp","new_wallet":true,"save_sync_path":false,"crypto":false,"imported":5,"updated":0,"skipped":0}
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
                "label":"Bitstamp","new_wallet":true,"save_sync_path":false,"crypto":false,"export_group":[1,2],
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
        let files = (1..=120)
            .map(|i| {
                json!({
                    "index":i,"format":"cointracking_csv","status":"ready",
                    "reason":"recognized","digest":format!("source-{i}")
                })
            })
            .collect::<Vec<_>>();
        deliver(&mut a, KIND, json!({"files":files,"truncated":false}));
        batch::request(&mut a);
        let items = (1..=120).map(|i| json!({
            "index":i,"format":"cointracking_csv","new_wallet":true,"save_sync_path":false,"label":format!("History {i}"),
            "crypto":false,"imported":1,"updated":0,"skipped":0
        })).collect::<Vec<_>>();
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
        inspect(&mut a, &[PathBuf::from("new")]);
        crate::wallets::on_leave(&mut a, "/imports");
        deliver(&mut a, KIND, json!({"files":[],"truncated":false}));
        assert!(!a.wallets.imports.inbox.has_selection());
        assert!(a.wallets.imports.inbox.paths.is_empty());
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
    }
}
