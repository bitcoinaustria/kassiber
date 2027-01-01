//! Only a report form can request a layout. Neither a saved path nor an
//! attachment is ever an input. Export re-enters the owning form's gates.
use super::{App, Cx, El, Fmt, Reply, Tk, Value, json, t};
use crate::icons as I;
use crate::provenance::sof;
use crate::reports::{
    ledger::exit_tax,
    viewer::{Chrome, Controls, Paper, Viewer, Zoom},
};
use crate::toastopen::Saved;
use crate::ui::button::{Size, Variant, button, icon_button};
use rune::{col, row, text};

// A click on a disappearing control must not activate its replacement.
const REPEAT_GUARD: f64 = 0.6;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Report(Fmt, bool),
    Exit,
    Funds(sof::Stage),
}
#[derive(Clone, PartialEq)]
pub(super) struct Selection {
    form: Form,
    pub(super) report: &'static str,
    pub(super) original: Value,
    pub(super) scope: Value,
    generation: u64,
    route: String,
    year: i32,
}
pub(crate) struct Preview {
    embedded: bool,
    selection: Selection,
    options: Value,
    viewer: Viewer,
    export: Export,
    history: History,
    settings_open: bool,
    options_ready_at: Option<f64>,
    revoked: bool,
}

impl Preview {
    fn can_toggle(&self, field: &str) -> bool {
        matches!(self.export, Export::Idle)
            && !matches!(self.selection.form, Form::Funds(_))
            // Never delay withdrawing permission to show names.
            && (self.options_ready_at.is_none() || (field == "privacy_mode" && self.shows_identifiers()))
    }

    fn single_grant(&self) -> bool {
        self.shows_identifiers() && self.selection.original["privacy_mode"] == true
    }

    // The form's permission can change after returning. Only the live
    // preview describes its scope alongside the saved file's disclosure.
    fn saved_privacy(&self, file: &Receipt) -> &'static str {
        if file.privacy != "reports:print.named" {
            file.privacy
        } else if self.single_grant() {
            "reports:print.namedOnce"
        } else {
            "reports:print.namedActive"
        }
    }

    fn privacy_scope(&self) -> &'static str {
        if !self.shows_identifiers() && self.revoked {
            if self.selection.form == Form::Exit {
                "reports:print.revokedExit"
            } else {
                "reports:print.revoked"
            }
        } else if !self.shows_identifiers()
            && self.history.versions.last().is_some_and(|v| v.single_grant)
        {
            "reports:print.grantEnded"
        } else if !self.shows_identifiers() {
            "reports:print.privacyScope"
        } else if self.single_grant() {
            "reports:print.privacyHere"
        } else if self.selection.form == Form::Exit {
            "reports:print.privacyExit"
        } else {
            "reports:print.privacyDirect"
        }
    }

    fn shows_identifiers(&self) -> bool {
        // The form omits privacy_mode when names are allowed. The switch
        // sends false explicitly. Both must show the same disclosure.
        !matches!(self.selection.form, Form::Funds(_)) && self.options["privacy_mode"] != true
    }
}

#[derive(Default)]
enum Export {
    #[default]
    Idle,
    Writing,
    Saved(Saved),
}

/// Snapshot only the choices that affect the printed tables. The form
/// remains editable and may describe a different, subsequent export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Contents {
    #[default]
    Other,
    Summary {
        snapshot: bool,
    },
    Wealth {
        valuation: bool,
        wallets: bool,
    },
}

impl Contents {
    pub(super) fn sent(args: &Value) -> Self {
        if let Some(snapshot) = args["include_snapshot"].as_bool() {
            Self::Summary { snapshot }
        } else if let (Some(valuation), Some(wallets)) = (
            args["include_valuation"].as_bool(),
            args["include_wallets"].as_bool(),
        ) {
            Self::Wealth { valuation, wallets }
        } else {
            Self::Other
        }
    }

    fn details(self, privacy: &str) -> Option<String> {
        match self {
            Contents::Other => None,
            Contents::Summary { snapshot } => Some(t(if snapshot {
                "reports:print.withSnapshot"
            } else {
                "reports:print.noSnapshot"
            })),
            Contents::Wealth { valuation, wallets } => Some(format!(
                "{} · {}",
                valuation_label(valuation),
                breakdown_label(wallets, privacy == "reports:print.hidden")
            )),
        }
    }
}

/// Earlier files can only be opened externally or revealed. Never
/// restore their preview sheets, active selection or disclosure grants.
#[derive(Clone, Debug, PartialEq)]
struct Edition {
    book: Saved,
    // Preserve the original copy numbers when a later version reuses a path.
    copies: Vec<Option<Saved>>,
    single_grant: bool,
    contents: Contents,
    privacy: &'static str,
}

#[derive(Clone, Debug, Default)]
struct History {
    versions: Vec<Edition>,
    open: bool,
}

impl History {
    fn forget_destination(&mut self, copy: &Saved) {
        for edition in &mut self.versions {
            for slot in &mut edition.copies {
                if slot.as_ref().is_some_and(|old| old.path == copy.path) {
                    *slot = None;
                }
            }
        }
    }

    fn label(&self) -> String {
        let named = self
            .versions
            .iter()
            .filter(|v| v.privacy == "reports:print.named")
            .count();
        let key = if named > 0 {
            "reports:print.earlierNamed"
        } else {
            "reports:print.earlierHidden"
        };
        crate::i18n::tc(
            key,
            self.versions.len(),
            &[("named", &crate::format::count(named))],
        )
    }
}

/// Owned by the form's result, so the preview and the form select the same
/// file. Only display metadata is kept here, never a document or page.
#[derive(Clone, Debug)]
pub(crate) struct Receipt {
    generation: u64,
    pub(super) title: &'static str,
    privacy: &'static str,
    pub(super) contents: Contents,
    history: History,
    book: Saved,
    copies: Vec<Saved>,
    selected_copy: Option<usize>,
    list_open: bool,
    choice_press: Option<(f32, f32, f64)>,
    collapsed: bool,
    actions_ready_at: Option<f64>,
    warning: Option<&'static str>,
}

impl Receipt {
    fn new(
        app: &App,
        path: &str,
        title: &'static str,
        privacy: &'static str,
        warning: Option<&'static str>,
    ) -> Option<Self> {
        let book = managed_pdf(app, path)?;
        Some(Self {
            book,
            generation: app.book_generation,
            title,
            privacy,
            contents: Contents::Other,
            history: History::default(),
            warning,
            copies: Vec::new(),
            selected_copy: None,
            list_open: false,
            choice_press: None,
            collapsed: false,
            // On the form a second click could write another PDF. In the
            // viewer the same position now holds Done or the file menu.
            actions_ready_at: Some(
                app.clock
                    + if app.reports.print.is_some() {
                        REPEAT_GUARD
                    } else {
                        3.0
                    },
            ),
        })
    }
    pub(crate) fn report(
        app: &App,
        path: &str,
        title: &'static str,
        private: bool,
        contents: Contents,
        warning: Option<&'static str>,
    ) -> Option<Self> {
        let mut receipt = Self::new(
            app,
            path,
            title,
            if private {
                "reports:print.hidden"
            } else {
                "reports:print.named"
            },
            warning,
        )?;
        receipt.contents = contents;
        if let Some(p) = active(app)
            && matches!(&p.export, Export::Saved(book) if book == &receipt.book)
        {
            receipt.history.versions.clone_from(&p.history.versions);
        }
        Some(receipt)
    }

    fn details(&self) -> Option<String> {
        self.contents.details(self.privacy)
    }
    fn funds_privacy(app: &App) -> Option<&'static str> {
        let disclosure = sof::report(app)?.get("disclosure_preview")?;
        Some(Self::funds_disclosure(disclosure))
    }

    fn funds_disclosure(disclosure: &Value) -> &'static str {
        let included = |field: &str| {
            disclosure[field]
                .as_array()
                .is_some_and(|values| !values.is_empty())
        };
        match (included("wallets_named"), included("txids")) {
            (true, true) => "reports:print.named",
            (true, false) => "reports:print.withWallets",
            (false, true) => "reports:print.withIds",
            (false, false) => "reports:print.withoutIds",
        }
    }

    pub(crate) fn funds(app: &App, path: &str) -> Option<Self> {
        Self::new(
            app,
            path,
            "sourceFunds:header.title",
            Self::funds_privacy(app)?,
            None,
        )
    }
    fn confirmation(&self) -> String {
        if self.copies.is_empty() && !self.history.versions.is_empty() {
            crate::i18n::tr(
                "reports:print.editionSaved",
                &[(
                    "number",
                    &crate::format::count(self.history.versions.len() + 1),
                )],
            )
        } else if self.copies.is_empty() {
            t("sourceFunds:case.savedInBook")
        } else {
            crate::i18n::tc("reports:print.copiesSaved", self.copies.len(), &[])
        }
    }

    fn label(&self) -> String {
        match self.selected_copy {
            None => t("reports:print.bookFile"),
            Some(n) => format!("{} {}", t("reports:print.copy"), n + 1),
        }
    }

    fn selected(&self) -> &Saved {
        self.selected_copy
            .and_then(|i| self.copies.get(i))
            .unwrap_or(&self.book)
    }
}

fn busy(app: &App, form: Form) -> bool {
    match form {
        Form::Report(..) => app.reports.report.active.is_some(),
        Form::Exit => app.reports.ledger.exit.active_export.is_some(),
        Form::Funds(_) => app
            .provenance
            .sof
            .case
            .as_ref()
            .is_some_and(|c| c.exporting.is_some()),
    }
}
pub(super) fn table_selection(app: &App, fmt: Fmt) -> Option<Selection> {
    selection(app, Form::Report(fmt, false))
}
fn selection(app: &App, form: Form) -> Option<Selection> {
    if app.locked || app.switching() || app.prefs.hide_sensitive() || app.journals_updating() {
        return None;
    }
    let scope = app.expected_scope();
    if ["workspace_id", "profile_id"]
        .iter()
        .any(|k| scope[*k].as_str().is_none_or(str::is_empty))
    {
        return None;
    }
    let path = app.route.path();
    let (report, original, year) = match form {
        Form::Report(fmt, draft) if path == "/reports" => {
            if !app.reports.report.valid_selection(fmt) {
                return None;
            }
            let year = super::effective_year(app)?;
            let (kind, options) = super::form_request(app, fmt, year, draft);
            let report = match kind {
                "ui.reports.export_xlsx" => "full_xlsx",
                "ui.reports.export_csv" => "full_csv",
                "ui.reports.export_austrian_e1kv_xlsx" => "austrian_e1kv_xlsx",
                "ui.reports.export_austrian_e1kv_csv" => "austrian_e1kv_csv",
                "ui.reports.export_wealth_xlsx" => "wealth_xlsx",
                "ui.reports.export_wealth_csv" => "wealth_csv",
                "ui.reports.export_year_handoff" => "year_handoff",
                "ui.reports.export_summary_pdf" => "summary",
                "ui.reports.export_pdf" => "full",
                "ui.reports.export_austrian_e1kv_pdf" => "austrian_e1kv",
                "ui.reports.export_wealth_pdf" => "wealth",
                _ => return None,
            };
            (report, options, year)
        }
        Form::Exit if path == "/exit-tax" => ("exit_tax", exit_tax::options(app, "pdf"), 0),
        Form::Funds(stage)
            if path == sof::ROUTE
                && stage == sof::stage(app)
                && matches!(stage, sof::Stage::Disclose | sof::Stage::Export)
                && sof::preview_ready(app)
                && (stage != sof::Stage::Export || sof::can_export(app)) =>
        {
            let case = app.provenance.sof.case.as_ref()?;
            (
                "source_funds",
                json!({"review":sof::preview_args(case),"fingerprint":sof::fingerprint(app)?}),
                0,
            )
        }
        _ => return None,
    };
    Some(Selection {
        form,
        report,
        original,
        scope,
        generation: app.book_generation,
        route: app.route.0.clone(),
        year,
    })
}
fn active(app: &App) -> Option<&Preview> {
    let p = app.reports.print.as_ref()?;
    if p.embedded
        && !matches!(p.selection.form, Form::Report(fmt, false) if app.reports.report.dialog == Some(fmt))
    {
        return None;
    }
    if matches!(p.export, Export::Idle) && busy(app, p.selection.form) {
        return None;
    }
    (selection(app, p.selection.form)? == p.selection).then_some(p)
}
fn load(app: &mut App, selection: Selection, options: Value, page: u64, zoom: Zoom) {
    if app.cycle.phase == crate::app::Phase::StartRev {
        // A disclosure change must never leave the old document visible.
        close(app);
        return;
    }
    let args = json!({"report":selection.report,"options":options,"page":page,"expected_scope":selection.scope});
    let ticket = app.send_ticket("ui.reports.preview_layout", args, "reports.print.layout");
    let viewer = Viewer::new(
        page,
        ticket,
        zoom,
        app.reports
            .print
            .as_ref()
            .filter(|p| p.selection == selection)
            .map(|p| {
                (
                    &p.viewer,
                    p.options["include_valuation"] == options["include_valuation"],
                )
            }),
    );
    // Paging a long report must not unlock an export or lose its receipt.
    let (mut history, options_ready_at, export, revoked, settings_open, embedded) = app
        .reports
        .print
        .take()
        .filter(|p| p.selection == selection)
        .map(|p| {
            let export = if p.options == options {
                p.export
            } else {
                Export::Idle
            };
            (
                p.history,
                p.options_ready_at,
                export,
                p.revoked,
                p.settings_open,
                p.embedded,
            )
        })
        .unwrap_or_default();
    history.open = false;
    app.reports.print = Some(Preview {
        embedded,
        selection,
        options,
        viewer,
        history,
        options_ready_at,
        settings_open,
        export,
        revoked,
    });
}
fn show(app: &mut App, form: Form) {
    if !busy(app, form)
        && let Some(s) = selection(app, form)
    {
        set_history_open(app, false);
        let options = s.original.clone();
        load(app, s, options, 1, Zoom::Auto);
    }
}
pub(super) fn open(app: &mut App, fmt: Fmt, draft: bool) {
    show(app, Form::Report(fmt, draft));
}
pub(crate) fn open_exit(app: &mut App) {
    show(app, Form::Exit);
}
fn close(app: &mut App) {
    app.reports.print = None;
}
fn back(app: &mut App) {
    // At narrow widths the export panel sits below the figures. Remounting
    // the form resets scrolling. Reveal the receipt or the disclosure switch.
    app.reports.return_to_export = active(app).and_then(|p| match p.selection.form {
        Form::Report(..) | Form::Exit
            if current_receipt(app).is_some() || previous_receipt(app).is_some() =>
        {
            Some("print-receipt")
        }
        Form::Report(..) => Some("rep-privacy-bar"),
        Form::Exit => Some("et-pdf-private"),
        Form::Funds(_) => None,
    });
    if app.reports.return_to_export == Some("print-receipt") {
        let until = app.clock + 3.;
        if let Some(r) = receipt(app) {
            r.actions_ready_at = Some(until);
        }
    }
    close(app);
}
fn embedded(app: &App) -> Option<&Preview> {
    active(app).filter(|p| p.embedded)
}

pub(super) fn dismiss_inline(app: &mut App) {
    if app.reports.print.as_ref().is_some_and(|p| p.embedded) {
        close(app)
    }
}

// The ticket and the one-PDF grant belong to exactly this selection. A
// wallet, year or format change drops both before the next page is drawn.
fn sync_dialog(app: &mut App) -> bool {
    if app.reports.print.as_ref().is_some_and(|p| !p.embedded) {
        return false;
    }
    let ui = &app.reports.report;
    let desired = ui.dialog.filter(|fmt| fmt.pdf_preview()).and_then(|fmt| {
        let data = ui.current()?.ready()?;
        let austrian = super::model::region(data["jurisdictionCode"].as_str().unwrap_or(""))
            == super::model::Region::At;
        if app.cycle.phase == crate::app::Phase::StartRev
            || super::waiting_for_journals(app)
            || ui.year.is_some_and(|year| data["year"] != year)
            || busy(app, Form::Report(fmt, false))
            || (fmt == Fmt::Pdf && austrian && !ui.full_report && data["e1kvApplies"] == false)
        {
            return None;
        }
        selection(app, Form::Report(fmt, false))
    });
    if app.reports.print.as_ref().map(|p| &p.selection) == desired.as_ref() {
        return false;
    }
    close(app);
    if let Some(selected) = desired {
        let options = selected.original.clone();
        load(app, selected, options, 1, Zoom::Auto);
        if let Some(p) = app.reports.print.as_mut() {
            p.embedded = true;
        }
    }
    true
}

pub(super) fn inline_page(app: &App, tk: &Tk, width: f32, height: f32) -> Paper {
    let Some(p) = embedded(app) else {
        return Paper {
            toolbar: None,
            body: col().size(width, height).center().fill(tk.chrome).child(
                text(t(
                    if app
                        .reports
                        .report
                        .dialog
                        .is_some_and(|fmt| !app.reports.report.valid_selection(fmt))
                    {
                        "reports:files.walletPicker.choose"
                    } else {
                        "reports:print.loading"
                    },
                ))
                .font(tk.tsm(500.))
                .color(tk.muted_fg),
            ),
        };
    };
    p.viewer
        .paper(tk, controls(), [width, height], p.viewer.ready())
}

pub(super) fn inline_notice(app: &App, tk: &Tk) -> Option<El> {
    let p = embedded(app)?;
    if !p.viewer.ready() {
        return None;
    }
    notice(app, tk, p)
}

pub(super) fn single_names(app: &App) -> bool {
    embedded(app).is_some_and(Preview::single_grant)
}

pub(super) fn limit_to_pdf(app: &mut App) {
    app.reports.report.include_identifiers = false;
    // Keep the explicit one-file grant only on this same visible selection.
    if let Some(p) = app.reports.print.as_mut().filter(|p| p.embedded) {
        p.selection.original["privacy_mode"] = json!(true);
    }
}

pub(super) fn toggle_names(app: &mut App) {
    if embedded(app).is_some() {
        toggle_option(app, "privacy_mode");
    }
}

pub(super) fn inline_action(app: &App, tk: &Tk, enabled: bool) -> Option<El> {
    let p = embedded(app)?;
    if p.viewer.failed() {
        return None;
    }
    let ready = p.viewer.ready();
    let (shown, opts) = (p.selection.clone(), p.options.clone());
    let label = if !ready {
        "reports:print.preparing"
    } else if p.viewer.draft() {
        "reports:print.saveDraft"
    } else {
        "reports:print.save"
    };
    let mut button = button(
        tk,
        "rep-export-confirm",
        Variant::Default,
        Size::Sm,
        Some(&I::FILE_DOWN),
        &t(label),
        enabled && ready,
    );
    if enabled && ready {
        button = button.on_press(move |a: &mut App| save(a, &shown, &opts));
    }
    Some(button)
}

pub(crate) fn poll(app: &mut App, tx: &mut rune::Tx) -> bool {
    if let Some(key) = app.reports.return_to_export.take()
        && app.reports.print.is_none()
        && !app.locked
        && !app.switching()
    {
        // A fixed scroll offset overrides Rune's reveal while the page
        // remounts. Restore it only when no saved file needs to be shown.
        if let Some(y) = app.reports.form_scroll.take()
            && key != "print-receipt"
        {
            tx.scroll_to_instant("app-main", 0., y);
        } else {
            tx.scroll_into_view_in("app-main", key);
        }
        return true;
    }
    if matches!(app.route.path(), "/reports" | "/exit-tax" | sof::ROUTE) {
        let now = app.clock;
        if let Some(r) = receipt(app)
            && let Some((_, _, until)) = r.choice_press
        {
            if now >= until {
                r.choice_press = None;
                return true;
            }
            tx.wake_after(std::time::Duration::from_secs_f64(until - now));
        }
        if let Some(r) = receipt(app)
            && let Some(until) = r.actions_ready_at
        {
            if now >= until {
                r.actions_ready_at = None;
                return true;
            }
            tx.wake_after(std::time::Duration::from_secs_f64(until - now));
        }
    }
    if sync_dialog(app) {
        return true;
    }
    if app.reports.print.is_none() {
        return false;
    }
    if active(app).is_none_or(|p| match p.export {
        Export::Writing => !busy(app, p.selection.form),
        Export::Saved(_) => current_receipt(app).is_none(),
        Export::Idle => false,
    }) {
        close(app);
        return true;
    }
    // Until the revision reply advances book_generation the visible pages
    // can still belong to the previous snapshot.
    if app.cycle.phase != crate::app::Phase::StartRev
        && let Some(p) = active(app)
        && let Some(page) = p.viewer.needed()
    {
        let args = json!({"report":p.selection.report,"options":p.options,"page":page,"expected_scope":p.selection.scope});
        let ticket = app.send_ticket("ui.reports.preview_layout", args, "reports.print.layout");
        app.reports
            .print
            .as_mut()
            .unwrap()
            .viewer
            .fetch(page, ticket);
    }
    let Some(p) = app.reports.print.as_mut() else {
        return false;
    };
    let mut changed = p.viewer.poll(tx);
    if let Some(until) = p.options_ready_at {
        if app.clock >= until {
            p.options_ready_at = None;
            changed = true;
        } else {
            tx.wake_after(std::time::Duration::from_secs_f64(until - app.clock));
        }
    }
    changed
}
pub(crate) fn reply(app: &mut App, r: &Reply) {
    super::sheets::reply(app, r);
    if app.cycle.phase != crate::app::Phase::StartRev
        && let Some(viewer) = active(app).and_then(|p| p.viewer.response(app, r))
        && let Some(p) = app.reports.print.as_mut()
    {
        p.viewer.receive(viewer, r);
    }
}
fn request(app: &mut App, page: u64) {
    if !active(app).is_some_and(|p| p.viewer.ready()) {
        return;
    }
    if let Some(p) = app.reports.print.as_mut() {
        p.viewer.select(page, true);
    }
}
fn toggle_option(app: &mut App, field: &str) {
    let Some(p) = active(app) else { return };
    if !p.can_toggle(field) {
        return;
    }
    let mut options = p.options.clone();
    options[field] = json!(options[field] != true);
    let (mut source, page, zoom) = (p.selection.clone(), p.viewer.page(), p.viewer.zoom);
    // Withdrawing permission also protects the next direct export. Never
    // propagate an opt-in or any other preview-only option back to the form.
    if field == "privacy_mode" && options[field] == true && source.original[field] != true {
        match source.form {
            Form::Report(..) => {
                app.reports.report.include_identifiers = false;
                app.reports.report.hidden_by_preview = true;
            }
            Form::Exit => exit_tax::hide_pdf_identifiers(app),
            Form::Funds(_) => return,
        }
        source.original[field] = json!(true);
        if selection(app, source.form).as_ref() != Some(&source) {
            close(app);
            return;
        }
        // Keep the zoom and heading through the same-frame page replacement.
        if let Some(p) = app.reports.print.as_mut() {
            p.selection = source.clone();
            p.revoked = true;
        }
    }
    load(app, source, options, page, zoom);
}
fn save(app: &mut App, shown: &Selection, options: &Value) {
    if !active(app).is_some_and(|p| {
        matches!(p.export, Export::Idle)
            && p.options_ready_at.is_none()
            && p.viewer.ready()
            && &p.selection == shown
            && &p.options == options
    }) {
        return;
    }
    if let Some(p) = app.reports.print.as_mut() {
        p.embedded = false;
        p.export = Export::Writing;
    }
    match shown.form {
        Form::Report(fmt, draft) => {
            let (kind, _) = super::form_request(app, fmt, shown.year, draft);
            super::send_export(app, fmt, shown.year, draft, kind, options.clone());
        }
        Form::Exit => exit_tax::send_export(app, "pdf", options.clone()),
        Form::Funds(sof::Stage::Disclose) if sof::inline_pdf(app) => {
            sof::confirm_pdf(app, &sof::recipe_key(app))
        }
        Form::Funds(sof::Stage::Disclose) => sof::forward(app),
        Form::Funds(sof::Stage::Export) if !sof::selected_originals(app) => sof::export(app, false),
        Form::Funds(_) => {}
    }
    // Extra disclosures go back to review. Only an actual write keeps
    // the viewer open, including the two-step case save and PDF export.
    if !busy(app, shown.form) {
        close(app);
    }
}

fn new_version(app: &mut App, tx: &mut rune::Tx) {
    let Some(p) = active(app) else { return };
    let Some(r) = current_receipt(app) else {
        return;
    };
    if busy(app, p.selection.form) {
        return;
    }
    if matches!(p.selection.form, Form::Funds(_)) {
        close(app);
        sof::go_stage(app, sof::Stage::Disclose);
        return;
    }
    // The new controls may occupy the old button's exact hit area. Keep
    // the guard through paging, redraws and an immediate privacy reset.
    tx.instant();
    let reset_names = p.single_grant();
    let (privacy, contents) = (r.privacy, r.contents);
    let copies = r.copies.iter().cloned().map(Some).collect();
    if let Some(p) = app.reports.print.as_mut()
        && let Export::Saved(book) = std::mem::take(&mut p.export)
    {
        p.history.open = false;
        p.revoked = false;
        p.history.versions.push(Edition {
            book,
            copies,
            single_grant: reset_names,
            privacy,
            contents,
        });
        p.options_ready_at = Some(tx.clock().max(app.clock) + REPEAT_GUARD);
    }
    if reset_names {
        // A preview-only grant ended when its PDF was saved. Discard its
        // sheets synchronously, retaining page, zoom and table options.
        toggle_option(app, "privacy_mode");
    }
}

fn previous_receipt(app: &App) -> Option<&Receipt> {
    let p = active(app)?;
    let r = form_receipt(app)?;
    (matches!(p.export, Export::Idle) && p.history.versions.last()?.book == r.book).then_some(r)
}

fn history(app: &App) -> Option<&History> {
    if app.reports.print.is_some() {
        Some(&active(app)?.history)
    } else {
        Some(&current_receipt(app)?.history)
    }
}

fn set_history_open(app: &mut App, open: bool) {
    if active(app).is_some() {
        if let Some(p) = app.reports.print.as_mut() {
            p.history.open = open;
        }
    } else if let Some(r) = receipt(app) {
        r.list_open = false;
        r.history.open = open;
    }
}

// A second press on a dialog trigger can hit the backdrop or a choice.
// Protect the same small area in both directions. Keyboard and assistive
// actions have no pointer position and always pass through.
const REPEAT_RADIUS: f32 = 6.;

fn accept_choice_press(app: &mut App, tx: &rune::Tx) -> bool {
    let now = app.clock.max(tx.clock());
    let Some(r) = receipt(app) else { return false };
    let point = tx.press_point();
    if let (Some((x, y, until)), Some(p)) = (r.choice_press, point)
        && now < until
        && (p.window_x - x).abs() <= REPEAT_RADIUS
        && (p.window_y - y).abs() <= REPEAT_RADIUS
    {
        return false;
    }
    r.choice_press = point.map(|p| (p.window_x, p.window_y, now + REPEAT_GUARD));
    true
}

fn dismiss_choices(app: &mut App, tx: &mut rune::Tx) {
    if accept_choice_press(app, tx) {
        set_history_open(app, false);
        tx.instant();
    }
}

// After dismissal the form is live again, including links behind the list.
fn guard_choice(r: &Receipt, layer: &mut Vec<El>) {
    if let Some((x, y, _)) = r.choice_press
        && !r.list_open
        && !r.history.open
    {
        layer.push(
            rune::el()
                .key("print-repeat-click")
                .absolute(x - REPEAT_RADIUS, y - REPEAT_RADIUS)
                .size(2. * REPEAT_RADIUS, 2. * REPEAT_RADIUS)
                .a11y_hidden()
                .on_press(|_: &mut App| {}),
        );
    }
}

fn disclosure(tk: &Tk, key: &'static str) -> El {
    if matches!(
        key,
        "reports:print.named"
            | "reports:print.namedOnce"
            | "reports:print.namedActive"
            | "reports:print.withIds"
            | "reports:print.withWallets"
    ) {
        let label = if key == "reports:print.namedActive" {
            col()
                .child(
                    text(t("reports:print.named"))
                        .font(tk.txs(600.))
                        .color(tk.warn.text),
                )
                .child(text(t(key)).font(tk.txs(500.)).color(tk.warn.text))
        } else {
            text(t(key)).font(tk.txs(600.)).color(tk.warn.text)
        };
        row()
            .center_y()
            .gap(tk.r(0.25))
            .child(crate::ui::ic(&I::EYE, tk.r(0.875), tk.warn.text))
            .child(label)
    } else {
        text(t(key)).font(tk.txs(500.)).color(tk.muted_fg)
    }
}

fn previous_menu(app: &App, tk: &Tk, layer: &mut Vec<El>) -> Option<El> {
    use crate::ui::popup;
    const KEY: &str = "print-previous";
    let prior = history(app)?;
    if prior.versions.is_empty() {
        return None;
    }
    let open = prior.open;
    let in_viewer = app.reports.print.is_some();
    let generation = app.book_generation;
    if open {
        let mut menu = popup::Popup::menu(KEY, |a| set_history_open(a, false));
        for (index, edition) in prior.versions.iter().enumerate().rev() {
            if index + 1 < prior.versions.len() {
                menu.add(rune::el().w_full().h(1.).my(tk.r(0.375)).fill(tk.border));
            }
            let title = crate::i18n::tr(
                "reports:print.edition",
                &[("number", &crate::format::count(index + 1))],
            );
            menu.add(
                col()
                    .w_full()
                    .px(tk.r(0.5))
                    .py(tk.r(0.375))
                    .gap(tk.r(0.25))
                    .child(
                        row()
                            .w_full()
                            .flex_wrap()
                            .gap(tk.r(0.5))
                            .center_y()
                            .child(text(title.clone()).font(tk.tsm(600.)).color(tk.fg))
                            .child(disclosure(tk, edition.privacy)),
                    )
                    .children(
                        edition
                            .contents
                            .details(edition.privacy)
                            .map(|details| text(details).font(tk.txs(500.)).color(tk.fg).wrap()),
                    )
                    .child(
                        text(edition.book.name())
                            .font(tk.txs(400.))
                            .color(tk.muted_fg)
                            .wrap_anywhere(),
                    ),
            );
            let files = std::iter::once(Some(&edition.book))
                .chain(edition.copies.iter().map(Option::as_ref));
            for (number, file) in files.enumerate() {
                let Some(file) = file else {
                    let note = crate::i18n::tr(
                        "reports:print.copyReplaced",
                        &[("number", &crate::format::count(number))],
                    );
                    menu.add(
                        text(note)
                            .font(tk.txs(400.))
                            .color(tk.muted_fg)
                            .px(tk.r(0.5))
                            .py(tk.r(0.375))
                            .wrap(),
                    );
                    continue;
                };
                let mut prefix = format!("print-prior-{}", index + 1);
                let mut description = title.clone();
                if number > 0 {
                    prefix.push_str(&format!("-copy-{number}"));
                    let label = format!("{} · {}", copy_label(file, number), display_path(file));
                    description.push_str(&format!(" · {label}"));
                    menu.add(
                        text(label)
                            .font(tk.txs(500.))
                            .color(tk.fg)
                            .px(tk.r(0.5))
                            .py(tk.r(0.375))
                            .wrap_anywhere(),
                    );
                }
                for action in crate::toastopen::actions(Some(file.clone())) {
                    let target = file.clone();
                    let icon = if action.id == "open" {
                        &I::EXTERNAL_LINK
                    } else {
                        &I::FOLDER_OPEN
                    };
                    let key = format!("{prefix}-{}", action.id);
                    let item = row()
                        .w_full()
                        .center_y()
                        .gap(tk.r(0.5))
                        .h(tk.r(1.875))
                        .px(tk.r(0.5))
                        .radius(tk.r(0.375))
                        .hover(tk.accent)
                        .focus_highlight(tk.accent)
                        .role("menuitem")
                        .label(format!("{} · {description}", action.name))
                        .child(crate::ui::ic(icon, tk.r(0.875), tk.fg))
                        .child(text(action.label.clone()).font(tk.tsm(500.)).color(tk.fg))
                        .on_press(move |a: &mut App, tx: &mut rune::Tx| {
                            if a.book_generation == generation
                                && history(a)
                                    .filter(|h| h.open)
                                    .and_then(|h| h.versions.get(index))
                                    .and_then(|entry| {
                                        if number == 0 {
                                            Some(&entry.book)
                                        } else {
                                            entry.copies.get(number - 1)?.as_ref()
                                        }
                                    })
                                    == Some(&target)
                            {
                                if !in_viewer && !accept_choice_press(a, tx) {
                                    return;
                                }
                                set_history_open(a, false);
                                if !in_viewer {
                                    tx.instant();
                                    popup::refocus(tx, KEY);
                                }
                                (action.run)(a);
                            }
                        });
                    menu.item(item, key, action.label, true, false);
                }
            }
        }
        file_choices(tk, layer, menu, in_viewer, prior.label(), tk.r(23.));
    }
    let named = prior
        .versions
        .iter()
        .any(|e| e.privacy == "reports:print.named");
    if in_viewer {
        let trigger = icon_button(
            tk,
            KEY,
            Variant::Ghost,
            tk.r(2.),
            &I::HISTORY,
            tk.r(1.125),
            prior.label(),
        );
        let trigger = if named {
            trigger
                .fill(tk.warn.bg)
                .border(1., tk.warn.text.alpha(0.65))
        } else {
            trigger
        };
        return Some(popup::trigger(trigger, popup::Kind::Menu, open, move |a| {
            set_history_open(a, !open)
        }));
    }
    let trigger = crate::ui::button::button_trailing(
        tk,
        KEY,
        Variant::Outline,
        Size::Xs,
        Some(&I::HISTORY),
        &prior.label(),
        &I::ELLIPSIS,
        true,
    )
    .h(tk.r(1.5));
    let trigger = if named {
        trigger
            .fill(tk.warn.bg)
            .border(1., tk.warn.text.alpha(0.65))
    } else {
        trigger
    };
    let trigger = popup::trigger_tx(trigger, popup::Kind::Menu, open, move |a, tx| {
        if accept_choice_press(a, tx) {
            set_history_open(a, !open);
        }
    });
    Some(row().w_full().child(trigger))
}

fn managed_pdf(app: &App, path: &str) -> Option<Saved> {
    let file = super::managed(app, std::path::Path::new(path)).ok()?;
    if file.extension()? != "pdf" {
        return None;
    }
    Saved::new(file.to_str()?, true)
}

/// Only the explicit return action carries a completed PDF into Reports.
/// No case, attachment, disclosure choice or page drawing travels with it.
pub(crate) fn return_with_funds_pdf(app: &mut App) {
    if app.route.path() != sof::ROUTE
        || app.reports.print.is_some()
        || busy(app, Form::Funds(sof::stage(app)))
    {
        return;
    }
    let Some(mut pdf) = current_receipt(app).cloned() else {
        return;
    };
    pdf.choice_press = None;
    pdf.list_open = false;
    pdf.collapsed = false;
    app.navigate("/reports");
    if app.route.path() == "/reports" && app.book_generation == pdf.generation {
        app.reports.report.funds_pdf = Some(pdf);
    }
}

fn form_receipt(app: &App) -> Option<&Receipt> {
    if app.locked || app.switching() || app.prefs.hide_sensitive() {
        return None;
    }
    let r = match app.route.path() {
        "/reports" => {
            let ui = &app.reports.report;
            ui.funds_pdf
                .as_ref()
                .or_else(|| ui.status.as_ref()?.pdf.as_ref())?
        }
        "/exit-tax" => app.reports.ledger.exit.status.as_ref()?.pdf.as_ref()?,
        sof::ROUTE => sof::completed(app)?.pdf.as_ref()?,
        _ => return None,
    };
    if app.book_generation != r.generation {
        return None;
    }
    Some(r)
}

pub(crate) fn current_receipt(app: &App) -> Option<&Receipt> {
    let r = form_receipt(app)?;
    if app.reports.print.is_some()
        && !matches!(&active(app)?.export, Export::Saved(book) if book == &r.book)
    {
        return None;
    }
    Some(r)
}

fn receipt(app: &mut App) -> Option<&mut Receipt> {
    current_receipt(app)?;
    match app.route.path() {
        "/reports" => {
            let ui = &mut app.reports.report;
            ui.funds_pdf
                .as_mut()
                .or_else(|| ui.status.as_mut()?.pdf.as_mut())
        }
        "/exit-tax" => app.reports.ledger.exit.status.as_mut()?.pdf.as_mut(),
        sof::ROUTE => app
            .provenance
            .sof
            .case
            .as_mut()?
            .completed
            .as_mut()?
            .pdf
            .as_mut(),
        _ => None,
    }
}

fn copy_to(app: &mut App, book: &Saved, dest: &std::path::Path) -> Result<(), String> {
    // The dialog can outlive the selection. Never copy a different receipt.
    if receipt(app).is_none_or(|r| r.book != *book) {
        return Ok(());
    }
    let copy = copy_pdf(app, book, dest)?;
    // Only a successful write supersedes a destination. Both the live
    // preview and the form retain the history across version changes.
    if let Some(p) = app.reports.print.as_mut() {
        p.history.forget_destination(&copy);
    }
    if let Some(r) = receipt(app) {
        r.history.forget_destination(&copy);
        // Replacing a copy at the same path keeps its place in the list.
        let index = r
            .copies
            .iter()
            .position(|f| f.path == copy.path)
            .unwrap_or_else(|| {
                r.copies.push(copy);
                r.copies.len() - 1
            });
        r.selected_copy = Some(index);
        r.list_open = false;
        r.history.open = false;
    }
    Ok(())
}

fn copy_pdf(app: &mut App, book: &Saved, dest: &std::path::Path) -> Result<Saved, String> {
    if super::has_report_extension(dest)
        && !dest
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("pdf"))
    {
        return Err(t("reports:print.pdfOnly"));
    }
    let path = super::save_copy(app, &book.path, dest)?;
    Saved::new(&path, false)
        .filter(|s| {
            !s.dir
                && s.path != book.path
                && s.path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        })
        .ok_or_else(|| t("chrome:notifications.action.savedFileChanged"))
}

fn ask_copy(app: &mut App, tx: &mut rune::Tx) {
    let Some(r) = current_receipt(app) else {
        return;
    };
    let book = r.book.clone();
    let from_viewer = app.reports.print.is_some();
    let options = rune::FileDialogOptions {
        title: t("reports:files.saveDialogTitle"),
        file_name: Some(book.name()),
        ..Default::default()
    }
    .filter("PDF", &["pdf"]);
    tx.save_file(options, move |a: &mut App, result, _| {
        let outcome = match result {
            Ok(Some(dest)) if from_viewer == a.reports.print.is_some() => copy_to(a, &book, &dest),
            Ok(Some(_)) => return,
            Ok(None) => return,
            Err(e) => Err(e.to_string()),
        };
        if let Err(message) = outcome {
            a.toast(
                crate::app::ToastTone::Error,
                &t("chrome:notifications.feedback.reportSaveFailed"),
                Some(message),
                Some("print-copy-error"),
            );
        }
    });
}

/// The service already wrote the book's PDF. The native dialog only saves
/// an additional copy. Never feed either path back into the renderer.
pub(crate) fn exported(app: &mut App, tag: &str, reply: &Reply) {
    let Some(p) = active(app) else { return };
    if !matches!(p.export, Export::Writing)
        || !matches!(
            (p.selection.form, tag),
            (Form::Report(..), "reports.report.export")
                | (Form::Exit, "reports.ledger.exit.export")
                | (Form::Funds(_), "provenance.sof.export")
        )
    {
        return;
    }
    let saved = reply.data["file"]
        .as_str()
        .filter(|_| reply.error.is_none())
        .and_then(|path| managed_pdf(app, path));
    if let Some(saved) = saved
        && let Some(p) = app.reports.print.as_mut()
    {
        // The same destination cannot represent two distinct versions.
        p.history.versions.retain(|version| version.book != saved);
        p.history.open = false;
        p.export = Export::Saved(saved);
    } else {
        // The owning page presents failures and any explicit draft retry.
        close(app);
    }
}
fn zoom(app: &mut App, z: Zoom) {
    if let Some(p) = app.reports.print.as_mut() {
        p.viewer.set_zoom(z);
    }
}
pub(crate) fn on_key(app: &mut App, ev: &rune::KeyEvent) -> bool {
    if app.reports.print.as_ref().is_some_and(|p| p.embedded) {
        if app.reports.report.popup.is_some() {
            if ev.key == rune::Key::Escape {
                app.reports.report.popup = None;
                return true;
            }
            return false;
        }
        if ev.key == rune::Key::Escape {
            super::files::escape(app);
            return true;
        }
    }
    if active(app).is_some_and(|p| p.settings_open) {
        if ev.key == rune::Key::Escape {
            close_settings(app);
            return true;
        }
        return false;
    }
    if history(app).is_some_and(|h| h.open) {
        if ev.key == rune::Key::Escape {
            set_history_open(app, false);
            return true;
        }
        return false;
    }
    if let Some(r) = receipt(app).filter(|r| r.list_open) {
        if ev.key == rune::Key::Escape {
            r.list_open = false;
            return true;
        }
        return false;
    }
    if ev.key == rune::Key::Escape {
        back(app);
        return true;
    }
    if let Some(action) = active(app).and_then(|p| p.viewer.shortcut(ev)) {
        action.apply(app, controls());
        return true;
    }
    false
}
pub(crate) fn just_saved(app: &App, title: &str) -> bool {
    current_receipt(app).is_some_and(|r| r.title == title && r.actions_ready_at.is_some())
}

pub(crate) struct DirectSave {
    pub enabled: bool,
    pub loading: bool,
    pub just_saved: bool,
    pub draft: bool,
}

pub(crate) fn actions(
    tk: &Tk,
    key: &str,
    state: DirectSave,
    preview: fn(&mut App),
    direct: fn(&mut App),
) -> El {
    let DirectSave {
        enabled,
        loading,
        just_saved,
        draft,
    } = state;
    let open = icon_button(
        tk,
        key,
        Variant::Ghost,
        tk.r(2.),
        &I::EYE,
        tk.r(1.),
        t("reports:print.open"),
    );
    let can_save = enabled && !loading && !just_saved;
    let (glyph, caption) = if loading {
        (&I::HOURGLASS, "common:state.saving")
    } else if just_saved {
        (&I::CHECK, "reports:print.done")
    } else if draft {
        (&I::FILE_DOWN, "reports:print.saveDraft")
    } else {
        (&I::FILE_DOWN, "reports:print.save")
    };
    let save = icon_button(
        tk,
        format!("{key}-direct"),
        Variant::Ghost,
        tk.r(2.),
        glyph,
        tk.r(1.),
        t(caption),
    );
    row()
        .center_y()
        .gap(tk.r(0.25))
        .child(if enabled {
            open.on_press(move |a: &mut App, tx: &mut rune::Tx| {
                tx.instant();
                preview(a);
            })
        } else {
            open.disabled(true).opacity(0.5)
        })
        .child(if can_save {
            save.description(t("reports:print.direct")).on_press(direct)
        } else {
            save.disabled(true)
                .opacity(if just_saved { 1. } else { 0.5 })
        })
}
pub(crate) fn sof_action(app: &App, tk: &Tk) -> El {
    if app.prefs.hide_sensitive() {
        return rune::el();
    }
    let form = Form::Funds(sof::stage(app));
    button(
        tk,
        "sof-preview-pdf",
        Variant::Outline,
        Size::Sm,
        Some(&I::EYE),
        &t("reports:print.open"),
        !busy(app, form) && selection(app, form).is_some(),
    )
    .on_press(move |a: &mut App, tx: &mut rune::Tx| {
        tx.instant();
        show(a, form);
    })
}
pub(crate) fn names_status(included: bool) -> String {
    t(if included {
        "reports:print.named"
    } else {
        "reports:print.hidden"
    })
}

pub(crate) fn report_switch(tk: &Tk, key: &str, on: bool, label: &str) -> El {
    let toggle = crate::ui::switch(tk, key, on, label);
    // Keep the off track visible against both the page and the white thumb.
    if on {
        toggle
    } else {
        toggle.fill(super::view::hexc("#767676"))
    }
}

pub(super) fn valuation_label(enabled: bool) -> String {
    t(if enabled {
        "reports:files.wealth.valuationOn"
    } else {
        "reports:files.wealth.valuationOff"
    })
}

pub(super) fn breakdown_label(enabled: bool, private: bool) -> String {
    t(if !enabled {
        "reports:files.wealth.walletsOff"
    } else if private {
        "reports:print.custody"
    } else {
        "reports:files.wealth.walletsOn"
    })
}

fn close_settings(app: &mut App) {
    if let Some(p) = app.reports.print.as_mut() {
        p.settings_open = false;
    }
}

// Only an existing grant can be changed directly from the toolbar. A
// second click in the same place must never opt back in.
fn grant_status(tk: &Tk, p: &Preview) -> Option<El> {
    let scope = p.privacy_scope();
    if !p.shows_identifiers() {
        return (scope != "reports:print.privacyScope").then(|| {
            text(t(scope))
                .font(tk.txs(500.))
                .color(tk.muted_fg)
                .role("status")
        });
    }
    let label = t(if p.single_grant() {
        "reports:print.namedOnce"
    } else {
        "reports:print.named"
    });
    let help = format!("{} {}", t(scope), t("reports:print.revoke"));
    let mut caption = col().child(text(label.clone()).font(tk.txs(600.)).color(tk.warn.text));
    if !p.single_grant() {
        caption = caption.child(text(t(scope)).font(tk.txs(400.)).color(tk.warn.text));
    }
    let grant = row()
        .key("print-privacy_mode")
        .center_y()
        .gap(tk.r(0.375))
        .px(tk.r(0.5))
        .min_h(tk.r(2.))
        .radius(tk.r(1.))
        .child(crate::ui::ic(&I::EYE, tk.r(0.875), tk.warn.text))
        .child(caption);
    if !p.can_toggle("privacy_mode") {
        return Some(grant.role("status"));
    }
    Some(
        crate::ui::button::surface(tk, grant, Variant::Ghost)
            .role("button")
            .focusable(true)
            .label(format!("{label} · {}", t("reports:print.revoke")))
            .description(t(scope))
            .help(help)
            .child(crate::ui::ic(&I::X, tk.r(0.875), tk.warn.text))
            .on_press(|a: &mut App, tx: &mut rune::Tx| {
                if active(a).is_some_and(Preview::shows_identifiers) {
                    tx.instant();
                    toggle_option(a, "privacy_mode");
                }
            }),
    )
}

fn options(tk: &Tk, p: &Preview, layer: &mut Vec<El>) -> El {
    use crate::ui::{
        kit_menu::{self, Entry, Item},
        popup::TriggerExt,
    };
    const KEY: &str = "print-settings";
    let trigger = icon_button(
        tk,
        KEY,
        Variant::Ghost,
        tk.r(2.),
        &I::SLIDERS_HORIZONTAL,
        tk.r(1.125),
        t("reports:print.settings"),
    )
    .menu_trigger(p.settings_open, |a| {
        if let Some(p) = a.reports.print.as_mut() {
            p.settings_open = !p.settings_open;
        }
    });
    if matches!(p.selection.form, Form::Funds(_)) {
        if p.settings_open {
            let change = Item::new(t("reports:print.editSelection"))
                .icon(&I::PENCIL)
                .disabled(!matches!(p.export, Export::Idle))
                .on_select_tx(|a, tx| {
                    if active(a).is_some_and(|p| {
                        matches!(p.selection.form, Form::Funds(_))
                            && matches!(p.export, Export::Idle)
                    }) {
                        tx.instant();
                        close(a);
                        sof::go_stage(a, sof::Stage::Disclose);
                    }
                });
            kit_menu::mount(
                tk,
                layer,
                KEY,
                KEY,
                rune_kit::Placement::BottomEnd,
                tk.r(0.25),
                tk.r(12.),
                vec![Entry::Item(change)],
                std::rc::Rc::new(close_settings),
            );
        }
        return trigger;
    }
    if p.settings_open {
        let item = |field: &'static str, label: &str, checked: bool| {
            Item::new(t(label))
                .checked(checked)
                .disabled(!p.can_toggle(field))
                .on_select_tx(move |a, tx| {
                    tx.instant();
                    if field == "privacy_mode" && checked {
                        // A repeated click after revocation must not grant access again.
                        close_settings(a);
                    }
                    toggle_option(a, field);
                })
        };
        let mut entries = Vec::new();
        match Contents::sent(&p.options) {
            Contents::Other => {}
            Contents::Summary { snapshot } => {
                entries.push(Entry::Item(item(
                    "include_snapshot",
                    "reports:print.today",
                    snapshot,
                )));
            }
            Contents::Wealth { valuation, wallets } => {
                entries.push(Entry::Item(item(
                    "include_valuation",
                    "reports:files.wealth.includeValuation",
                    valuation,
                )));
                entries.push(Entry::Item(item(
                    "include_wallets",
                    if p.shows_identifiers() {
                        "reports:files.wealth.walletsOn"
                    } else {
                        "reports:print.custody"
                    },
                    wallets,
                )));
            }
        }
        if !entries.is_empty() {
            entries.push(Entry::Sep);
        }
        let names = if p.shows_identifiers() && !p.single_grant() {
            item("privacy_mode", "reports:print.includeNames", true)
                .description(t("reports:print.revokeScope"))
        } else {
            item(
                "privacy_mode",
                "reports:print.privacyScope",
                p.shows_identifiers(),
            )
        };
        entries.push(Entry::Item(names));
        kit_menu::mount(
            tk,
            layer,
            KEY,
            KEY,
            rune_kit::Placement::BottomEnd,
            tk.r(0.25),
            tk.r(14.5),
            entries,
            std::rc::Rc::new(close_settings),
        );
    }
    trigger
}

fn copy_label(file: &Saved, number: usize) -> String {
    let folder = file
        .path
        .parent()
        .and_then(|dir| dir.file_name())
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    format!("{} {number} · {folder}", t("reports:print.copy"))
}

fn display_path(file: &Saved) -> String {
    if file.managed {
        return std::path::Path::new("exports/reports")
            .join(file.name())
            .display()
            .to_string();
    }
    crate::daemon::home_dir()
        .and_then(|home| file.path.strip_prefix(home).ok())
        .map(|relative| {
            std::path::Path::new("~")
                .join(relative)
                .display()
                .to_string()
        })
        .unwrap_or_else(|| file.path.display().to_string())
}

fn short_path(file: &Saved) -> String {
    if file.managed {
        return file.name();
    }
    file.path
        .parent()
        .and_then(|dir| dir.file_name())
        .map(|dir| {
            std::path::Path::new(dir)
                .join(file.name())
                .display()
                .to_string()
        })
        .unwrap_or_else(|| file.name())
}

// The form can be scrolled to either edge, and its status column can be
// narrower than a file path. Keep its scroll and the triggering row fixed.
fn file_choices(
    tk: &Tk,
    layer: &mut Vec<El>,
    menu: crate::ui::popup::Popup,
    in_viewer: bool,
    label: String,
    width: f32,
) {
    use crate::shell;
    if in_viewer {
        menu.max_h(tk.r(30.)).mount(
            tk,
            layer,
            col().w(width).label(label),
            |list| {
                crate::shell::glass(tk, col().min_h(0.).padding(tk.r(0.25)).child(list))
                    .fill(tk.popover)
            },
            rune_kit::Placement::BottomEnd,
            4.,
        );
        return;
    }
    const KEY: &str = "print-file-choices";
    let close = |a: &mut App| set_history_open(a, false);
    let [w, h] = rune::memo::layout_size("kit-root")
        .or_else(|| rune::memo::layout_size("app-main"))
        .unwrap_or([850., 800.]);
    let width = tk.r(35.).min(w - tk.r(2.));
    let top = shell::dialog_top_centered(tk, h, KEY);
    let (list, keys) = menu.finish(tk, col().w_full().min_w(0.).label(label.clone()));
    let anchor = keys.anchor().to_owned();
    let dismiss = crate::ui::button::icon_button(
        tk,
        "print-choices-close",
        Variant::Ghost,
        tk.r(1.75),
        &I::X,
        tk.r(0.875),
        t("common:actions.close"),
    )
    .on_press(dismiss_choices);
    // Keep the backdrop inside the modal. Rune's automatic outside
    // dismissal runs before a backdrop press can check its position.
    let dialog = col()
        .key("print-choices-dialog")
        .transition_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
        .pin(Some(0.), Some(0.), Some(0.), Some(0.))
        .role("dialog")
        .label(label.clone())
        .modal(false, close)
        .focus_return(anchor)
        .on_key(move |a: &mut App, ev: &rune::KeyEvent, tx: &mut rune::Tx| {
            ev.key != rune::Key::Tab && keys.key(a, ev, tx)
        })
        .child(
            shell::sheet_backdrop(tk, "print-choices-scrim")
                .on_press(dismiss_choices)
                .a11y_hidden(),
        );
    let panel = col()
        .key(KEY)
        .w(width)
        .on_press(|_: &mut App| {})
        .child(shell::popover_header(tk, &label, None, Some(dismiss)))
        .child(
            col()
                .w_full()
                .padding(tk.r(0.5))
                .max_h((shell::dialog_max_h(tk, h) - tk.r(5.)).max(tk.r(6.)))
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        );
    layer.push(
        dialog.child(shell::centered(
            shell::glass_surface(tk, panel)
                .fill(tk.popover)
                .transition_motion(rune::Anim::INSTANT, rune::Anim::INSTANT),
            w,
            width,
            top,
        )),
    );
}

fn file_selector(tk: &Tk, r: &Receipt, viewer: Option<Form>, layer: &mut Vec<El>) -> El {
    let in_viewer = viewer.is_some();
    use crate::ui::popup::{Kind, Popup};
    const ANCHOR: &str = "print-files";
    let selected = r.selected();
    let label = r.label();
    let filename = short_path(selected);
    if r.list_open && (in_viewer || !r.copies.is_empty()) {
        let close = |a: &mut App| {
            if let Some(r) = receipt(a) {
                r.list_open = false;
            }
        };
        let mut menu = if in_viewer {
            let mut menu = Popup::menu(ANCHOR, close);
            file_actions(tk, r, &mut menu, matches!(viewer, Some(Form::Funds(_))));
            menu
        } else {
            let mut menu = Popup::listbox(ANCHOR, close);
            let mut details = vec![t(r.privacy)];
            details.extend(r.details());
            menu.add(
                text(details.join(" · "))
                    .font(tk.txs(500.))
                    .color(tk.muted_fg)
                    .px(tk.r(0.625))
                    .py(tk.r(0.5))
                    .wrap(),
            );
            menu
        };
        if !r.copies.is_empty() {
            menu.add(
                text(t(if in_viewer {
                    "reports:print.location"
                } else {
                    "reports:print.selectionHint"
                }))
                .font(tk.txs(500.))
                .color(tk.fg)
                .px(tk.r(0.625))
                .py(tk.r(0.25))
                .wrap(),
            );
            let files = std::iter::once(&r.book).chain(r.copies.iter());
            for (i, file) in files.enumerate() {
                let checked = file == selected;
                let name = if i == 0 {
                    t("reports:print.bookFile")
                } else {
                    copy_label(file, i)
                };
                let path = display_path(file);
                let item = row()
                    .w_full()
                    .padding(tk.r(0.625))
                    .gap(tk.r(0.625))
                    .center_y()
                    .radius(tk.r(0.5))
                    .hover(tk.accent)
                    .focus_highlight(tk.accent)
                    .role(if in_viewer { "menuitemradio" } else { "option" })
                    .checked(checked)
                    .label(format!("{name} · {path}"))
                    .child(crate::ui::ic(
                        if checked { &I::CHECK } else { &I::FILE_TEXT },
                        tk.r(1.),
                        if checked { tk.good.text } else { tk.muted_fg },
                    ))
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .gap(tk.r(0.125))
                            .child(
                                text(name.clone())
                                    .font(tk.tsm(600.))
                                    .color(tk.fg)
                                    .single_line()
                                    .truncate_middle(),
                            )
                            .child(
                                text(path)
                                    .font(tk.txs(400.))
                                    .color(tk.muted_fg)
                                    .wrap_anywhere(),
                            ),
                    )
                    .on_press(move |a: &mut App, tx: &mut rune::Tx| {
                        if (in_viewer || accept_choice_press(a, tx))
                            && let Some(r) = receipt(a)
                        {
                            r.selected_copy = i.checked_sub(1);
                            if !in_viewer {
                                r.list_open = false;
                                tx.instant();
                                crate::ui::popup::refocus(tx, ANCHOR);
                            }
                        }
                    });
                menu.item(item, format!("print-file-{i}"), name, true, checked);
            }
        }
        file_choices(
            tk,
            layer,
            menu,
            in_viewer,
            t(if in_viewer {
                "reports:print.fileActions"
            } else {
                "reports:print.location"
            }),
            tk.r(21.),
        );
    }
    if in_viewer {
        return saved_trigger(tk, r);
    }
    let line = row().min_w(0.).min_h(tk.r(2.)).center_y().gap(tk.r(0.375));
    let file = text(filename)
        .min_w(0.)
        .shrink()
        .font(tk.txs(400.))
        .color(tk.muted_fg)
        .wrap_anywhere();
    if r.copies.is_empty() {
        return line
            .child(text(label).font(tk.txs(600.)).color(tk.fg))
            .child(text("·").font(tk.txs(400.)).color(tk.muted_fg))
            .child(file);
    }
    let chip = row()
        .key(ANCHOR)
        .role("button")
        .label(t("reports:print.location"))
        .a11y_value(format!("{label} · {}", selected.path.display()))
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .center_y()
        .gap(tk.r(0.25))
        .px(tk.r(0.5))
        .min_h(tk.r(1.5))
        .radius(tk.r(0.75))
        .fill(crate::ui::button::soft_fill(tk))
        .hover(tk.accent)
        .border(1., tk.border)
        .child(text(label).font(tk.txs(600.)).color(tk.fg));
    let chip = chip
        .w_full()
        .min_h(tk.r(2.375))
        .max_w(tk.r(30.))
        .min_w(0.)
        .py(tk.r(0.1875))
        .radius(tk.r(0.5))
        .child(file)
        .child(rune::el().grow(1.))
        .child(crate::ui::ic(&I::ELLIPSIS, tk.r(0.875), tk.fg));
    let chip = crate::ui::popup::trigger_tx(chip, Kind::Listbox, r.list_open, move |a, tx| {
        if accept_choice_press(a, tx)
            && let Some(r) = receipt(a)
        {
            r.history.open = false;
            r.list_open = !r.list_open;
        }
    });
    line.child(chip)
}

/// Keep the report and its format choices in place above the saved file.
pub(crate) fn file_entry(
    app: &App,
    tk: &Tk,
    r: &Receipt,
    layer: &mut Vec<El>,
    prefix: &'static str,
    notes: &[String],
    entry: El,
) -> El {
    col()
        .w_full()
        .child(entry)
        .child(saved_card(app, tk, r, layer, prefix, notes))
}

/// A single confirmation on the owning page. File actions always refer to
/// the selected file. Additional copies always come from the book.
pub(crate) fn saved_card(
    app: &App,
    tk: &Tk,
    r: &Receipt,
    layer: &mut Vec<El>,
    prefix: &'static str,
    notes: &[String],
) -> El {
    if current_receipt(app).is_none_or(|current| current.book != r.book) {
        return rune::el();
    }
    guard_choice(r, layer);
    let (toggle, glyph, hint) = if r.collapsed {
        ("show-saved", &I::CHEVRON_DOWN, "reports:print.expand")
    } else {
        (
            "export-status-dismiss",
            &I::CHEVRON_UP,
            "reports:print.collapse",
        )
    };
    let heading = row()
        .w_full()
        .center_y()
        .gap(tk.r(0.375))
        .child(crate::ui::ic(&I::CIRCLE_CHECK, tk.r(1.), tk.good.text))
        .child(
            text(r.confirmation())
                .min_w(0.)
                .shrink()
                .wrap()
                .font(tk.tsm(600.))
                .color(tk.good.text),
        )
        .child(rune::el().grow(1.))
        .child(
            crate::ui::button::icon_button(
                tk,
                format!("{prefix}-{toggle}"),
                Variant::Outline,
                tk.r(1.75),
                glyph,
                tk.r(0.875),
                t(hint),
            )
            // A tooltip here would cover the disclosure directly below.
            .help("")
            .expanded(!r.collapsed)
            .on_press(|a: &mut App| {
                if let Some(r) = receipt(a) {
                    r.list_open = false;
                    r.history.open = false;
                    r.collapsed = !r.collapsed;
                }
            }),
        );
    let mut card = col()
        .w_full()
        .min_w(0.)
        .role("status")
        .key(format!("{prefix}-export-status"))
        .instant_changes()
        .px(tk.r(0.875))
        .pt(tk.r(0.5))
        .pb(tk.r(0.75))
        .gap(tk.r(0.1875))
        .fill(tk.good.solid.alpha(0.075))
        .border_sides([1., 0., 1., 0.], tk.border)
        .border_layout()
        .child(heading)
        .child(
            row()
                .w_full()
                .center_y()
                .flex_wrap()
                .gap(tk.r(0.375))
                .child(text(t(r.title)).font(tk.txs(600.)).color(tk.fg))
                .child(text("·").font(tk.txs(400.)).color(tk.muted_fg))
                .child(disclosure(tk, r.privacy)),
        )
        .children(
            r.details()
                .map(|details| text(details).font(tk.txs(500.)).color(tk.fg).wrap()),
        )
        .child(if r.collapsed {
            text(short_path(r.selected()))
                .font(tk.txs(400.))
                .color(tk.muted_fg)
                .wrap_anywhere()
        } else {
            file_selector(tk, r, None, layer).w_full()
        });
    if let Some(warning) = r.warning {
        card = card.child(crate::ui::icon_note(
            tk,
            &I::TRIANGLE_ALERT,
            tk.warn.solid,
            tk.warn.text,
            t(warning),
        ));
    }
    for note in notes {
        card = card.child(
            text(note.clone())
                .font(tk.txs(400.))
                .color(tk.warn.text)
                .w_full()
                .wrap_anywhere(),
        );
    }
    let earlier = previous_menu(app, tk, layer);
    if r.collapsed {
        return col()
            .key("print-receipt")
            .w_full()
            .child(card.children(earlier));
    }
    let actions = selected_actions(r);
    let mut buttons = row().w_full().center_y().flex_wrap().gap(tk.r(0.375));
    for action in actions {
        buttons = buttons.child(
            button(
                tk,
                format!("{prefix}-export-{}", action.id),
                Variant::Outline,
                Size::Xs,
                None,
                &action.label,
                true,
            )
            .label(action.name)
            .on_press(move |a: &mut App| (action.run)(a)),
        );
    }
    let copy = button(
        tk,
        format!("{prefix}-copy-pdf"),
        Variant::Outline,
        Size::Xs,
        None,
        &t("reports:print.saveCopy"),
        true,
    )
    .description(t("reports:print.copySource"))
    .on_press(ask_copy);
    col()
        .key("print-receipt")
        .instant_changes()
        .on_mount(move |_: &mut App, tx| {
            if prefix != "sof" {
                tx.scroll_into_view_in("app-main", "print-receipt");
            }
        })
        .w_full()
        .child(card.child(buttons.child(copy)).children(earlier))
}

fn selected_actions(r: &Receipt) -> Vec<crate::toastopen::ToastAction> {
    let mut actions = crate::toastopen::actions(Some(r.selected().clone()));
    if let Some(open) = actions.iter_mut().find(|a| a.id == "open") {
        open.label = crate::i18n::tr("reports:print.openSelected", &[("file", &r.label())]);
    }
    actions.extend(crate::toastopen::code_action(r.selected()));
    actions
}

// Keep one toolbar after saving. Only the menu needs file paths or copy
// details. Every action is bound to the selected file the user saw.
fn file_actions(tk: &Tk, r: &Receipt, menu: &mut crate::ui::popup::Popup, funds: bool) {
    let mut details = vec![t(r.privacy)];
    details.extend(r.details());
    menu.add(
        col()
            .w_full()
            .padding(tk.r(0.625))
            .gap(tk.r(0.25))
            .child(
                text(r.confirmation())
                    .font(tk.tsm(600.))
                    .color(tk.good.text)
                    .wrap(),
            )
            .child(
                text(r.selected().name())
                    .font(tk.tsm(500.))
                    .color(tk.fg)
                    .wrap_anywhere(),
            )
            .child(
                text(details.join(" · "))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .wrap(),
            ),
    );
    let rule = || rune::el().w_full().h(1.).my(tk.r(0.25)).fill(tk.border);
    menu.add(rule());
    let item = |glyph, label: &str| {
        row()
            .w_full()
            .h(tk.r(2.))
            .px(tk.r(0.625))
            .center_y()
            .gap(tk.r(0.625))
            .radius(tk.r(0.375))
            .hover(tk.accent)
            .focus_highlight(tk.accent)
            .role("menuitem")
            .label(label.to_owned())
            .child(crate::ui::ic(glyph, tk.r(1.), tk.fg))
            .child(text(label.to_owned()).font(tk.tsm(500.)).color(tk.fg))
    };
    let book = r.book.clone();
    let selected = r.selected().clone();
    let take = move |a: &mut App| {
        let Some(file) = receipt(a) else { return false };
        if !file.list_open
            || file.book != book
            || file.selected() != &selected
            || file.actions_ready_at.is_some()
        {
            return false;
        }
        file.list_open = false;
        true
    };
    for action in selected_actions(r) {
        let glyph = match action.id {
            "open" => &I::EXTERNAL_LINK,
            "code" => &I::SCAN_LINE,
            _ => &I::FOLDER_OPEN,
        };
        let take = take.clone();
        let control = item(glyph, &action.label)
            .label(action.name)
            .on_press(move |a: &mut App| {
                if take(a) {
                    (action.run)(a);
                }
            });
        menu.item(
            control,
            format!("print-saved-{}", action.id),
            action.label,
            true,
            false,
        );
    }
    let copy = t("reports:print.saveCopy");
    let edit = t(if funds {
        "reports:print.editSelection"
    } else {
        "reports:print.newVersion"
    });
    for (key, glyph, label, action) in [
        (
            "print-save-copy",
            &I::COPY,
            copy,
            ask_copy as fn(&mut App, &mut rune::Tx),
        ),
        ("print-new-version", &I::PENCIL, edit, new_version),
    ] {
        let take = take.clone();
        let mut control = item(glyph, &label);
        if key == "print-save-copy" {
            control = control.description(t("reports:print.copySource"));
        } else if !funds {
            control = control.description(t("reports:print.newVersionHelp"));
        }
        menu.item(
            control.on_press(move |a: &mut App, tx: &mut rune::Tx| {
                if take(a) {
                    action(a, tx);
                }
            }),
            key,
            label,
            true,
            false,
        );
    }
    if !r.copies.is_empty() {
        menu.add(rule());
    }
}

fn saved_trigger(tk: &Tk, r: &Receipt) -> El {
    let label = if r.copies.is_empty() {
        t("reports:print.done")
    } else {
        r.label()
    };
    let trigger = crate::ui::button::button_trailing(
        tk,
        "print-files",
        Variant::Ghost,
        Size::Sm,
        Some(&I::CIRCLE_CHECK),
        &label,
        &I::CHEVRON_DOWN,
        r.actions_ready_at.is_none(),
    )
    .label(format!(
        "{} · {}",
        r.confirmation(),
        t("reports:print.fileActions")
    ))
    .a11y_value(format!("{} · {}", r.label(), r.selected().name()))
    .help(t("reports:print.fileActions"));
    if r.actions_ready_at.is_some() {
        return trigger;
    }
    crate::ui::popup::trigger(trigger, crate::ui::popup::Kind::Menu, r.list_open, |a| {
        if let Some(r) = receipt(a)
            && r.actions_ready_at.is_none()
        {
            r.list_open = !r.list_open;
        }
    })
}

fn notice(app: &App, tk: &Tk, p: &Preview) -> Option<El> {
    let mut notes = Vec::new();
    let warning = if let Some(saved) = current_receipt(app) {
        saved.warning
    } else if p.viewer.missing_rates() {
        Some(if p.selection.form == Form::Exit {
            "reports:print.exitRate"
        } else {
            "reports:print.wealthRate"
        })
    } else {
        None
    };
    if let Some(key) = warning {
        notes.push(
            crate::ui::icon_note(tk, &I::TRIANGLE_ALERT, tk.warn.solid, tk.warn.text, t(key))
                .role("status"),
        );
    } else if let Some(reason) = p.viewer.provisional_reason() {
        notes.push(
            crate::ui::icon_note(tk, &I::INFO, tk.muted_fg, tk.muted_fg, t(reason)).role("status"),
        );
    }
    if p.selection.form == Form::Exit && app.reports.ledger.exit.assumed.is_some() {
        notes.push(crate::ui::icon_note(
            tk,
            &I::INFO,
            tk.muted_fg,
            tk.muted_fg,
            t("reports:print.market"),
        ));
    }
    (!notes.is_empty()).then(|| rune::col().w_full().gap(tk.r(0.375)).children(notes))
}

fn document_name(p: &Preview) -> String {
    let name = t(match p.selection.report {
        "source_funds" => "sourceFunds:header.title",
        "summary" => "reports:files.summary.title",
        "wealth" => "reports:files.wealth.title",
        "exit_tax" => "reports:print.exit",
        "austrian_e1kv" => "reports:print.austria",
        _ => "reports:files.tax.title",
    });
    if let Some(year) = p.options["year"].as_i64() {
        format!("{name} {year}")
    } else {
        name
    }
}

fn controls() -> Controls {
    Controls {
        close: back,
        request,
        viewer: |a| Some(&mut a.reports.print.as_mut()?.viewer),
        zoom,
    }
}

pub(crate) fn view(app: &App, cx: &Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> Option<El> {
    let p = active(app).filter(|p| !p.embedded)?;
    let controls = controls();
    // Sample the asynchronous rasterizer once for the header, action and paper.
    let ready = p.viewer.ready();
    let opening = p.viewer.opening(ready);
    let (label, glyph) = match p.selection.form {
        _ if p.viewer.failed() => ("reports:print.unavailable", &I::TRIANGLE_ALERT),
        _ if opening || p.options_ready_at.is_some() => ("reports:print.preparing", &I::HOURGLASS),
        _ if matches!(p.export, Export::Writing) => ("common:state.saving", &I::FILE_DOWN),
        _ if matches!(p.export, Export::Saved(_)) => ("common:actions.done", &I::CHECK),
        Form::Funds(sof::Stage::Disclose) if !sof::inline_pdf(app) => {
            ("reports:print.toDisclosures", &I::ARROW_RIGHT)
        }
        Form::Funds(sof::Stage::Export) if sof::selected_originals(app) => {
            ("reports:print.review", &I::ARROW_LEFT)
        }
        _ if p.viewer.draft() => ("reports:print.saveDraft", &I::FILE_DOWN),
        _ => ("reports:print.save", &I::FILE_DOWN),
    };
    let shown = p.selection.clone();
    let opts = p.options.clone();
    let enabled = ready
        && !matches!(p.export, Export::Writing)
        && p.options_ready_at.is_none()
        && current_receipt(app).is_none_or(|r| r.actions_ready_at.is_none());
    let primary = button(
        tk,
        "print-save",
        Variant::Default,
        Size::Sm,
        Some(glyph),
        &t(label),
        enabled,
    );
    let primary = if !enabled {
        primary
    } else if matches!(p.export, Export::Saved(_)) {
        primary.on_press(back)
    } else if matches!(label, "reports:print.save" | "reports:print.saveDraft") {
        primary
            .description(t("reports:print.copyHint"))
            .on_press(move |a: &mut App| save(a, &shown, &opts))
    } else {
        primary.on_press(move |a: &mut App| save(a, &shown, &opts))
    };
    let funds = matches!(p.selection.form, Form::Funds(_));
    // Keep the options menu anchored while the save label changes.
    let primary = if funds || matches!(p.export, Export::Saved(_)) {
        primary
    } else {
        primary.min_w(tk.r(10.25))
    };
    let mut tools = row().center_y().gap(tk.r(0.5));
    let file = current_receipt(app);
    let privacy = if funds {
        Receipt::funds_privacy(app)
    } else {
        file.map(|r| p.saved_privacy(r))
    };
    if let Some(key) = privacy {
        if !matches!(key, "reports:print.hidden" | "reports:print.withoutIds") {
            tools = tools.child(disclosure(tk, key));
        }
    } else if !funds {
        tools = tools.children(grant_status(tk, p));
    }
    tools = tools.children(previous_menu(app, tk, layer));
    if matches!(p.export, Export::Saved(_)) {
        tools = tools.child(file_selector(tk, file?, Some(p.selection.form), layer));
    } else {
        tools = tools.child(options(tk, p, layer));
    }
    let notice = if funds && sof::selected_originals(app) {
        Some(crate::ui::icon_note(
            tk,
            &I::INFO,
            tk.muted_fg,
            tk.muted_fg,
            t("reports:print.files"),
        ))
    } else if opening {
        None
    } else {
        notice(app, tk, p)
    };
    let notice = if let Form::Report(fmt, false) = p.selection.form
        && ready
        && matches!(p.export, Export::Idle)
        && !p.viewer.draft()
    {
        let (kind, _) = super::form_request(app, fmt, p.selection.year, false);
        match super::files::proof_options(app, tk, kind) {
            Some(panel) => Some(col().w_full().children(notice).child(panel)),
            None => notice,
        }
    } else {
        notice
    };
    Some(p.viewer.view(
        app,
        cx,
        tk,
        controls,
        Chrome {
            ready,
            name: document_name(p),
            primary,
            tools,
            notice,
        },
    ))
}
pub(super) fn prime(app: &mut App, fmt: Fmt) {
    open(app, fmt, false);
    crate::reports::pump_until(app, |a| {
        active(a).is_none_or(|p| p.viewer.ready() || p.viewer.failed())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Privacy, Route};

    fn summary_app() -> App {
        let mut app = crate::app::tests::quiet_app();
        app.route = Route("/reports".into());
        app.reports.report.year = Some(2026);
        app.reports.report.journal_entry_started = true;
        app.reports
            .report
            .update_wallets(vec![super::super::WalletChoice {
                id: "a".into(),
                label: "A".into(),
                chain: String::new(),
            }]);
        app.locked = false;
        app.prefs.privacy = Privacy::Normal;
        let form = Form::Report(Fmt::SummaryPdf, false);
        assert!(selection(&app, form).is_none());
        let kind = "ui.profiles.snapshot";
        app.reads.insert(
            kind.into(),
            Reply {
                kind: kind.into(),
                data: json!({"activeWorkspaceId":"w","activeProfileId":"p"}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        app
    }

    #[cfg(feature = "tooling")]
    #[test]
    fn report_rows_preview_their_pdf_without_exporting_and_respect_form_limits() {
        use super::super::{WalletChoice, files, model::Report};
        use crate::app::Load;

        for (entry, report) in [
            ("rep-file-tax", "austrian_e1kv"),
            ("rep-file-wealth", "wealth"),
            ("rep-file-summary", "summary"),
        ] {
            let key = "rep-document-max";
            let size = if report == "summary" {
                (1200., 800.)
            } else {
                (850., 800.)
            };
            let desktop = rune::App::new(rune::AppSpec::<App> {
                fonts: crate::FONTS,
                families: (crate::sans_stack(), crate::MONO),
                setup: Some(crate::setup),
                ..rune::AppSpec::new(
                    "Kassiber",
                    size,
                    || {
                        let mut app = summary_app();
                        app.reports.report.reports.insert(
                            2026,
                            Load::Ready(json!({
                                "year": 2026, "jurisdictionCode": "AT", "e1kvApplies": true
                            })),
                        );
                        app
                    },
                    |app, cx| {
                        let data = app.reports.report.current().unwrap().ready().unwrap();
                        let mut layers = Vec::new();
                        let report = Report::parse(data);
                        let tk = app.tk();
                        let panel = app
                            .reports
                            .report
                            .dialog
                            .and_then(|fmt| {
                                files::export_view(
                                    app,
                                    cx,
                                    &tk,
                                    &mut layers,
                                    &report,
                                    report.year,
                                    fmt,
                                )
                            })
                            .unwrap_or_else(|| files::panel(app, &tk, &mut layers, &report, 2026));
                        col()
                            .key("sh-root")
                            .w_full()
                            .h_full()
                            .child(panel)
                            .children(layers)
                    },
                )
            });
            let mut rt = desktop.headless_runtime(size, rune::Env::new(true, 1.));
            let click = |rt: &mut rune::Runtime<App>, target: &str| {
                rt.frame(0.25);
                let (x, y) = rt
                    .find(target)
                    .unwrap_or_else(|| panic!("missing {target}"));
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
                rt.frame(1. / 60.);
                rt.update(|a, _| {
                    sync_dialog(a);
                });
                rt.frame(1. / 60.);
            };
            rt.frame(1. / 60.);
            assert!(rt.find(key).is_none());
            assert!(rt.find("rep-privacy-mode").is_none());
            click(&mut rt, entry);
            assert_eq!(
                embedded(&rt.state).map(|p| p.selection.report),
                Some(report),
                "{entry} {:?}",
                rt.state.reports.report.dialog
            );
            assert!(rt.state.reports.report.active.is_none());
            let heading = files::document_title(&rt.state).unwrap();
            assert!(!heading.contains("2026"));
            let (_, tools_y) = rt.find("print-page-number").unwrap();
            let (_, save_y) = rt.find("rep-export-confirm").unwrap();
            assert!((tools_y - save_y).abs() < 1.);
            if report == "summary" {
                rt.update(|app, _| {
                    app.reports.report.update_wallets(
                        ["a", "b"]
                            .map(|id| WalletChoice {
                                id: id.into(),
                                label: id.into(),
                                chain: if id == "b" { "Lightning" } else { "BTC" }.into(),
                            })
                            .to_vec(),
                    );
                });
                click(&mut rt, "rep-names");
                click(&mut rt, "rep-names-opt-once");
                assert!(single_names(&rt.state));
                click(&mut rt, "rep-wallets");
                click(&mut rt, "rep-pick-clear");
                rt.update(|app, _| {
                    app.reports.report.wallet_filter = rune::TextEdit::new("LIGHT");
                });
                click(&mut rt, "rep-pick-all");
                assert_eq!(rt.state.reports.report.wallet_draft, ["b"]);
                assert_eq!(
                    embedded(&rt.state).unwrap().options["wallets"],
                    json!(["a"])
                );
                assert!(single_names(&rt.state));
                click(&mut rt, "rep-pick-apply");
                assert_eq!(
                    embedded(&rt.state).unwrap().options["wallets"],
                    json!(["b"])
                );
                assert!(!single_names(&rt.state));
            } else {
                if report == "austrian_e1kv" {
                    assert!(rt.find("rep-austrian-holdings").is_some());
                    click(&mut rt, "rep-names");
                    click(&mut rt, "rep-names-opt-once");
                    assert!(single_names(&rt.state));
                    click(&mut rt, "rep-export-year");
                    click(&mut rt, "rep-export-year-opt-all");
                    let full = embedded(&rt.state).unwrap();
                    assert_eq!(full.selection.report, "full");
                    assert!(!full.shows_identifiers());
                    assert!(rt.find("rep-austrian-holdings").is_none());
                    click(&mut rt, "rep-names");
                    click(&mut rt, "rep-names-opt-visit");
                    assert!(rt.state.reports.report.include_identifiers);
                    click(&mut rt, "rep-export-year");
                    click(&mut rt, "rep-export-year-opt-2026");
                    let annual = embedded(&rt.state).unwrap();
                    assert_eq!(annual.selection.report, report);
                    assert_eq!(annual.options["year"], 2026);
                    assert!(!annual.shows_identifiers());
                    assert!(rt.find("rep-austrian-holdings").is_some());
                }
                let tab = rt.find("rep-format-CSV").unwrap();
                click(&mut rt, key);
                for choice in ["rep-format-CSV", "rep-format-XLSX", "rep-format-PDF"] {
                    click(&mut rt, choice);
                    assert!(rt.state.reports.report.split.maximized);
                    assert!(rt.find("rep-options").is_none());
                    assert!(files::document_title(&rt.state).unwrap().contains("2026"));
                    assert_eq!(rt.find("rep-format-CSV").unwrap(), tab);
                }
                click(&mut rt, key);
                for choice in ["rep-format-CSV", "rep-format-XLSX"] {
                    click(&mut rt, choice);
                    click(&mut rt, key);
                    assert!(rt.state.reports.report.split.maximized);
                    assert!(rt.find("rep-options").is_none());
                    click(&mut rt, key);
                    assert!(rt.find("rep-options").is_some());
                    click(&mut rt, "rep-names");
                    assert!(rt.find("rep-names-opt-once").is_none());
                    click(&mut rt, "rep-names-opt-hidden");
                    assert!(rt.state.reports.print.is_none());
                    assert!(rt.state.reports.report.active.is_none());
                }
                click(&mut rt, "rep-format-PDF");
            }
            rt.update(|app, _| zoom(app, Zoom::Percent(125)));
            let requests = rt.state.sent.len();
            click(&mut rt, key);
            assert_eq!(rt.state.sent.len(), requests);
            assert!(rt.state.reports.report.split.maximized);
            assert!(rt.find("rep-options").is_none());
            assert!(rt.find("rep-export-modal").is_none());
            let collapsed = files::document_title(&rt.state).unwrap();
            assert!(collapsed.starts_with(&heading) && collapsed.contains("2026"));
            let p = embedded(&rt.state).expect(key);
            assert!(p.viewer.zoom == Zoom::Percent(125));
            assert_eq!(p.selection.report, report);
            assert!(!p.shows_identifiers());
            assert!(rt.state.reports.report.active.is_none());
            assert!(rt.state.reports.report.popup.is_none());
            rt.update(|app, _| {
                files::escape(app);
                assert!(!app.reports.report.split.maximized);
                assert!(embedded(app).is_some());
                let ui = &mut app.reports.report;
                ui.reports.insert(
                    2026,
                    Load::Ready(json!({
                        "year": 2026, "jurisdictionCode": "AT", "e1kvApplies": false
                    })),
                );
                ui.wallets = Some(
                    ["one", "two"]
                        .map(|id| WalletChoice {
                            id: id.into(),
                            label: id.into(),
                            chain: "btc".into(),
                        })
                        .to_vec(),
                );
                ui.summary_wallets.clear();
                ui.wealth.wallets.clear();
                sync_dialog(app);
            });
            rt.frame(1. / 60.);
            assert!(active(&rt.state).is_none());
            assert!(rt.find("print-paper").is_none());
            if report == "austrian_e1kv" {
                assert!(rt.find("rep-unavailable-year").is_some());
                rt.update(|app, _| {
                    app.reports.report.reports.insert(
                        2018,
                        Load::Ready(json!({
                            "year": 2018, "jurisdictionCode": "AT", "e1kvApplies": false
                        })),
                    );
                    super::super::set_year(app, 2018);
                });
                for fmt in [Fmt::Pdf, Fmt::Csv, Fmt::Xlsx] {
                    rt.update(|app, _| {
                        app.reports.report.dialog = Some(fmt);
                        sync_dialog(app);
                    });
                    rt.frame(1. / 60.);
                    assert!(rt.find("rep-unavailable-year").is_some());
                    assert!(rt.find("rep-export-modal").is_none());
                    assert!(rt.find("rep-export-confirm").is_none());
                    assert!(rt.find("rep-names").is_none());
                    assert!(rt.find("rep-format-PDF").is_none());
                    assert!(rt.state.reports.print.is_none());
                }
                click(&mut rt, "rep-export-year");
                assert!(rt.find("rep-export-year-opt-all").is_some());
                click(&mut rt, "rep-export-year-opt-2018");
                click(&mut rt, "rep-open-handoff");
                assert_eq!(rt.state.reports.report.dialog, Some(Fmt::YearHandoff));
                let handoff = table_selection(&rt.state, Fmt::YearHandoff).unwrap();
                assert_eq!(handoff.original["year"], 2018);
                assert!(rt.state.reports.report.active.is_none());
                assert!(rt.find("rep-unavailable-year").is_none());
            }
            rt.update(|app, _| app.prefs.privacy = Privacy::HideAmounts);
            rt.frame(1. / 60.);
            assert!(rt.find(key).is_none());
        }
    }

    #[test]
    fn inline_preview_binds_disclosure_to_the_wallet_selection_and_format() {
        let mut app = summary_app();
        app.reports.report.reports.insert(
            2026,
            crate::app::Load::Ready(json!({"year":2026,"jurisdictionCode":"AT"})),
        );
        let ui = &mut app.reports.report;
        ui.update_wallets(
            ["a", "b"]
                .map(|id| super::super::WalletChoice {
                    id: id.into(),
                    label: id.into(),
                    chain: String::new(),
                })
                .to_vec(),
        );
        ui.dialog = Some(Fmt::SummaryPdf);
        assert!(sync_dialog(&mut app));
        toggle_names(&mut app);
        assert!(single_names(&app));
        app.reports.report.summary_wallets = vec!["b".into()];
        assert!(active(&app).is_none());
        assert!(sync_dialog(&mut app));
        let p = embedded(&app).unwrap();
        assert_eq!(p.options["wallets"], json!(["b"]));
        assert!(!p.shows_identifiers());
        app.reports.report.summary_wallets.clear();
        assert!(sync_dialog(&mut app));
        assert!(app.reports.print.is_none());
        app.reports.report.dialog = Some(Fmt::Pdf);
        assert!(sync_dialog(&mut app));
        // The tax report leaves today's balances out, whatever the summary shows.
        assert_eq!(embedded(&app).unwrap().options["include_snapshot"], false);
        toggle_names(&mut app);
        assert!(single_names(&app));
        app.reports.report.dialog = Some(Fmt::Csv);
        assert!(sync_dialog(&mut app));
        assert!(app.reports.print.is_none());
        assert!(app.reports.report.active.is_none());
        let mut tx = rune::Tx::default();
        use super::super::sheets;
        assert!(sheets::poll(&mut app, &mut tx));
        let selected = table_selection(&app, Fmt::Csv).unwrap();
        assert_eq!(selected.report, "austrian_e1kv_csv");
        assert_eq!(selected.original, json!({"year":2026,"privacy_mode":true}));
        assert!(app.reports.report.tables.is_some());
        app.reports.report.dialog = Some(Fmt::Xlsx);
        assert!(sheets::poll(&mut app, &mut tx));
        assert_eq!(
            table_selection(&app, Fmt::Xlsx).unwrap().report,
            "austrian_e1kv_xlsx"
        );
        app.prefs.privacy = Privacy::HideAmounts;
        assert!(sheets::poll(&mut app, &mut tx));
        assert!(app.reports.report.tables.is_none());
        app.prefs.privacy = Privacy::Normal;
        app.reports.report.dialog = Some(Fmt::YearHandoff);
        assert!(sheets::poll(&mut app, &mut tx));
        assert!(app.reports.report.tables.is_some());
        app.locked = true;
        assert!(sheets::poll(&mut app, &mut tx));
        assert!(app.reports.report.tables.is_none());
    }

    #[test]
    fn revocation_protects_direct_export_even_after_a_preview_only_grant() {
        let mut app = summary_app();
        app.reports.report.include_identifiers = true;
        open(&mut app, Fmt::SummaryPdf, false);
        assert_eq!(
            active(&app).unwrap().privacy_scope(),
            "reports:print.privacyDirect"
        );
        assert!(!active(&app).unwrap().single_grant());
        toggle_option(&mut app, "include_snapshot");
        toggle_option(&mut app, "privacy_mode");
        let p = active(&app).unwrap();
        assert!(!p.shows_identifiers());
        assert_eq!(p.privacy_scope(), "reports:print.revoked");
        assert!(!p.single_grant());
        assert_ne!(
            p.options["include_snapshot"],
            p.selection.original["include_snapshot"]
        );
        toggle_option(&mut app, "privacy_mode");
        assert!(active(&app).unwrap().shows_identifiers());
        assert!(active(&app).unwrap().single_grant());
        assert_eq!(
            active(&app).unwrap().privacy_scope(),
            "reports:print.privacyHere"
        );
        back(&mut app);
        assert!(app.reports.report.hidden_by_preview);
        assert_eq!(app.reports.return_to_export, Some("rep-privacy-bar"));
        let (_, args) = super::super::form_request(&app, Fmt::SummaryPdf, 2026, false);
        assert_eq!(args["privacy_mode"], true);
        assert_eq!(args["include_snapshot"], true);
        open(&mut app, Fmt::WealthPdf, false);
        assert!(!active(&app).unwrap().shows_identifiers());
        assert_eq!(
            active(&app).unwrap().privacy_scope(),
            "reports:print.privacyScope"
        );
    }

    #[cfg(feature = "tooling")]
    #[test]
    fn pdf_menu_separates_table_options_from_a_single_grant() {
        fn checked(node: &rune::rune_json::Value, key: &str) -> Option<bool> {
            if node["key"] == key {
                return node["states"].as_array().and_then(|states| {
                    states.iter().find_map(|s| match s.as_str()? {
                        "checked" => Some(true),
                        "unchecked" => Some(false),
                        _ => None,
                    })
                });
            }
            node["children"]
                .as_array()?
                .iter()
                .find_map(|n| checked(n, key))
        }
        let size = (850., 800.);
        let desktop = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            ..rune::AppSpec::new("Kassiber", size, summary_app, |app, cx| {
                let mut layers = Vec::new();
                let page = view(app, cx, &app.tk(), &mut layers).unwrap();
                col()
                    .key("kit-root")
                    .w_full()
                    .h_full()
                    .child(page)
                    .children(layers)
            })
        });
        let mut rt = desktop.headless_runtime(size, rune::Env::new(true, 1.));
        open(&mut rt.state, Fmt::WealthPdf, false);
        let click = |rt: &mut rune::Runtime<App>, key: &str| {
            rt.frame(1. / 60.);
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1. / 60.);
        };
        click(&mut rt, "print-settings");
        let names = "print-settings-item3";
        assert_eq!(checked(&rt.accessibility_json(), names), Some(false));
        click(&mut rt, "print-settings-item0");
        let p = active(&rt.state).unwrap();
        assert_eq!(p.options["include_valuation"], false);
        assert!(!p.shows_identifiers());
        click(&mut rt, names);
        assert_eq!(checked(&rt.accessibility_json(), names), Some(true));
        assert!(active(&rt.state).unwrap().single_grant());
        assert!(!rt.state.reports.report.include_identifiers);
        click(&mut rt, names);
        let p = active(&rt.state).unwrap();
        assert!(!p.shows_identifiers());
        assert!(!p.settings_open);
    }

    #[test]
    fn escape_closes_pdf_options_before_leaving_the_preview() {
        let mut app = summary_app();
        open(&mut app, Fmt::WealthPdf, false);
        app.reports.print.as_mut().unwrap().settings_open = true;
        toggle_option(&mut app, "include_wallets");
        assert!(active(&app).unwrap().settings_open);
        let esc = rune::KeyEvent {
            key: rune::Key::Escape,
            mods: Default::default(),
        };
        assert!(on_key(&mut app, &esc));
        let p = active(&app).unwrap();
        assert!(!p.settings_open);
        assert_eq!(p.options["include_wallets"], false);
        assert!(!p.shows_identifiers());
        assert!(on_key(&mut app, &esc));
        assert!(app.reports.print.is_none());
    }

    #[test]
    fn wealth_breakdown_tracks_preview_privacy_without_changing_the_next_export() {
        let mut app = summary_app();
        open(&mut app, Fmt::WealthPdf, false);
        let original = active(&app).unwrap().options.clone();
        let initial = Contents::Wealth {
            valuation: true,
            wallets: true,
        };
        assert_eq!(Contents::sent(&original), initial);
        toggle_option(&mut app, "privacy_mode");
        let p = active(&app).unwrap();
        assert!(p.shows_identifiers());
        assert_eq!(Contents::sent(&p.options), initial);
        toggle_option(&mut app, "include_wallets");
        toggle_option(&mut app, "include_valuation");
        toggle_option(&mut app, "privacy_mode");
        let p = active(&app).unwrap();
        assert!(!p.shows_identifiers());
        assert_eq!(
            Contents::sent(&p.options),
            Contents::Wealth {
                valuation: false,
                wallets: false
            }
        );
        back(&mut app);
        open(&mut app, Fmt::WealthPdf, false);
        assert_eq!(active(&app).unwrap().options, original);
    }

    #[cfg(feature = "tooling")]
    #[test]
    fn direct_save_ignores_repeat_clicks_until_ready() {
        let size = (420., 230.);
        let desktop = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            ..rune::AppSpec::new("Kassiber", size, summary_app, |app, _| {
                actions(
                    &app.tk(),
                    "summary",
                    DirectSave {
                        enabled: true,
                        loading: false,
                        just_saved: app.clock < 3.,
                        draft: false,
                    },
                    |_| panic!("unexpected preview"),
                    |a| a.reports.report.active = Some(Fmt::SummaryPdf),
                )
            })
        });
        let mut rt = desktop.headless_runtime(size, rune::Env::new(true, 1.));
        for time in [0., 3.] {
            rt.update(|app, _| app.clock = time);
            rt.frame(1. / 60.);
            let (x, y) = rt.find("summary-direct").unwrap();
            rt.pointer_move(x, y);
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1. / 60.);
            assert_eq!(rt.state.reports.report.active.is_some(), time >= 3.);
        }
    }

    #[cfg(feature = "tooling")]
    #[test]
    fn long_preview_scrolls_across_pages_without_replacing_the_viewer() {
        let size = (1440., 800.);
        let spec = rune::AppSpec::new("Preview", size, summary_app, |app, cx| {
            let ui = &app.reports.report;
            let mut root = col().key("app-main").w_full().h_full();
            if let Some(fmt) = ui.dialog {
                let report =
                    super::super::model::Report::parse(ui.current().unwrap().ready().unwrap());
                root = root.children(super::super::files::export_view(
                    app,
                    cx,
                    &app.tk(),
                    &mut Vec::new(),
                    &report,
                    2026,
                    fmt,
                ));
            }
            root
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        let answer = |rt: &mut rune::Runtime<App>, page: u64| {
            let id = rt.state.pending.keys().next().unwrap().clone();
            rt.state.pending.remove(&id);
            assert_eq!(rt.state.sent.last().unwrap().1["page"], page);
            rt.update(|app, _| app.deliver_as("reports.print.layout", &id, Reply {
                kind: "ui.reports.preview_layout".into(),
                data: json!({"language":"de", "pages":15, "sheets":[{"page":page,
                    "svg":r#"<svg xmlns="http://www.w3.org/2000/svg" width="600" height="800" viewBox="0 0 600 800"><rect width="600" height="800" fill="red"/></svg>"#}]}),
                error: None, error_detail: Value::Null, elapsed: Default::default()
            }));
            active(&rt.state).unwrap().viewer.wait_decoded();
        };
        let settle = |rt: &mut rune::Runtime<App>| {
            for _ in 0..6 {
                rt.frame(1. / 60.);
            }
        };
        rt.update(|a, tx| {
            tx.instant();
            a.reports.report.reports.insert(
                2026,
                crate::app::Load::Ready(json!({"year":2026,"jurisdictionCode":"AT"})),
            );
            a.reports.report.dialog = Some(Fmt::SummaryPdf);
            assert!(sync_dialog(a));
        });
        answer(&mut rt, 1);
        settle(&mut rt);
        rt.update(|a, tx| {
            poll(a, tx);
        });
        let fail = |rt: &mut rune::Runtime<App>, code: &str| {
            let id = rt.state.pending.keys().next().unwrap().clone();
            rt.state.pending.remove(&id);
            rt.update(|app, _| {
                app.deliver_as(
                    "reports.print.layout",
                    &id,
                    Reply {
                        kind: "error".into(),
                        data: Value::Null,
                        error: Some(code.into()),
                        error_detail: json!({"code":code, "retryable":true}),
                        elapsed: Default::default(),
                    },
                )
            });
        };
        // A failed automatic fetch leaves the first sheet and toolbar intact.
        assert_eq!(rt.state.sent.last().unwrap().1["page"], 2);
        fail(&mut rt, "database_busy");
        settle(&mut rt);
        let viewer = &active(&rt.state).unwrap().viewer;
        assert!(viewer.ready());
        assert_eq!(viewer.page(), 1);
        assert_eq!(viewer.needed(), None);
        rt.click("print-next");
        settle(&mut rt);
        rt.click("print-retry-2");
        rt.update(|a, tx| {
            poll(a, tx);
        });
        answer(&mut rt, 2);
        settle(&mut rt);
        assert!(rt.find("print-retry-2").is_none());
        rt.click("print-prev");
        settle(&mut rt);
        let page = |rt: &rune::Runtime<App>| active(&rt.state).unwrap().viewer.page();
        let stride = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("print-sheet-1"))
            .unwrap()
            .rect[3];
        rt.update(|_, tx| tx.scroll_to_instant("print-paper", 0., stride * 0.8));
        settle(&mut rt);
        assert_eq!(page(&rt), 2);
        assert!(rt.find("print-sheet-1").is_some() && rt.find("print-sheet-2").is_some());
        rt.update(|_, tx| tx.scroll_to_instant("print-paper", 0., stride * 8.1));
        settle(&mut rt);
        assert_eq!(page(&rt), 9);
        rt.update(|a, tx| {
            poll(a, tx);
        });
        answer(&mut rt, 9);
        settle(&mut rt);
        assert_eq!(page(&rt), 9);
        assert!(rt.find("print-sheet-1").is_none());
        let (x, y) = rt.find("print-page-number").unwrap();
        assert!(rt.find("print-prev").unwrap().0 < x && x < rt.find("print-next").unwrap().0);
        assert!((rt.find("rep-export-confirm").unwrap().1 - y).abs() < 1.);
        let sheet = |rt: &rune::Runtime<App>| {
            rt.elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("print-sheet-9"))
                .unwrap()
                .rect
        };
        let before = sheet(&rt);
        for hidden in [true, false] {
            rt.click("rep-document-max");
            settle(&mut rt);
            assert_eq!(rt.state.reports.report.split.maximized, hidden);
            assert!(active(&rt.state).unwrap().viewer.zoom == Zoom::Auto);
            assert_eq!(page(&rt), 9);
            let after = sheet(&rt);
            assert_eq!(after[3], before[3]);
            assert!((after[1] - before[1]).abs() < 1.);
        }
        rt.update(|a, _| zoom(a, Zoom::Percent(150)));
        settle(&mut rt);
        assert_eq!(page(&rt), 9);
        rt.click("print-next");
        settle(&mut rt);
        assert_eq!(page(&rt), 10);
        rt.update(|a, _| zoom(a, Zoom::Fit));
        settle(&mut rt);
        assert_eq!(page(&rt), 10);
        rt.update(|_, tx| tx.scroll_to_instant("print-paper", 0., 1_000_000.));
        settle(&mut rt);
        assert_eq!(page(&rt), 15);
        // A change in report readiness must still discard the cached pages.
        rt.update(|a, tx| {
            poll(a, tx);
        });
        fail(&mut rt, "export_blocked");
        let viewer = &active(&rt.state).unwrap().viewer;
        assert!(viewer.failed());
        assert_eq!(viewer.pages(), None);
    }

    #[test]
    fn withdrawing_identifiers_removes_the_page_in_the_first_paint_pass() {
        let size = (1440., 1000.);
        let desktop = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            ..rune::AppSpec::new("Kassiber", size, summary_app, |app, cx| {
                view(app, cx, &app.tk(), &mut Vec::new()).unwrap()
            })
        });
        let mut rt = desktop.headless_runtime(size, rune::Env::new(true, 1.));
        let app = &mut rt.state;
        app.reports.report.include_identifiers = true;
        open(app, Fmt::SummaryPdf, false);
        assert!(active(app).unwrap().shows_identifiers());
        let id = app.pending.keys().next().unwrap().clone();
        let page_size = |frame: rune::SnapshotFrame| {
            frame.snapshot.commands.iter().find_map(|c| match c {
                rune::PaintCommand::Image { rect, size_px, .. } if rect[2] > 400. => Some(*size_px),
                _ => None,
            })
        };
        assert_eq!(page_size(rt.frame_snapshot(1. / 60.)), None);
        assert!(rt.find("print-actual").is_some());
        assert!(!active(&rt.state).unwrap().viewer.ready());
        // Rune caps snapshot readback at the SVG's intrinsic dimensions.
        // Keep both rasters below that cap while retaining a normal page viewBox.
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="3000" height="4000" viewBox="0 0 600 800"><rect width="600" height="800" fill="red"/></svg>"#;
        rt.update(|app, _| {
            app.deliver_as(
                "reports.print.layout",
                &id,
                Reply {
                    kind: "ui.reports.preview_layout".into(),
                    data: json!({
                        "language":"de","pages":1,"draft":true,"missing_rates":true,
                        "sheets":[{"page":1,"svg":svg}]
                    }),
                    error: None,
                    error_detail: Value::Null,
                    elapsed: Default::default(),
                },
            )
        });
        let viewer = &active(&rt.state).unwrap().viewer;
        viewer.wait_decoded();
        assert!(viewer.draft());
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        assert_eq!(page_size(rt.frame_snapshot(1. / 60.)), Some([1536, 2048]));
        // The extra high-resolution image must follow the same revocation
        // boundary, even when it replaces an already visible base image.
        rt.update(|app, _| zoom(app, Zoom::Percent(300)));
        active(&rt.state).unwrap().viewer.wait_decoded();
        rt.update(|app, tx| assert!(poll(app, tx), "missing 300% image"));
        assert_eq!(page_size(rt.frame_snapshot(1. / 60.)), Some([2550, 3400]));

        let (x, y) = rt.find("print-privacy_mode").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        // Check the actual paint commands before any animation can settle.
        assert_eq!(page_size(rt.frame_snapshot(1. / 120.)), None);

        let p = active(&rt.state).unwrap();
        assert_eq!(p.options["privacy_mode"], true);
        assert!(!p.shows_identifiers());
        assert!(!p.viewer.ready());
        // The disabled draft label stays put across disclosure changes.
        assert!(p.viewer.draft() && p.viewer.missing_rates());
        assert!(rt.find("print-privacy_mode").is_none());
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
        assert!(!active(&rt.state).unwrap().shows_identifiers());
    }

    fn book_with_pdf() -> (App, std::path::PathBuf, std::path::PathBuf) {
        let mut app = summary_app();
        let root = tempfile::tempdir().unwrap().keep();
        let folder = root.join("exports/reports");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("summary.pdf");
        std::fs::write(&file, b"not a PDF, never read").unwrap();
        app.daemon = crate::daemon::Supervisor::new(crate::daemon::Launch {
            data_root: Some(root.join("data")),
            // These tests inject replies. Keep the supervisor blocked even with a local CLI build.
            explicit_root: false,
            bin_flag: None,
            binary: "kassiber".into(),
            env: vec![],
        });
        (app, root, file)
    }

    #[test]
    fn inferred_extensions_never_overwrite_an_unconfirmed_destination() {
        let (mut app, root, file) = book_with_pdf();
        let book = Saved::new(file.to_str().unwrap(), true).unwrap();
        for name in ["Report", "Report 28.12.2026"] {
            let dest = root.join(name);
            let final_path = dest.with_added_extension("pdf");
            assert_eq!(
                copy_pdf(&mut app, &book, &dest).unwrap().path,
                final_path.canonicalize().unwrap()
            );
            std::fs::write(&final_path, b"keep").unwrap();
            assert!(copy_pdf(&mut app, &book, &dest).is_err());
            assert_eq!(std::fs::read(&final_path).unwrap(), b"keep");
        }
        assert!(copy_pdf(&mut app, &book, &root.join("Report.csv")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn only_export_shows_progress_then_open_even_with_a_pdf_receipt() {
        use crate::app::tests::{answer, answer_error, inject};
        let size = (480., 640.);
        let desktop = rune::App::new(rune::AppSpec::<App> {
            fonts: crate::FONTS,
            families: (crate::sans_stack(), crate::MONO),
            setup: Some(crate::setup),
            ..rune::AppSpec::new("Kassiber", size, summary_app, |app, _| {
                let mut layer = Vec::new();
                crate::shell::overlays::toasts(app, &app.tk(), &mut layer);
                col().size(480., 640.).children(layer)
            })
        });
        let mut rt = desktop.headless_runtime(size, rune::Env::new(true, 1.));
        let (mut app, root, file) = book_with_pdf();
        inject(
            &mut app,
            "ui.reports.preview_layout",
            "reports.print.layout",
        );
        inject(&mut app, "ui.exports.preview", "txs.export.preview");
        rt.update(move |state, _| *state = app);
        rt.frame(1. / 60.);
        assert!(rt.find("sh-export-progress").is_none());

        let kind = "ui.reports.export_summary_pdf";
        let start = |app: &mut App| {
            app.reports.report.active = Some(Fmt::SummaryPdf);
            inject(app, kind, "reports.report.export")
        };
        let id = start(&mut rt.state);
        rt.update(|app, _| app.clock += 60.);
        rt.frame(1. / 60.);
        assert!(rt.find("sh-export-progress").is_some());
        assert!(rt.state.toasts.is_empty());
        answer_error(
            &mut rt.state,
            &id,
            json!({"code":"blocked","message":"Blocked"}),
        );
        rt.update(|app, _| {
            app.pump();
        });
        rt.frame(1. / 60.);
        assert!(rt.find("sh-export-progress").is_none());
        assert!(rt.state.toasts.iter().all(|t| t.actions.is_empty()));

        let id = start(&mut rt.state);
        std::fs::write(file.with_file_name("summary.pdf.verify-qr.png"), b"QR").unwrap();
        answer(
            &mut rt.state,
            &id,
            kind,
            json!({"file":file.canonicalize().unwrap()}),
        );
        rt.update(|app, _| {
            app.pump();
        });
        rt.frame(1. / 60.);
        assert!(rt.find("sh-export-progress").is_none());
        assert!(current_receipt(&rt.state).is_some());
        let toast = rt.state.toasts.last().unwrap();
        assert_eq!(toast.key, Some("report-export"));
        let id = toast.id;
        for action in ["open", "reveal", "code"] {
            assert!(
                rt.find(&format!("sh-toast-{action}-{id}")).is_some(),
                "{action}"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn technical_pdf_flags_named_wallets_even_without_transaction_ids() {
        let mut projection = json!({"wallets_named":["Depot"],"txids":[]});
        assert_eq!(
            Receipt::funds_disclosure(&projection),
            "reports:print.withWallets"
        );
        projection["txids"] = json!(["id"]);
        assert_eq!(
            Receipt::funds_disclosure(&projection),
            "reports:print.named"
        );
        projection["wallets_named"] = json!([]);
        assert_eq!(
            Receipt::funds_disclosure(&projection),
            "reports:print.withIds"
        );
    }

    #[test]
    fn funds_confirmation_is_scoped_to_the_current_book_and_reports_visit() {
        let (mut app, root, file) = book_with_pdf();
        let pdf = Receipt::new(
            &app,
            file.to_str().unwrap(),
            "sourceFunds:header.title",
            "reports:print.withIds",
            None,
        )
        .unwrap();
        let book = pdf.book.clone();
        app.reports.report.funds_pdf = Some(pdf);
        copy_to(&mut app, &book, &root.join("copy.pdf")).unwrap();
        super::super::set_year(&mut app, 2025);
        assert_eq!(current_receipt(&app).unwrap().selected().name(), "copy.pdf");
        assert!(!app.reports.report.include_identifiers);
        app.locked = true;
        assert!(current_receipt(&app).is_none());
        app.locked = false;
        app.book_generation += 1;
        assert!(receipt(&mut app).is_none());
        app.reports.report.leave();
        assert!(app.reports.report.funds_pdf.is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn opening_the_file_list_keeps_the_trigger_under_a_second_click() {
        let size = (480., 640.);
        let desktop =
            rune::App::new(rune::AppSpec::<App> {
                fonts: crate::FONTS,
                families: (crate::sans_stack(), crate::MONO),
                setup: Some(crate::setup),
                ..rune::AppSpec::new("Kassiber", size, summary_app, |app, _| {
                    let mut layer = Vec::new();
                    let page =
                        col()
                            .key("app-main")
                            .size(480., 640.)
                            .scroll(rune::ScrollSpec {
                                stick_bottom: false,
                            })
                            .child(rune::el().key("underlying").w_full().h(520.).on_press(
                                |a: &mut App| a.reports.report.include_identifiers = true,
                            ))
                            .children(current_receipt(app).map(|r| {
                                guard_choice(r, &mut layer);
                                file_selector(&app.tk(), r, None, &mut layer)
                            }))
                            .child(rune::el().h(480.));
                    col()
                        .key("kit-root")
                        .size(480., 640.)
                        .child(page)
                        .children(layer)
                })
            });
        let mut rt = desktop.headless_runtime(size, rune::Env::new(true, 1.));
        let (mut app, root, file) = book_with_pdf();
        app.reports.report.active = Some(Fmt::SummaryPdf);
        super::super::on_export(
            &mut app,
            &Reply {
                kind: "ui.reports.export_summary_pdf".into(),
                data: json!({"file": file.canonicalize().unwrap()}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        let book = current_receipt(&app).unwrap().book.clone();
        copy_to(&mut app, &book, &root.join("copy.pdf")).unwrap();
        rt.update(move |state, _| *state = app);
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let (x, y) = rt.find("print-files").unwrap();
        assert!(y > 500.);
        rt.pointer_move(x, y);
        for _ in 0..2 {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1. / 60.);
            let r = current_receipt(&rt.state).unwrap();
            assert!(r.list_open);
            assert_eq!(r.selected_copy, Some(0));
            assert!(rt.find("print-file-0").unwrap().1 < y);
        }
        // The trigger remains under the backdrop. A later click there
        // dismisses the dialog, then a fresh click opens it again.
        let advance = |rt: &mut rune::Runtime<App>, frames| {
            for _ in 0..frames {
                rt.update(|app, tx| {
                    app.clock = tx.clock();
                    poll(app, tx);
                });
                rt.frame(1. / 60.);
            }
        };
        advance(&mut rt, 60);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
        assert!(!current_receipt(&rt.state).unwrap().list_open);
        assert_eq!(rt.find("print-files"), Some((x, y)));
        advance(&mut rt, 60);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        advance(&mut rt, 4);
        // A distinct location is immediately usable, even if a link
        // on the form lies under the selected row.
        let (x, y) = rt.find("print-file-0").unwrap();
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        advance(&mut rt, 12);
        assert_eq!(
            rt.element_at(x, y).unwrap().key(),
            Some("print-repeat-click")
        );
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
        assert_eq!(current_receipt(&rt.state).unwrap().selected_copy, None);
        assert!(!rt.state.reports.report.include_identifiers);
        advance(&mut rt, 60);
        assert_eq!(rt.element_at(x, y).unwrap().key(), Some("underlying"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1. / 60.);
        assert!(rt.state.reports.report.include_identifiers);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn returning_from_a_named_pdf_keeps_the_form_grant_only_for_this_visit() {
        let (mut app, root, file) = book_with_pdf();
        app.reports.report.include_identifiers = true;
        open(&mut app, Fmt::SummaryPdf, false);
        let p = active(&app).unwrap();
        let (year, options) = (p.selection.year, p.options.clone());
        let (kind, _) = super::super::form_request(&app, Fmt::SummaryPdf, year, false);
        app.reports.print.as_mut().unwrap().export = Export::Writing;
        super::super::send_export(&mut app, Fmt::SummaryPdf, year, false, kind, options);
        let reply = Reply {
            kind: kind.into(),
            data: json!({"file": file.canonicalize().unwrap()}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        exported(&mut app, "reports.report.export", &reply);
        super::super::on_export(&mut app, &reply);
        let saved = current_receipt(&app).unwrap();
        assert_eq!(
            active(&app).unwrap().saved_privacy(saved),
            "reports:print.namedActive"
        );
        back(&mut app);
        assert!(app.reports.report.include_identifiers);
        assert_eq!(
            current_receipt(&app).unwrap().privacy,
            "reports:print.named"
        );
        app.reports.report.leave();
        assert!(!app.reports.report.include_identifiers);
        assert!(current_receipt(&app).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn new_version_expires_a_single_pdf_grant_even_if_the_switch_is_clicked_again() {
        let (mut app, root, file) = book_with_pdf();
        open(&mut app, Fmt::SummaryPdf, false);
        toggle_option(&mut app, "privacy_mode");
        toggle_option(&mut app, "include_snapshot");
        let p = active(&app).unwrap();
        assert!(p.shows_identifiers());
        let options = p.options.clone();
        let year = p.selection.year;
        let (kind, _) = super::super::form_request(&app, Fmt::SummaryPdf, year, false);
        app.reports.print.as_mut().unwrap().export = Export::Writing;
        super::super::send_export(&mut app, Fmt::SummaryPdf, year, false, kind, options);
        let reply = Reply {
            kind: "ui.reports.export_summary_pdf".into(),
            data: json!({"file": file.canonicalize().unwrap()}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        exported(&mut app, "reports.report.export", &reply);
        super::super::on_export(&mut app, &reply);
        let saved = current_receipt(&app).unwrap();
        assert_eq!(
            active(&app).unwrap().saved_privacy(saved),
            "reports:print.namedOnce"
        );
        let book = saved.book.clone();
        let reused = root.join("reused.pdf");
        let kept = root.join("kept.pdf");
        copy_to(&mut app, &book, &reused).unwrap();
        copy_to(&mut app, &book, &kept).unwrap();
        let sent = app.sent.len();
        new_version(&mut app, &mut rune::Tx::default());
        assert_eq!(
            previous_receipt(&app).unwrap().privacy,
            "reports:print.named"
        );
        assert!(!active(&app).unwrap().shows_identifiers());
        assert!(!active(&app).unwrap().viewer.ready());
        assert_eq!(
            active(&app).unwrap().privacy_scope(),
            "reports:print.grantEnded"
        );
        assert_eq!(app.sent.len(), sent + 1);
        let (request, args) = app.sent.last().unwrap();
        assert_eq!(request, "ui.reports.preview_layout");
        assert_eq!(args["options"]["privacy_mode"], true);
        assert_eq!(args["options"]["include_snapshot"], false);
        toggle_option(&mut app, "privacy_mode");
        assert_eq!(app.sent.len(), sent + 1);
        assert!(!active(&app).unwrap().shows_identifiers());

        app.clock += 1.;
        poll(&mut app, &mut rune::Tx::default());
        toggle_option(&mut app, "include_snapshot");
        let next = file.with_file_name("second.pdf");
        std::fs::write(&next, b"second").unwrap();
        let options = active(&app).unwrap().options.clone();
        app.reports.print.as_mut().unwrap().export = Export::Writing;
        super::super::send_export(&mut app, Fmt::SummaryPdf, year, false, kind, options);
        let mut reply = reply;
        reply.data["file"] = json!(next.canonicalize().unwrap());
        exported(&mut app, "reports.report.export", &reply);
        super::super::on_export(&mut app, &reply);
        let saved = current_receipt(&app).unwrap();
        assert!(saved.copies.is_empty());
        assert_eq!(saved.selected().path, next.canonicalize().unwrap());
        assert_eq!(saved.history.versions[0].copies.len(), 2);
        assert!(saved.confirmation().contains('2'));
        let second = saved.book.clone();
        copy_to(&mut app, &second, &reused).unwrap();
        assert_eq!(std::fs::read(&reused).unwrap(), b"second");
        assert!(history(&app).unwrap().versions[0].copies[0].is_none());
        back(&mut app);
        assert!(just_saved(&app, "reports:files.summary.title"));
        let saved = current_receipt(&app).unwrap();
        assert_eq!(saved.history.versions.len(), 1);
        let prior = &saved.history.versions[0].copies;
        assert_eq!(prior.len(), 2);
        assert!(prior[0].is_none());
        assert_eq!(
            prior[1].as_ref().unwrap().path,
            kept.canonicalize().unwrap()
        );
        assert_eq!(saved.contents, Contents::Summary { snapshot: true });
        assert_eq!(
            saved.history.versions[0].contents,
            Contents::Summary { snapshot: false }
        );
        assert_eq!(
            saved.history.versions[0].book.path,
            file.canonicalize().unwrap()
        );
        assert_eq!(saved.history.versions[0].privacy, "reports:print.named");
        set_history_open(&mut app, true);
        assert!(history(&app).unwrap().open);
        let saved = current_receipt(&app).unwrap();
        assert_eq!(saved.privacy, "reports:print.hidden");
        assert_eq!(saved.selected().path, reused.canonicalize().unwrap());
        assert_eq!(saved.copies.len(), 1);
        open(&mut app, Fmt::SummaryPdf, false);
        assert!(history(&app).unwrap().versions.is_empty());
        back(&mut app);
        assert!(!history(&app).unwrap().open);
        app.book_generation += 1;
        assert!(history(&app).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn receipt_is_bound_to_the_managed_pdf_and_its_export_options() {
        let (mut app, root, file) = book_with_pdf();
        open(&mut app, Fmt::SummaryPdf, false);
        toggle_option(&mut app, "include_snapshot");
        let p = app.reports.print.as_mut().unwrap();
        p.export = Export::Writing;
        let options = p.options.clone();
        // The saved PDF excludes current balances, unlike the next export.
        let year = p.selection.year;
        let (kind, next) = super::super::form_request(&app, Fmt::SummaryPdf, year, false);
        assert_eq!(next["include_snapshot"], true);
        super::super::send_export(
            &mut app,
            Fmt::SummaryPdf,
            year,
            false,
            kind,
            options.clone(),
        );
        let mut reply = Reply {
            kind: "ui.reports.export_summary_pdf".into(),
            data: json!({"file": file.canonicalize().unwrap(), "draft":true}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        exported(&mut app, "reports.ledger.exit.export", &reply);
        assert!(matches!(active(&app).unwrap().export, Export::Writing));
        exported(&mut app, "reports.report.export", &reply);
        toggle_option(&mut app, "privacy_mode");
        let p = active(&app).unwrap();
        assert!(matches!(&p.export, Export::Saved(r) if r.path == file.canonicalize().unwrap()));
        assert_eq!(p.options, options);
        new_version(&mut app, &mut rune::Tx::default());
        let book = file.canonicalize().unwrap();
        let copy = root.join("copy.pdf");
        assert!(current_receipt(&app).is_none());
        super::super::on_export(&mut app, &reply);
        assert!(app.reports.report.pending_save.is_none());
        assert!(app.reports.report.active.is_none());
        // The confirmation replaces Save with Done and Copy. Neither
        // should be activated by the tail of a double click.
        app.clock += 0.4;
        poll(&mut app, &mut rune::Tx::default());
        assert!(just_saved(&app, "reports:files.summary.title"));
        app.clock += 0.3;
        assert!(poll(&mut app, &mut rune::Tx::default()));
        assert!(!just_saved(&app, "reports:files.summary.title"));
        let r = receipt(&mut app).unwrap();
        assert_eq!(r.title, "reports:files.summary.title");
        assert_eq!(r.contents, Contents::Summary { snapshot: false });
        assert_eq!(r.confirmation(), t("sourceFunds:case.savedInBook"));
        let source = r.selected().clone();
        assert!(source.managed);
        assert!(copy_to(&mut app, &source, &root.join("copy.zip")).is_err());
        assert!(!copy.exists());
        copy_to(&mut app, &source, &copy).unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(&file).unwrap());
        let r = receipt(&mut app).unwrap();
        assert_eq!(r.warning, Some("reports:print.savedDraft"));
        assert!(r.confirmation().contains('1'));
        assert!(!r.selected().managed);
        assert_eq!(r.selected().path, copy.canonicalize().unwrap());
        let second = root.join("elsewhere").join("copy.pdf");
        std::fs::write(&copy, b"edited outside the viewer").unwrap();
        copy_to(&mut app, &source, &second).unwrap();
        assert_eq!(
            std::fs::read(&second).unwrap(),
            std::fs::read(&book).unwrap()
        );
        assert_eq!(std::fs::read(&copy).unwrap(), b"edited outside the viewer");
        copy_to(&mut app, &source, &second).unwrap();
        let r = receipt(&mut app).unwrap();
        assert_eq!(r.copies.len(), 2);
        let message = r.confirmation();
        assert!(message.contains('2'));
        assert_eq!(r.selected().path, second.canonicalize().unwrap());
        r.selected_copy = Some(0);
        assert_eq!(r.selected().path, copy.canonicalize().unwrap());
        r.selected_copy = None;
        assert_eq!(r.selected().path, book);
        assert_eq!(r.confirmation(), message);
        let outstanding = app.pending.len();
        new_version(&mut app, &mut rune::Tx::default());
        let p = active(&app).unwrap();
        assert!(matches!(p.export, Export::Idle));
        assert_eq!(previous_receipt(&app).unwrap().book, source);
        assert_eq!(p.options, options);
        assert_eq!(app.pending.len(), outstanding);
        let late = root.join("late.pdf");
        copy_to(&mut app, &source, &late).unwrap();
        assert!(!late.exists());
        // The second click on New version can land on the newly mounted switch.
        // Neither the switch nor its label can start an identified layout.
        app.clock += 0.2;
        poll(&mut app, &mut rune::Tx::default());
        toggle_option(&mut app, "privacy_mode");
        toggle_option(&mut app, "include_snapshot");
        assert_eq!(active(&app).unwrap().options, options);
        assert_eq!(app.pending.len(), outstanding);
        app.clock += 0.5;
        assert!(poll(&mut app, &mut rune::Tx::default()));
        set_history_open(&mut app, true);
        toggle_option(&mut app, "privacy_mode");
        let p = active(&app).unwrap();
        assert!(!p.history.open);
        assert!(p.shows_identifiers());
        assert_eq!(
            previous_receipt(&app).unwrap().privacy,
            "reports:print.hidden"
        );
        toggle_option(&mut app, "privacy_mode");
        assert!(!active(&app).unwrap().shows_identifiers());
        assert_eq!(previous_receipt(&app).unwrap().book, source);
        assert!(current_receipt(&app).is_none());
        back(&mut app);
        assert_eq!(app.reports.return_to_export, Some("print-receipt"));
        let r = current_receipt(&app).unwrap();
        assert_eq!(r.contents, Contents::Summary { snapshot: false });
        assert_eq!(r.copies.len(), 2);
        assert_eq!(r.selected().path, book);
        open(&mut app, Fmt::SummaryPdf, false);
        app.prefs.privacy = Privacy::HideAll;
        assert!(active(&app).is_none());
        app.prefs.privacy = Privacy::Normal;
        app.reports.print.as_mut().unwrap().export = Export::Writing;
        reply.data["file"] = json!(root.join("other.pdf"));
        exported(&mut app, "reports.report.export", &reply);
        assert!(app.reports.print.is_none());
        // A direct PDF save also needs a second, explicit action for a copy.
        app.reports.report.active = Some(Fmt::SummaryPdf);
        reply.data["file"] = json!(file);
        super::super::on_export(&mut app, &reply);
        assert!(app.reports.report.pending_save.is_none());
        assert!(app.reports.report.active.is_none());
        app.reports.report.active = Some(Fmt::Xlsx);
        super::super::on_export(&mut app, &reply);
        assert!(app.reports.report.pending_save.is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    fn deliver_page(app: &mut App, id: &str, page: u64, width: u32, height: u32) {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}"><rect width="100" height="100" fill="red"/></svg>"#
        );
        app.pending.remove(id);
        app.deliver_as(
            "reports.print.layout",
            id,
            Reply {
                kind: "ui.reports.preview_layout".into(),
                data: json!({"language":"de","pages":15,"sheets":[{"page":page,"svg":svg}]}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        active(app).unwrap().viewer.wait_decoded();
    }

    #[test]
    fn page_fetch_waits_for_revision_and_zoom_uses_the_selected_sheet() {
        use crate::app::Phase;
        for refreshing in [true, false] {
            let mut app = summary_app();
            open(&mut app, Fmt::SummaryPdf, false);
            let first = app.pending.keys().next().unwrap().clone();
            deliver_page(&mut app, &first, 1, 600, 800);
            let portrait = active(&app).unwrap().viewer.page_geometry();
            assert_eq!(portrait, (0.75, 800.));
            assert_eq!(active(&app).unwrap().viewer.needed(), Some(2));
            app.cycle.phase = Phase::StartRev;
            poll(&mut app, &mut rune::Tx::default());
            assert!(app.pending.is_empty());
            app.cycle.phase = Phase::Idle;
            poll(&mut app, &mut rune::Tx::default());
            let second = app.pending.keys().next().unwrap().clone();
            if refreshing {
                app.refresh_reads();
                assert_eq!(app.cycle.phase, Phase::StartRev);
            }
            // All layout metadata agrees even across different revisions.
            deliver_page(&mut app, &second, 2, 900, 600);
            let viewer = &mut app.reports.print.as_mut().unwrap().viewer;
            viewer.select(2, true);
            assert_eq!(
                viewer.page_geometry(),
                if refreshing { portrait } else { (1.5, 1200.) }
            );
            viewer.select(1, true);
            assert_eq!(viewer.page_geometry(), portrait);
        }
    }

    #[test]
    fn preview_lifetime_tracks_the_visible_book_form_and_privacy() {
        let mut app = summary_app();
        let form = Form::Report(Fmt::SummaryPdf, false);
        open(&mut app, Fmt::SummaryPdf, false);
        let p = active(&app).unwrap();
        let original = p.selection.clone();
        let options = p.options.clone();
        assert!(!p.viewer.ready());
        save(&mut app, &original, &options);
        assert!(app.reports.report.active.is_none());
        let first = app.pending.keys().next().unwrap().clone();
        toggle_option(&mut app, "privacy_mode");
        let p = active(&app).unwrap();
        assert_ne!(p.options, options);
        assert!(p.selection == original);
        assert!(!p.viewer.ready());
        let id = app.pending.keys().find(|id| **id != first).unwrap().clone();
        let reply = Reply {
            kind: "ui.reports.preview_layout".into(),
            data: json!({"sheets":[]}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        // A superseded response cannot replace the pending view. The current
        // response must arrive, and invalid sheets must never enable Save.
        app.deliver_as("reports.print.layout", &first, reply.clone());
        assert!(!active(&app).unwrap().viewer.failed());
        app.deliver_as("reports.print.layout", &id, reply);
        assert!(active(&app).unwrap().viewer.failed());
        assert!(!active(&app).unwrap().viewer.ready());
        assert!(app.read("ui.reports.preview_layout").is_none());
        app.prefs.privacy = Privacy::HideAll;
        assert!(active(&app).is_none());
        app.prefs.privacy = Privacy::Normal;
        app.reports.report.year = Some(2025);
        assert!(active(&app).is_none());
        app.reports.report.year = Some(2026);
        app.book_generation += 1;
        assert!(active(&app).is_none());
        app.locked = true;
        assert!(selection(&app, form).is_none());
    }
}
