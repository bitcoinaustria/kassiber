//! The transaction detail panel, docked beside Overview and Transactions
//! (ui-tauri/src/components/transactions/TransactionDetailSheet*.tsx + TransactionDetailController).
//!
//! State lives in `DetailUi`. Opening resolves the row with `ui.transactions.resolve` and reads
//! the side panels; edits go to a draft compared with the last-saved baseline; Save sends
//! `ui.transactions.metadata.update` with the web's argument rules (`draft::save_args`).

use std::collections::HashMap;

use rune::{Cx, El, Key, KeyEvent, TextEdit, Tx};
use serde_json::{Value, json};

use crate::app::{App, Reply, ToastTone};
use crate::i18n::{t, tc};
use crate::theme::Tk;

pub mod actions;
pub mod collateral;
pub(crate) mod confirmation;
pub mod dialogs;
pub mod draft;
pub(crate) mod exclusion;
pub mod graph;
pub mod header;
mod label;
pub mod linked;
pub mod loan;
mod originals;
pub mod rail;
pub(crate) mod raw;
pub mod refund;
pub mod scenes;
pub(crate) mod signatures;
pub mod tabs;
pub mod tax;
mod toolbar;
pub mod view;
pub mod widgets;

use draft::Draft;
pub use scenes::SCENES;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Details,
    Classify,
    Pricing,
    Tax,
    Linked,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::Details,
        Tab::Classify,
        Tab::Pricing,
        Tab::Tax,
        Tab::Linked,
    ];
    pub fn parse(s: &str) -> Tab {
        match s {
            "classify" => Tab::Classify,
            "pricing" => Tab::Pricing,
            "tax" => Tab::Tax,
            "linked" => Tab::Linked,
            // `graph` and `ledger` links land on Details, like anything unknown.
            _ => Tab::Details,
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Tab::Details => "details",
            Tab::Classify => "classify",
            Tab::Pricing => "pricing",
            Tab::Tax => "tax",
            Tab::Linked => "linked",
        }
    }
    pub fn label(self) -> String {
        t(&format!("transactions:sheet.tab.{}", self.code()))
    }
}

/// Which select menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    Pricing,
    Label,
    Category,
    Kind,
    AcqKind,
    ReuseSource,
    SplitAsset,
    SplitPolicy,
    Export,
    More,
    Loan,
    Payment(usize),
    Attach,
    Exclusion,
    Reason,
}

#[derive(Default, PartialEq)]
pub struct Busy {
    pub attach: bool,
    pub links: usize,
    pub loan: bool,
    pub unpair: bool,
    pub link: Option<String>,
    pub process: bool,
    pub commercial: bool,
    pub acq: bool,
    pub split: bool,
    pub reuse: bool,
}

/// The daemon's reading of a quarantined row as the Review page hands it to its sheet
/// (`QuarantineDetailContext`).
#[derive(Clone, Debug, PartialEq)]
pub struct QContext {
    pub reason: String,
    pub category: String,
    pub evidence: Value,
    pub root_label: Option<String>,
    /// The resolved root's transaction id (`root.transaction_id`), when the cause is another row.
    pub root_id: Option<String>,
}

/// Which Review list "Save & next" walks (`DetailSource`): the waiting list, nothing, or the
/// loaded rows of one cause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewSource {
    List,
    None,
    Cause(String),
}

/// What the Review page (QuarantineDashboard) gives the sheet it opens: the reading the click
/// came with (for a root on another page) and the queue "Save & next" steps through.
#[derive(Clone, Debug)]
pub struct ReviewHost {
    pub opened: Option<QContext>,
    pub source: ReviewSource,
    pub ids: Vec<String>,
}

pub struct Reuse {
    /// Freeze the option order for this dialog. A refresh must never retarget a focused
    /// ordinal to another transaction. Apply privacy when rendering, even mid-dialog.
    pub candidates: Vec<(String, String)>,
    pub source: Option<String>,
    pub list: Option<Vec<Value>>,
    pub selected: Vec<String>,
}

struct Rename {
    attachment: String,
    error: Option<String>,
    /// Only this submission may close the editor, and only while its text is unchanged.
    submitted: Option<(u64, String)>,
}

pub struct Open {
    pub collateral: collateral::Review,
    /// The loan entry picked in the Label dropdown, until it is booked.
    pub loan_pick: Option<loan::Loan>,
    pub loan_interest: TextEdit,
    /// The label that takes the mark's place with `Loan::Off`.
    pub loan_label: String,
    /// The label list shows every label, until it closes.
    pub labels_all: bool,
    /// `App::book_generation` this panel's record was read for (None before its first read): a
    /// book refresh since (an exclusion in the table, reprocessed journals) re-reads it. The
    /// first generation is 0 too, so 0 cannot also mean unread.
    pub generation: Option<u64>,
    /// This panel's identity for the requests it sends: unique per `Open`, so a reply finds the
    /// panel (active or parked) that asked, and a replaced panel (coin trail, retry) hears none.
    pub serial: u64,
    /// What the caller asked for (id, txid or explorer id).
    pub query: String,
    pub tab: Tab,
    pub record: Option<Value>,
    confirmation: Option<confirmation::Preview>,
    signatures: signatures::State,
    raw: Option<raw::State>,
    originals: originals::State,
    pub loading: bool,
    pub error: Option<String>,
    /// Coin trail: ids to go back to.
    pub trail: Vec<String>,
    /// While following a coin: the id to push when the target arrives.
    pub follow_from: Option<String>,
    pub draft: Draft,
    pub base: Draft,
    pub saving: bool,
    pub save_error: Option<String>,
    pub close_after_save: bool,
    pub next_after_save: bool,
    pub attachments: Option<Vec<Value>>,
    pub history: Option<Value>,
    older_exclusion: Option<exclusion::OlderExclusion>,
    pub events: Option<Value>,
    pub commercial: Option<Value>,
    pub select: Option<Select>,
    rename: Option<Rename>,
    /// The attachment label and selection while this panel is parked.
    parked_rename: Option<TextEdit>,
    pub links_open: bool,
    pub link_label: TextEdit,
    pub exclude_reason: TextEdit,
    pub link_urls: TextEdit,
    pub links_error: Option<String>,
    pub explorer_open: bool,
    pub explorer_error: Option<String>,
    pub reuse: Option<Reuse>,
    pub legend_open: bool,
    pub history_open: bool,
    pub history_focus: Option<String>,
    pub expanded: Vec<String>,
    pub revert_confirm: Option<(String, Option<String>, String)>,
    pub busy: Busy,
    pub attach_error: Option<String>,
    pub commercial_kind: Option<String>,
    pub refund: refund::State,
    pub commercial_error: Option<String>,
    /// The classification picked in the acquisition card: `None` until the user picks,
    /// `Some(None)` for an explicit reset to the imported classification.
    pub acq_kind: Option<Option<String>>,
    pub acq_preview: Option<Value>,
    pub acq_scope: Option<Value>,
    pub acq_error: Option<String>,
    pub split_asset: String,
    pub split_policy: String,
    pub split_error: Option<String>,
    pub split_msg: Option<String>,
    /// The split card's text fields while this panel is parked (out amount, payout,
    /// counterparty, notes); the shown panel's live in `DetailUi`.
    pub split_text: [String; 4],
    /// Partially typed tag, not yet committed to the draft, while parked.
    tag_text: String,
    /// `t` pressed: focus the tag input on the next view.
    pub focus_tag: bool,
    /// "Override Austrian category…" pressed: the category select is shown (it is hidden while
    /// the row has no override, since the engine decides the category itself).
    pub at_override: bool,
    /// Opened by the Review page: its reading and "Save & next" queue (None elsewhere).
    pub review: Option<ReviewHost>,
    /// The book the shown reading came from (`workspaceId`/`profileId` of the resolve reply).
    pub scope: Option<Value>,
    /// The open "Explain" dialog of a Tax calculation row (`CapitalGainExplanation`): its
    /// reference and `ui.reports.explain_capital_gain`'s reply.
    pub explain: Vec<(Value, crate::app::Load<Value>)>,
    /// What is unfolded in the Tax tab's calculation (`reports::report::extra::Pane`).
    pub explain_open: Vec<String>,
}

static NEXT_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
const DEFAULT_SPLIT_ASSET: &str = "BTC";
const DEFAULT_SPLIT_POLICY: &str = "carrying-value";

impl Open {
    fn set_select(&mut self, select: Option<Select>) {
        // The extra history read belongs to one opening of the exclusion popover.
        self.older_exclusion = None;
        self.labels_all = false;
        self.select = select;
    }

    fn visible_in_book(&self, app: &App) -> bool {
        !app.prefs.hide_sensitive() && self.in_current_book(app)
    }

    fn in_current_book(&self, app: &App) -> bool {
        !self.loading && self.generation == Some(app.book_generation) && self.same_book_scope(app)
    }

    fn same_book_scope(&self, app: &App) -> bool {
        !app.locked
            && self.scope.as_ref().is_some_and(|s| {
                s == &app.expected_scope()
                    && s["profile_id"].is_string()
                    && s["workspace_id"].is_string()
            })
    }

    pub(crate) fn new(query: &str, tab: Tab, trail: Vec<String>) -> Open {
        let empty = draft::baseline(&Value::Null);
        Open {
            collateral: Default::default(),
            loan_pick: None,
            loan_interest: TextEdit::default(),
            loan_label: String::new(),
            labels_all: false,
            generation: None,
            serial: NEXT_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            query: query.to_owned(),
            tab,
            record: None,
            confirmation: None,
            signatures: Default::default(),
            raw: None,
            originals: originals::State::default(),
            loading: true,
            error: None,
            trail,
            follow_from: None,
            draft: empty.clone(),
            base: empty,
            saving: false,
            save_error: None,
            close_after_save: false,
            next_after_save: false,
            attachments: None,
            history: None,
            older_exclusion: None,
            events: None,
            commercial: None,
            select: None,
            rename: None,
            parked_rename: None,
            links_open: false,
            link_urls: TextEdit::new(""),
            link_label: TextEdit::new(""),
            exclude_reason: TextEdit::new(""),
            links_error: None,
            explorer_open: false,
            explorer_error: None,
            reuse: None,
            legend_open: false,
            history_open: false,
            history_focus: None,
            expanded: vec![],
            revert_confirm: None,
            busy: Busy::default(),
            attach_error: None,
            commercial_kind: None,
            refund: Default::default(),
            commercial_error: None,
            acq_kind: None,
            acq_preview: None,
            acq_scope: None,
            acq_error: None,
            split_asset: DEFAULT_SPLIT_ASSET.into(),
            split_policy: DEFAULT_SPLIT_POLICY.into(),
            split_error: None,
            split_msg: None,
            split_text: Default::default(),
            tag_text: String::new(),
            focus_tag: false,
            at_override: false,
            review: None,
            scope: None,
            explain: vec![],
            explain_open: vec![],
        }
    }

    pub fn id(&self) -> Option<&str> {
        self.record.as_ref().map(|r| draft::s(r, "id"))
    }

    /// A request target for this panel and the transaction it shows; `key` is what else the
    /// reply must still match.
    pub fn target(&self, key: Value) -> Target {
        Target {
            panel: self.serial,
            tx: self.id().unwrap_or_default().to_owned(),
            key,
        }
    }

    fn saving(&self) -> bool {
        self.saving || self.busy.split || self.refund.busy
    }

    fn unsaved(&self) -> bool {
        self.dirty().count > 0
            || self.loan_pick.is_some()
            || self.pending_review()
            || self.links_open
            || self.split_asset != DEFAULT_SPLIT_ASSET
            || self.split_policy != DEFAULT_SPLIT_POLICY
            || self.rename.is_some()
            || !self.tag_text.is_empty()
            || self.split_text.iter().any(|s| !s.is_empty())
    }

    pub fn dirty(&self) -> draft::Dirty {
        draft::diff(&self.draft, &self.base)
    }

    /// Acquisition and commercial reviews have their own actions outside Save.
    fn pending_review(&self) -> bool {
        self.busy.acq
            || self.acq_preview.is_some()
            || self
                .acq_kind
                .as_ref()
                .is_some_and(|kind| kind != &self.base.kind)
            || self.busy.commercial
            || rail::commercial_kind_changed(self)
    }
}

/// One tab of the side panel (`RightPanel` details): the active tab's content lives in
/// `DetailUi::open`; the others are parked here.
pub struct TabSlot {
    pub parked: Option<Box<Open>>,
    /// Kept open (`pinDetail`); a page's preview (false) is replaced by the next row it opens.
    pub pinned: bool,
}

/// Which panel a request was sent for: its `Open::serial`, the transaction it showed (empty
/// while it resolves) and what else the reply must still match (the reuse source, the explained
/// reference, …; `Null` when nothing).
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub panel: u64,
    pub tx: String,
    pub key: Value,
}

impl Target {
    /// A target no panel matches.
    pub fn nowhere() -> Target {
        Target {
            panel: 0,
            tx: String::new(),
            key: Value::Null,
        }
    }
}

pub struct DetailUi {
    pub open: Option<Box<Open>>,
    // The daemon can finish writing after the originating tab has closed.
    restores: Vec<originals::Restore>,
    pub confirmation_codes: Vec<crate::verify_qr::Pending>,
    /// The copy button showing its check, and until when.
    pub copied: Option<(String, f64)>,
    /// The panel's detail tabs, in display order; `active_tab` is the one shown.
    pub tabs: Vec<TabSlot>,
    pub active_tab: usize,
    /// The tab whose icon shows the close mark (pointer over the tab chip).
    pub tab_hover: Option<usize>,
    /// Serial of the open or parked transaction targeted by the tab menu.
    pub tab_menu: Option<u64>,
    /// The `+` (Open in side panel) menu.
    pub add_open: bool,
    /// `sidePanelWidth`: default 600, 480–1680.
    pub width: f32,
    pub maximized: bool,
    /// The transactions of the saves in flight, in the order they were sent (metadata writes run
    /// one at a time and reply in order), so a reply finds its panel after a tab switch.
    /// With each, the draft that was submitted: only that becomes the saved baseline, so edits
    /// made while it saves stay dirty.
    pub saving_ids: std::collections::VecDeque<(u64, String, Draft, bool)>,
    /// Transaction and edit named by the current exclusion notification.
    exclusion_undo: Option<(String, String)>,
    /// The panel each request in flight was sent for, per reply tag (replies with one tag arrive
    /// in the order they were sent, a stale-context re-read keeping its place), so a reply after a
    /// tab switch lands on its own panel, active or parked, or is dropped with it. Saves keep
    /// `saving_ids`; the shared loan list and attachment opening need none.
    pub targets: HashMap<&'static str, std::collections::VecDeque<Target>>,
    /// `ui.loans.list` marks.
    pub loans: Option<Vec<Value>>,
    /// `App::book_generation` the marks were read in, and of each read in flight: a book
    /// refresh (a loan marked from the table) re-reads them, and an answer asked before it is
    /// dropped.
    pub loans_generation: u64,
    pub loans_asked: std::collections::VecDeque<u64>,
    /// The host's row order for "Save & next" (`set_nav_list`).
    pub nav: Vec<String>,
    pub drag_from: Option<(f32, f32)>,
    // Text fields (bound with `on_edit`, so they live outside the Option).
    pub note: TextEdit,
    pub tag: TextEdit,
    pub cur: TextEdit,
    pub price: TextEdit,
    pub value: TextEdit,
    pub source: TextEdit,
    pub rename: TextEdit,
    pub split_out: TextEdit,
    pub split_payout: TextEdit,
    pub split_counterparty: TextEdit,
    pub split_notes: TextEdit,
    pub refund_search: TextEdit,
}

impl DetailUi {
    fn panels(&self) -> impl Iterator<Item = &Open> {
        self.open
            .iter()
            .map(Box::as_ref)
            .chain(self.tabs.iter().filter_map(|s| s.parked.as_deref()))
    }

    pub(crate) fn saving(&self) -> bool {
        self.panels().any(Open::saving)
    }

    fn active_inputs(&self) -> bool {
        !self.tag.text.is_empty() || self.split_fields().iter().any(|s| !s.is_empty())
    }

    pub(crate) fn unsaved(&self) -> bool {
        (self.open.is_some() && self.active_inputs()) || self.panels().any(Open::unsaved)
    }

    fn split_fields(&self) -> [&str; 4] {
        [
            &self.split_out.text,
            &self.split_payout.text,
            &self.split_counterparty.text,
            &self.split_notes.text,
        ]
    }
}

impl Default for DetailUi {
    fn default() -> Self {
        DetailUi {
            open: None,
            restores: Vec::new(),
            confirmation_codes: Vec::new(),
            copied: None,
            tabs: vec![],
            active_tab: 0,
            tab_hover: None,
            tab_menu: None,
            add_open: false,
            width: DEFAULT_WIDTH,
            maximized: false,
            saving_ids: Default::default(),
            exclusion_undo: None,
            targets: HashMap::new(),
            loans: None,
            loans_generation: 0,
            loans_asked: Default::default(),
            nav: vec![],
            drag_from: None,
            note: TextEdit::new(""),
            tag: TextEdit::new(""),
            cur: TextEdit::new(""),
            price: TextEdit::new(""),
            value: TextEdit::new(""),
            source: TextEdit::new(""),
            rename: TextEdit::new(""),
            split_out: TextEdit::new(""),
            split_payout: TextEdit::new(""),
            split_counterparty: TextEdit::new(""),
            split_notes: TextEdit::new(""),
            refund_search: TextEdit::new(""),
        }
    }
}

pub const MIN_WIDTH: f32 = 480.0;
pub const MAX_WIDTH: f32 = 1680.0;
pub const DEFAULT_WIDTH: f32 = 600.0;
/// Below this window width the panel is a sheet over the page (`RIGHT_PANEL_SHEET_QUERY`).
pub const SHEET_BELOW: f32 = 1023.0;

// ---- Opening ----------------------------------------------------------------------------------

/// A payment that never appears on the chain by itself. Its ID is a payment hash, a VTXO or a
/// store's own payment ID, which can look like a transaction ID.
pub(crate) fn off_chain(record: &Value) -> bool {
    matches!(
        record["paymentMethod"].as_str(),
        Some("Lightning" | "Ark" | "Ecash")
    )
}

/// Opens the panel for a transaction id / txid / explorer id, on `tab` (`details`, `classify`,
/// `pricing`, `tax`, `linked`). Opening from anywhere but the coin trail clears the trail.
pub fn open(app: &mut App, id: &str, tab: &str) {
    // A page's preview takes the next row it opens; a kept tab stays and a new preview opens
    // (`RightPanel`: details with `owner === null` vs pinned ones).
    if app.detail.open.is_some()
        && app
            .detail
            .tabs
            .get(app.detail.active_tab)
            .is_some_and(|t| t.pinned)
    {
        if let Some(i) = app.detail.tabs.iter().position(|t| !t.pinned) {
            activate(app, i);
        } else {
            park_active(app);
            app.detail.tabs.push(TabSlot {
                parked: None,
                pinned: false,
            });
            app.detail.active_tab = app.detail.tabs.len() - 1;
        }
    }
    open_inner(app, id, Tab::parse(tab), vec![], None);
}

/// A search result can match a hidden or parked tab. Preserve that tab's
/// draft and keep any edited preview before opening a different result.
pub(crate) fn open_search_result(app: &mut App, id: &str) {
    let d = &mut app.detail;
    let matches = |o: &Open| o.id().unwrap_or(&o.query) == id;
    let existing = if d.open.as_deref().is_some_and(matches) {
        Some(d.active_tab)
    } else {
        d.tabs
            .iter()
            .position(|t| t.parked.as_deref().is_some_and(matches))
    };
    // Protect edited previews even when switching to an existing tab. Otherwise
    // the next row click can reuse the parked preview. Attachment renames,
    // partial tags and split payouts are outside the metadata draft.
    let active_inputs = d.active_inputs();
    for (i, slot) in d.tabs.iter_mut().enumerate() {
        let active = i == d.active_tab;
        let panel = if active { &d.open } else { &slot.parked };
        if !slot.pinned
            && panel.as_ref().is_some_and(|o| {
                o.saving || o.busy.split || o.unsaved() || (active && active_inputs)
            })
        {
            slot.pinned = true;
        }
    }
    if let Some(i) = existing {
        activate(app, i);
        // A narrow Source of funds view can hide this exact sheet to show a trace.
        if let Some(o) = &app.detail.open
            && app.provenance.sof.deferred_sheet == Some(o.serial)
        {
            app.provenance.sof.deferred_sheet = None;
        }
        if crate::assistant::hosts_panel(app) {
            app.prefs.right_panel_open = true;
            crate::assistant::set_front(app, crate::assistant::Front::Detail);
        }
    } else {
        open(app, id, "details");
    }
}

/// Opens a row from the Review page (`openDetail`): as `open`, plus the reading the click came
/// with and the list "Save & next" walks.
pub fn open_for_review(
    app: &mut App,
    id: &str,
    tab: &str,
    opened: Option<QContext>,
    source: ReviewSource,
    ids: Vec<String>,
) {
    open(app, id, tab);
    if let Some(o) = app.detail.open.as_mut() {
        o.review = Some(ReviewHost {
            opened,
            source,
            ids,
        });
    }
}

/// The Review page's hosting of the open sheet, while that page is the one on screen.
pub fn review_host(app: &App) -> Option<&ReviewHost> {
    if app.route.path() != "/review" {
        return None;
    }
    app.detail.open.as_ref().and_then(|o| o.review.as_ref())
}

/// Moves the active content into its slot.
fn park_active(app: &mut App) {
    let mut cur = app.detail.open.take();
    if let Some(o) = cur.as_mut() {
        o.collateral = Default::default();
        // A removal on its way still brings its label.
        if !o.busy.loan {
            o.loan_pick = None;
        }
        o.confirmation = None;
        o.split_text = app.detail.split_fields().map(str::to_owned);
        o.tag_text = std::mem::take(&mut app.detail.tag.text);
        if o.rename.is_some() {
            let mut edit = std::mem::take(&mut app.detail.rename);
            edit.focused = false;
            o.parked_rename = Some(edit);
        }
        o.set_select(None);
        o.link_urls.focused = false;
        o.link_label.focused = false;
        o.exclude_reason.focused = false;
    }
    if let Some(slot) = app.detail.tabs.get_mut(app.detail.active_tab) {
        slot.parked = cur;
    }
}

/// Brings tab `i` to the front.
pub fn activate(app: &mut App, i: usize) {
    app.detail.tab_menu = None;
    if i == app.detail.active_tab || i >= app.detail.tabs.len() {
        return;
    }
    park_active(app);
    app.detail.active_tab = i;
    app.detail.open = app.detail.tabs[i].parked.take();
    if let Some(d) = app.detail.open.as_ref().map(|o| o.draft.clone()) {
        sync_edits(app, &d);
    }
    restore_panel_inputs(app);
}

/// Keep the current preview in its own tab.
pub fn pin(app: &mut App) {
    pin_tab(app, app.detail.active_tab);
}

fn pin_tab(app: &mut App, i: usize) {
    if let Some(t) = app.detail.tabs.get_mut(i) {
        t.pinned = true;
    }
}

/// Closes tab `i` (the active one shows the last remaining tab, or the panel closes).
pub fn close_tab(app: &mut App, i: usize) {
    app.detail.tab_menu = None;
    app.detail.tab_hover = None;
    if i != app.detail.active_tab {
        if i < app.detail.tabs.len() {
            app.detail.tabs.remove(i);
            if i < app.detail.active_tab {
                app.detail.active_tab -= 1;
            }
        }
        return;
    }
    let in_background = crate::assistant::panel::in_front(app);
    close(app);
    if in_background && let Some(o) = &app.detail.open {
        // The next parked record is not a new request to bring Details forward.
        app.assistant.seen_detail = Some(o.serial);
    }
}

/// The host's row order, for "Save & next" (the Transactions table sets it; empty elsewhere).
#[allow(dead_code)]
pub fn set_nav_list(app: &mut App, ids: Vec<String>) {
    app.detail.nav = ids;
}

fn open_inner(app: &mut App, id: &str, tab: Tab, trail: Vec<String>, follow_from: Option<String>) {
    app.detail.tab_menu = None;
    if app.detail.tabs.is_empty()
        || app.detail.open.is_none() && app.detail.active_tab >= app.detail.tabs.len()
    {
        app.detail.tabs = vec![TabSlot {
            parked: None,
            pinned: false,
        }];
        app.detail.active_tab = 0;
    }
    let mut o = Open::new(id, tab, trail);
    o.follow_from = follow_from;
    app.detail.open = Some(Box::new(o));
    restore_panel_inputs(app);
    // The reply goes to this panel only: a query with `:` resolves to a record that need not
    // carry it, so the record alone cannot tell which panel asked.
    send_for(
        app,
        "ui.transactions.resolve",
        json!({ "query": id, "include_priced_amount": true }),
        "txd.resolve",
        Value::Null,
    );
    want_loans(app);
}

/// Reads the loan marks unless current ones are here or on their way.
fn want_loans(app: &mut App) {
    let generation = app.book_generation;
    let d = &app.detail;
    let current = d.loans.is_some() && d.loans_generation == generation;
    if current || d.loans_asked.back() == Some(&generation) {
        return;
    }
    if app
        .send("ui.loans.list", Value::Null, "txd.loans")
        .is_some()
    {
        app.detail.loans_asked.push_back(generation);
    }
}

/// `trail.follow(id)`: open another transaction and remember this one for Back.
#[allow(dead_code)]
pub fn follow(app: &mut App, id: &str) {
    let Some(o) = &app.detail.open else {
        return open(app, id, "details");
    };
    let from = o.id().map(str::to_owned);
    let trail = o.trail.clone();
    open_inner(app, id, Tab::Details, trail, from);
}

/// `trail.back()`.
pub fn back(app: &mut App) {
    let Some(o) = &mut app.detail.open else {
        return;
    };
    let Some(prev) = o.trail.pop() else { return };
    let trail = o.trail.clone();
    open_inner(app, &prev, Tab::Details, trail, None);
}

/// Whether the host wires loan links, unpairing and the pricing settings: the Transactions page
/// does, the Overview's detail does not. Loan labels are offered next to every page.
pub fn host_loans(app: &App) -> bool {
    app.route.path() == "/transactions"
}

/// Closes the active detail tab; another open tab comes to the front, else the panel closes.
pub fn close(app: &mut App) {
    let i = app.detail.active_tab;
    if i < app.detail.tabs.len() {
        app.detail.tabs.remove(i);
    }
    app.detail.open = None;
    app.detail.tab_hover = None;
    app.detail.tab_menu = None;
    app.detail.add_open = false;
    if app.detail.tabs.is_empty() {
        app.detail.maximized = false;
        app.detail.active_tab = 0;
        restore_panel_inputs(app);
        return;
    }
    let next = app.detail.tabs.len() - 1;
    app.detail.active_tab = next;
    app.detail.open = app.detail.tabs[next].parked.take();
    if let Some(d) = app.detail.open.as_ref().map(|o| o.draft.clone()) {
        sync_edits(app, &d);
    }
    restore_panel_inputs(app);
}

pub fn retry(app: &mut App) {
    if let Some(o) = &app.detail.open {
        let (q, tab, trail, host) = (o.query.clone(), o.tab, o.trail.clone(), o.review.clone());
        open_inner(app, &q, tab, trail, None);
        if let Some(o) = app.detail.open.as_mut() {
            o.review = host;
        }
    }
}

/// Loads a resolved record into panel `panel` (active or parked): baseline, text fields (the
/// active panel's), side reads, the graph.
fn load_record(app: &mut App, panel: u64, record: Value, keep_draft: bool) {
    let id = draft::s(&record, "id").to_owned();
    // The record is the saved state: the daemon answers in order, so a read sent after a save
    // includes it, and metadata changed elsewhere (an exclusion from the table, the assistant)
    // must not give way to an older save's draft.
    let base = draft::baseline(&record);
    let generation = app.book_generation;
    let active = app.detail.open.as_ref().is_some_and(|o| o.serial == panel);
    let any_tx = Target {
        panel,
        ..Target::nowhere()
    };
    let Some(o) = panel_mut(app, &any_tx) else {
        return;
    };
    let same_row = o.id() == Some(id.as_str());
    let prev_base = o.base.clone();
    // A refetched row keeps in-progress edits (§3.2); fields the user left alone take the read.
    let reset = !(keep_draft && same_row);
    if !same_row {
        o.signatures = Default::default();
    }
    let moved = !reset && draft::diff(&prev_base, &base).count > 0;
    if let Some(from) = o.follow_from.take().filter(|f| *f != id) {
        o.trail.push(from);
    }
    o.confirmation = None;
    if reset || base.excluded != prev_base.excluded {
        o.exclude_reason = TextEdit::new("");
        if matches!(o.select, Some(Select::Exclusion | Select::Reason)) {
            o.set_select(None);
        }
    }
    o.record = Some(record);
    if o.generation.is_none() {
        o.generation = Some(generation);
    }
    o.loading = false;
    o.error = None;
    if reset {
        o.base = base.clone();
        o.draft = base;
        o.tag_text.clear();
        // A parked panel's text fields are rebound from its draft when it comes to the front.
        if active {
            let d = o.draft.clone();
            sync_edits(app, &d);
        }
    } else if moved {
        o.draft = draft::rebase(&prev_base, &base, &o.draft);
        o.base = base;
        if active {
            let d = o.draft.clone();
            rebind_changed(app, &d);
        }
    }
    graph::ensure_local(app, &id);
    if !same_row || !keep_draft {
        let to = Target {
            panel,
            tx: id.clone(),
            key: Value::Null,
        };
        side_reads(app, &to);
    }
    graph::ensure_lookups(app, &id);
}

/// Rebinds only the text fields whose draft value differs from what they show, so a field being
/// typed in keeps its cursor.
fn rebind_changed(app: &mut App, d: &Draft) {
    let ui = &mut app.detail;
    for (edit, value) in [
        (&mut ui.note, &d.note),
        (&mut ui.cur, &d.manual_currency),
        (&mut ui.price, &d.manual_price),
        (&mut ui.value, &d.manual_value),
        (&mut ui.source, &d.manual_source),
    ] {
        if edit.text != *value {
            *edit = TextEdit::new(value.clone());
        }
    }
}

pub fn sync_edits(app: &mut App, d: &Draft) {
    let ui = &mut app.detail;
    ui.note = TextEdit::new(d.note.clone());
    ui.tag = TextEdit::new("");
    ui.cur = TextEdit::new(d.manual_currency.clone());
    ui.price = TextEdit::new(d.manual_price.clone());
    ui.value = TextEdit::new(d.manual_value.clone());
    ui.source = TextEdit::new(d.manual_source.clone());
}

/// Restore inputs outside the draft, starting empty for a new panel.
fn restore_panel_inputs(app: &mut App) {
    let (tag, rename, [out, payout, counterparty, notes]) = app
        .detail
        .open
        .as_mut()
        .map(|o| {
            (
                std::mem::take(&mut o.tag_text),
                // A rename may have completed while its panel was parked.
                o.parked_rename.take().filter(|_| o.rename.is_some()),
                std::mem::take(&mut o.split_text),
            )
        })
        .unwrap_or_default();
    let ui = &mut app.detail;
    ui.tag = TextEdit::new(tag);
    ui.rename = rename.unwrap_or_default();
    ui.split_out = TextEdit::new(out);
    ui.split_payout = TextEdit::new(payout);
    ui.split_counterparty = TextEdit::new(counterparty);
    ui.split_notes = TextEdit::new(notes);
}

/// The side reads of the panel and transaction `to` names.
pub fn side_reads(app: &mut App, to: &Target) {
    let id = to.tx.clone();
    let mut history = json!({ "transaction": id, "limit": 25 });
    if let Some(o) = panel_mut(app, to) {
        o.older_exclusion = None;
        if let Some(event) = &o.history_focus {
            history["include_event"] = json!(event);
        }
    }
    let reads = [
        (
            "ui.attachments.list",
            json!({ "transaction": id }),
            "txd.attachments",
        ),
        ("ui.transactions.history", history, "txd.history"),
        (
            "ui.journals.events.list",
            json!({ "transaction": id, "limit": 20 }),
            "txd.events",
        ),
        (
            "ui.transactions.commercial_context",
            json!({ "transaction": id }),
            "txd.commercial",
        ),
    ];
    for (kind, args, tag) in reads {
        send_to(app, to.clone(), kind, args, tag);
    }
    signatures::read(app, to);
    originals::read(app, to);
}

// ---- Request targets ---------------------------------------------------------------------------

/// Sends a request whose reply belongs to the panel `to` names, remembering it under `tag`.
pub(super) fn send_to(app: &mut App, to: Target, kind: &str, args: Value, tag: &'static str) {
    app.detail.targets.entry(tag).or_default().push_back(to);
    app.send(kind, args, tag);
}

/// `send_to` for the panel shown now.
pub(super) fn send_for(app: &mut App, kind: &str, args: Value, tag: &'static str, key: Value) {
    let to = active_target(app, key);
    send_to(app, to, kind, args, tag);
}

/// The shown panel as a request target (one no panel matches when none is shown).
pub(super) fn active_target(app: &App, key: Value) -> Target {
    match &app.detail.open {
        Some(o) => o.target(key),
        None => Target {
            key,
            ..Target::nowhere()
        },
    }
}

/// The panel a reply of `tag` was sent for (always drains its entry; None for untracked tags).
fn take_target(app: &mut App, tag: &str) -> Option<Target> {
    app.detail.targets.get_mut(tag)?.pop_front()
}

/// The panel `to` names, shown or parked, while it still shows `to`'s transaction (any, when
/// it was sent while the panel resolved).
pub(super) fn panel_mut<'a>(app: &'a mut App, to: &Target) -> Option<&'a mut Open> {
    let ui = &mut app.detail;
    std::iter::once(ui.open.as_deref_mut())
        .chain(ui.tabs.iter_mut().map(|t| t.parked.as_deref_mut()))
        .flatten()
        .find(|o| o.serial == to.panel && (to.tx.is_empty() || o.id() == Some(to.tx.as_str())))
}

/// Whether `to` names the panel shown now.
pub(super) fn is_active(app: &App, to: &Target) -> bool {
    app.detail
        .open
        .as_ref()
        .is_some_and(|o| o.serial == to.panel)
}

// ---- Replies ----------------------------------------------------------------------------------

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    exclusion::invalidate(app, r);
    if !tag.starts_with("txd.") {
        return;
    }
    if tag == confirmation::TAG {
        confirmation::reply(app, r);
        return;
    }
    if tag == originals::TAG {
        originals::reply(app, r);
        return;
    }
    if tag == raw::TAG {
        raw::reply(app, r);
        return;
    }
    if tag == "txd.loans" {
        let asked = app.detail.loans_asked.pop_front();
        if r.error.is_none() && asked == Some(app.book_generation) {
            app.detail.loans = r.data["marks"].as_array().cloned();
            app.detail.loans_generation = app.book_generation;
            loan::settle(app);
        }
        return;
    }
    if tag == "txd.collateral" {
        return collateral::on_reply(app, r);
    }
    if tag == exclusion::TAG {
        return exclusion::reply(app, r);
    }
    // Every save reply drains its queued entry, even after the last tab closed.
    if tag == "txd.save" {
        actions::on_saved(app, r);
        return;
    }
    // Every other reply drains its panel's entry (even with no panel left) and lands only on
    // the panel it was sent for, shown or parked.
    let target = take_target(app, tag);
    match tag {
        signatures::TAG => signatures::reply(app, r),
        refund::SAVED | refund::OPTIONS => refund::reply(app, tag, target, r),
        "txd.resolve" | "txd.reload" => {
            let Some(to) = target else { return };
            on_resolved(app, &to, tag == "txd.reload", r);
        }
        "txd.attachments" | "txd.history" | "txd.events" | "txd.commercial"
            if r.error.is_none() =>
        {
            let Some(o) = target.as_ref().and_then(|to| panel_mut(app, to)) else {
                return;
            };
            match tag {
                "txd.attachments" => {
                    o.attachments = Some(
                        r.data["attachments"]
                            .as_array()
                            .cloned()
                            .unwrap_or_default(),
                    )
                }
                "txd.history" => o.history = Some(r.data.clone()),
                "txd.events" => {
                    o.events = Some(r.data.clone());
                    if let Some(to) = &target {
                        actions::follow_explanation(app, to);
                    }
                }
                _ => o.commercial = Some(r.data.clone()),
            }
        }
        "txd.history" => {
            if let Some(o) = target.as_ref().and_then(|to| panel_mut(app, to))
                && o.history_focus.is_some()
            {
                o.history = Some(Value::Null);
            }
        }
        "txd.attachments" | "txd.events" | "txd.commercial" => {}
        "txd.explain" => {
            let Some(to) = target else { return };
            // Only a calculation the panel still shows.
            if let Some((_, load)) =
                panel_mut(app, &to).and_then(|o| o.explain.iter_mut().find(|(r, _)| *r == to.key))
            {
                *load = match &r.error {
                    Some(e) => crate::app::Load::Failed(e.clone()),
                    None => crate::app::Load::Ready(r.data.clone()),
                };
            }
        }
        _ => actions::on_reply(app, tag, target, r),
    }
}

/// A `ui.transactions.resolve` reply for the panel `to` names: the first reading (`resolve`) or
/// a re-read of the transaction it shows (`reload`, which keeps unrelated edits).
fn on_resolved(app: &mut App, to: &Target, keep: bool, r: &Reply) {
    let active = is_active(app, to);
    let record = r.data.get("transaction").filter(|v| v.is_object()).cloned();
    let Some(o) = panel_mut(app, to) else {
        return;
    };
    // A re-read must still be of the transaction the panel shows.
    let fits = record
        .as_ref()
        .is_some_and(|rec| !keep || o.id() == Some(draft::s(rec, "id")));
    if r.error.is_none() && fits {
        // `shownEnvelope.workspaceId/profileId`: the book this reading came from.
        let (w, p) = (&r.data["workspaceId"], &r.data["profileId"]);
        o.scope =
            (w.is_string() && p.is_string()).then(|| json!({"workspace_id": w, "profile_id": p}));
    }
    // The Review page drops the row it shows when it cannot read it, with a notice
    // (QuarantineDashboard).
    if let (Some(e), false, true, Some(_)) = (&r.error, keep, active, review_host(app)) {
        let title = t("journals:quarantine.detail.resolveError");
        let body = if e.is_empty() {
            title.clone()
        } else {
            e.clone()
        };
        app.toast(
            ToastTone::Error,
            &title,
            Some(body),
            Some("quarantine-resolve"),
        );
        close(app);
        return;
    }
    let failed = match (&r.error, record) {
        (None, Some(rec)) if fits => {
            load_record(app, to.panel, rec, keep);
            None
        }
        (Some(e), _) if !keep => Some(e.clone()),
        (None, None) if !keep => Some(t("transactions:route.resolveError.body")),
        _ => None,
    };
    if let Some(e) = failed
        && let Some(o) = panel_mut(app, to)
    {
        o.loading = false;
        o.error = Some(e);
    }
}

/// Re-reads the open row after a write (keeps unrelated edits) and the side panels.
pub fn reload(app: &mut App) {
    let to = active_target(app, Value::Null);
    reload_to(app, to);
}

/// The shown panel follows book refreshes: when the book changed since its record was read, it
/// reads the record (and its journal events) again, keeping unsaved edits. A parked panel
/// catches up when it comes to the front. Only this panel's reads; no book refresh.
pub fn follow_generation(app: &mut App) -> bool {
    let generation = app.book_generation;
    if app.detail.open.is_none() {
        return false;
    }
    want_loans(app);
    let Some(o) = app.detail.open.as_mut() else {
        return false;
    };
    if o.generation.is_none_or(|g| g == generation) || o.loading || o.record.is_none() {
        return false;
    }
    o.generation = Some(generation);
    reload(app);
    true
}

/// `reload` for the panel `to` names, shown or parked.
pub(super) fn reload_to(app: &mut App, to: Target) {
    if to.tx.is_empty() {
        return;
    }
    let query = to.tx.clone();
    send_to(
        app,
        to.clone(),
        "ui.transactions.resolve",
        json!({ "query": query, "include_priced_amount": true }),
        "txd.reload",
    );
    side_reads(app, &to);
}

// ---- Keys (TransactionDetailSheet.tsx:324-369) -----------------------------------------------

fn typing(app: &App) -> bool {
    let d = &app.detail;
    if d.open
        .as_ref()
        .is_some_and(|o| o.exclude_reason.focused && o.draft.excluded && !o.base.excluded)
    {
        return true;
    }
    [
        &d.note,
        &d.tag,
        &d.cur,
        &d.price,
        &d.value,
        &d.source,
        &d.rename,
        &d.split_out,
        &d.split_payout,
        &d.split_counterparty,
        &d.split_notes,
        &d.refund_search,
    ]
    .iter()
    .any(|e| e.focused)
}

fn confirm_multiline(ev: &KeyEvent) -> bool {
    ev.key == Key::Enter && (ev.mods.cmd || ev.mods.ctrl) && !ev.mods.alt && !ev.mods.shift
}

pub fn on_key(app: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(o) = app.detail.open.as_ref() else {
        return false;
    };
    // Nested dialogs take their own keys (Escape closes them via `.modal`).
    if o.links_open
        || o.confirmation.is_some()
        || o.explorer_open
        || o.reuse.is_some()
        || o.revert_confirm.is_some()
        || o.select.is_some()
    {
        return false;
    }
    if o.record.is_none() {
        if matches!(ev.key, Key::Escape) {
            close(app);
            return true;
        }
        return false;
    }
    if ev.is_command('s') {
        // The Review page's `onSave` closes its sheet; the other hosts keep it open.
        let close_after = review_host(app).is_some();
        actions::save(app, close_after, false);
        return true;
    }
    if typing(app) {
        return false;
    }
    // Focused controls handle Return first. Never claim it for a background
    // draft while working in the page beside the dock or in graph focus.
    if ev.key == Key::Enter
        && ev.mods == rune::Mods::default()
        && (tx.focused_path().is_none() || tx.focus_within("txd-panel"))
        && !graph::focus_shown(app)
        && !o.saving
        && o.dirty().count > 0
    {
        actions::confirm_edits(app);
        return true;
    }
    match &ev.key {
        Key::Escape => {
            close(app);
            true
        }
        Key::Text(s) if !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt => {
            let o = app.detail.open.as_mut().unwrap();
            match s.as_str() {
                "1" | "2" | "3" | "4" | "5" => {
                    o.tab = Tab::ALL[s.parse::<usize>().unwrap() - 1];
                    true
                }
                "e" => {
                    exclusion::toggle(o);
                    true
                }
                "t" => {
                    o.tab = Tab::Classify;
                    o.focus_tag = true;
                    app.detail.tag.focused = true;
                    let _ = tx;
                    true
                }
                _ => false,
            }
        }
        _ => false,
    }
}

// ---- Dock ---------------------------------------------------------------------------------------

/// The docked panel, or None when closed. Below 1023 pt the panel is a sheet over the page; it
/// then mounts in `layer` and the dock slot stays empty.
pub fn dock(app: &App, cx: &mut Cx<App>, tk: &Tk, layer: &mut Vec<El>) -> Option<El> {
    view::dock(app, cx, tk, layer)
}

/// Width the open panel takes from the window (for the nav's auto-fold rule); 0 when closed,
/// maximized or shown as a sheet.
pub fn docked_width(app: &App) -> f32 {
    match &app.detail.open {
        Some(_) if !app.detail.maximized && !view::sheet_mode(app) => app.detail.width,
        _ => 0.0,
    }
}

/// Opens an external target (attachment URL or file) with the system handler. Headless runs
/// never open anything.
pub fn open_external(target: impl AsRef<std::ffi::OsStr>) -> bool {
    // Tooling (snapshots, scenes, the scene check, tests) never hands a link to the browser.
    if rune::tooling::headless_run().is_some() || crate::persist::file::tooling_run() {
        return true;
    }
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(target_os = "windows")]
    let cmd = "explorer";
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let cmd = "xdg-open";
    std::process::Command::new(cmd).arg(target).spawn().is_ok()
}

pub fn toast_ok(app: &mut App, title_key: &str, body: Option<String>) {
    app.toast(ToastTone::Success, &t(title_key), body, Some("txd"));
}

pub fn toast_err(app: &mut App, title_key: &str, body: Option<String>) {
    app.toast(ToastTone::Error, &t(title_key), body, Some("txd-err"));
}

/// `{{count}} unsaved change(s)`.
pub fn unsaved_label(n: usize) -> String {
    tc("transactions:sheet.footer.unsavedChanges", n, &[])
}

/// Headless scenes: waits (up to 5 s) until the open row and its side reads have arrived, so the
/// first frame shows them.
#[allow(dead_code)]
pub fn settle(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        app.pump();
        let done = app.detail.open.as_ref().is_some_and(|o| !o.loading && (o.record.is_none() || (o.attachments.is_some() && o.history.is_some() && o.events.is_some() && o.commercial.is_some())))
            && app.detail.loans.is_some()
            // The graph area's local read, started once the row resolves.
            && !app.pending.values().any(|(_, kind, _)| kind == "ui.transactions.graph");
        if done || std::time::Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Opens a row for a scene: `pick` chooses from the snapshot's recent and activity rows.
#[allow(dead_code)]
pub fn scene_open(app: &mut App, tab: &str, pick: fn(&crate::model::Tx) -> bool) {
    let id = app.snapshot().and_then(|s| {
        s.txs
            .iter()
            .chain(s.activity_txs.iter())
            .find(|t| pick(t))
            .or(s.txs.first())
            .map(|t| t.id.clone())
    });
    if let Some(id) = id {
        open(app, &id, tab);
        settle(app);
    }
}

/// Headless scenes: pumps the daemon until `done` holds (up to 20 s; a whole-book review plan
/// takes about 4 s on the demo book).
#[allow(dead_code)]
pub fn pump_until(app: &mut App, done: fn(&App) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done(app) && std::time::Instant::now() < deadline {
        app.pump();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(test)]
mod split_tests {
    use super::*;

    #[test]
    fn search_reveals_the_selected_deferred_sheet_on_source_of_funds() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route(crate::provenance::sof::ROUTE.into());
        app.shell.window_w = SHEET_BELOW - 1.0;
        open(&mut app, "traced", "details");
        pin(&mut app);
        let serial = app.detail.open.as_ref().unwrap().serial;
        app.provenance.sof.deferred_sheet = Some(serial);
        open_search_result(&mut app, "traced");
        assert_eq!(app.provenance.sof.deferred_sheet, None);
        assert_eq!(app.detail.open.as_ref().unwrap().serial, serial);

        app.provenance.sof.deferred_sheet = Some(serial);
        open(&mut app, "another", "details");
        open_search_result(&mut app, "another");
        assert_eq!(app.provenance.sof.deferred_sheet, Some(serial));
        open_search_result(&mut app, "traced");
        assert_eq!(app.provenance.sof.deferred_sheet, None);
        assert_eq!(app.detail.open.as_ref().unwrap().serial, serial);
    }

    #[test]
    fn search_preserves_pending_reviews_but_reuses_unchanged_previews() {
        for edit in [
            "kind",
            "reset",
            "preview",
            "acq_busy",
            "commercial",
            "commercial_busy",
            "defaults",
        ] {
            let mut app = crate::app::tests::quiet_app();
            open(&mut app, "first", "tax");
            pin(&mut app);
            open(&mut app, "review", "tax");
            let o = app.detail.open.as_mut().unwrap();
            let serial = o.serial;
            o.base.kind = Some("income".into());
            o.draft.kind = o.base.kind.clone();
            o.commercial = Some(json!({"btcpay": [
                {"link":{"state":"reviewed"}},
                {"link":{"state":"suggested"},"payment":{"record_type":"payout","origin_kind":"refund"}}
            ]}));
            match edit {
                "kind" => o.acq_kind = Some(Some("buy".into())),
                "reset" => o.acq_kind = Some(None),
                "preview" => o.acq_preview = Some(json!({})),
                "acq_busy" => o.busy.acq = true,
                "commercial" => o.commercial_kind = Some("expense".into()),
                "commercial_busy" => o.busy.commercial = true,
                "defaults" => {
                    o.acq_kind = Some(o.base.kind.clone());
                    o.commercial_kind = Some("refund".into());
                }
                _ => unreachable!(),
            }
            if edit == "commercial" || edit == "reset" {
                activate(&mut app, 0);
            }
            open_search_result(&mut app, "next");
            if edit == "defaults" {
                assert_eq!(app.detail.tabs.len(), 2);
            } else {
                assert_eq!(app.detail.tabs.len(), 3, "{edit}");
                open_search_result(&mut app, "review");
                assert_eq!(app.detail.open.as_ref().unwrap().serial, serial, "{edit}");
            }
        }
    }

    #[test]
    fn search_existing_tab_protects_the_preview_from_the_next_row_click() {
        let mut app = crate::app::tests::quiet_app();
        open(&mut app, "first", "details");
        pin(&mut app);
        open(&mut app, "edited", "details");
        let o = app.detail.open.as_mut().unwrap();
        let serial = o.serial;
        o.draft.note = "pending".into();
        open_search_result(&mut app, "first");
        open(&mut app, "next", "details");
        assert_eq!(app.detail.tabs.len(), 3);
        open_search_result(&mut app, "edited");
        assert_eq!(app.detail.open.as_ref().unwrap().serial, serial);
        assert_eq!(app.detail.note.text, "pending");
    }

    #[test]
    fn search_keeps_attachment_renames_with_active_and_parked_previews() {
        for parked in [false, true] {
            let mut app = crate::app::tests::quiet_app();
            open(&mut app, "first", "details");
            pin(&mut app);
            open(&mut app, "edited", "details");
            let o = app.detail.open.as_mut().unwrap();
            o.record = Some(json!({"id":"edited"}));
            o.attachments = Some(vec![json!({"id":"x","label":"Original"})]);
            actions::start_rename(&mut app, "x", "Original");
            app.detail.rename.set_selection(0, 8);
            app.detail.rename.insert("Invoice A");
            app.detail.rename.set_selection(0, 7);
            if parked {
                activate(&mut app, 0);
                assert!(app.detail.rename.text.is_empty());
            }
            open_search_result(&mut app, "next");
            assert_eq!(app.detail.tabs.len(), 3);
            assert!(app.detail.rename.text.is_empty());
            actions::start_rename(&mut app, "y", "Invoice B");
            open_search_result(&mut app, "edited");
            assert_eq!(app.detail.rename.text, "Invoice A");
            assert_eq!(app.detail.rename.selected(), "Invoice");
            actions::commit_rename(&mut app);
            let (kind, args) = app.sent.last().unwrap();
            assert_eq!(kind, "ui.attachments.rename");
            assert_eq!(args["attachment"], "x");
            assert_eq!(args["label"], "Invoice A");

            open_search_result(&mut app, "next");
            on_reply(
                &mut app,
                "txd.rename",
                &crate::scene_reply(json!({"attachment":{"id":"x","label":"Invoice A"}}), None),
            );
            assert_eq!(app.detail.rename.text, "Invoice B");
            open_search_result(&mut app, "edited");
            assert!(app.detail.open.as_ref().unwrap().rename.is_none());
            assert!(app.detail.rename.text.is_empty());
            close(&mut app);
            assert_eq!(app.detail.rename.text, "Invoice B");
        }
    }

    #[test]
    fn search_keeps_attachment_links_with_their_transaction_until_the_batch_finishes() {
        for parked in [false, true] {
            for error in [None, Some("Failed")] {
                let mut app = crate::app::tests::quiet_app();
                open(&mut app, "first", "details");
                pin(&mut app);
                open(&mut app, "edited", "details");
                let o = app.detail.open.as_mut().unwrap();
                o.record = Some(json!({"id":"edited"}));
                o.links_open = true;
                let url = "https://example.org/invoice";
                o.link_urls = TextEdit::new(url);
                o.link_urls.set_selection(8, 19);
                if parked {
                    activate(&mut app, 0);
                    assert!(app.detail.open.as_ref().unwrap().link_urls.text.is_empty());
                }
                open_search_result(&mut app, "next");
                assert_eq!(app.detail.tabs.len(), 3);
                assert!(app.detail.open.as_ref().unwrap().link_urls.text.is_empty());
                let o = app.detail.open.as_mut().unwrap();
                o.record = Some(json!({"id":"next"}));
                o.links_open = true;
                o.link_urls = TextEdit::new("https://example.org/other");
                open_search_result(&mut app, "edited");
                assert_eq!(app.detail.open.as_ref().unwrap().link_urls.text, url);
                assert_eq!(
                    app.detail.open.as_ref().unwrap().link_urls.selected(),
                    "example.org"
                );
                actions::attach_links(&mut app);
                let (kind, args) = app.sent.last().unwrap();
                assert_eq!(kind, "ui.attachments.add");
                assert_eq!(args["transaction"], "edited");
                assert_eq!(args["url"], url);
                open_search_result(&mut app, "next");
                on_reply(
                    &mut app,
                    "txd.attach_link",
                    &crate::scene_reply(json!({}), error),
                );
                assert_eq!(
                    app.detail.open.as_ref().unwrap().link_urls.text,
                    "https://example.org/other"
                );
                close(&mut app);
                let o = app.detail.open.as_ref().unwrap();
                assert_eq!(o.links_open, error.is_some());
                assert_eq!(o.links_error.as_deref(), error);
                assert_eq!(
                    app.detail.open.as_ref().unwrap().link_urls.text,
                    if error.is_some() { url } else { "" }
                );
            }
        }
    }

    #[test]
    fn unchanged_attachment_rename_reports_failure_inline_only() {
        let mut app = crate::app::tests::quiet_app();
        open(&mut app, "edited", "details");
        actions::start_rename(&mut app, "x", "New");
        actions::commit_rename(&mut app);
        on_reply(
            &mut app,
            "txd.rename",
            &crate::scene_reply(json!({}), Some("Failed")),
        );
        let edit = app.detail.open.as_ref().unwrap().rename.as_ref().unwrap();
        assert_eq!(edit.error.as_deref(), Some("Failed"));
        assert!(app.toasts.is_empty());
    }

    #[test]
    fn older_rename_replies_leave_newer_attachment_edits_intact() {
        for parked in [false, true] {
            for error in [None, Some("Old failure")] {
                for (reopen, next, submit) in [
                    (false, "Second", false),
                    (true, "First", false),
                    (false, "Second", true),
                    (false, "First", true),
                    (false, "Original", true),
                ] {
                    let mut app = crate::app::tests::quiet_app();
                    open(&mut app, "edited", "details");
                    let o = app.detail.open.as_mut().unwrap();
                    o.record = Some(json!({"id":"edited"}));
                    o.attachments = Some(vec![json!({"id":"x","label":"Original"})]);
                    actions::start_rename(&mut app, "x", "First");
                    actions::commit_rename(&mut app);
                    if reopen {
                        actions::start_rename(&mut app, "x", next);
                    } else {
                        app.detail.rename = TextEdit::new(next);
                    }
                    if submit {
                        actions::commit_rename(&mut app);
                        assert_eq!(app.detail.targets["txd.rename"].len(), 2);
                    }
                    if parked {
                        open_search_result(&mut app, "other");
                    }
                    on_reply(
                        &mut app,
                        "txd.rename",
                        &crate::scene_reply(
                            json!({"attachment":{"id":"x","label":"First"}}),
                            error,
                        ),
                    );
                    if parked {
                        open_search_result(&mut app, "edited");
                    }
                    let o = app.detail.open.as_ref().unwrap();
                    let edit = o.rename.as_ref().expect("newer edit survives");
                    assert!(edit.error.is_none());
                    assert_eq!(
                        app.toasts
                            .iter()
                            .any(|toast| toast.tone == ToastTone::Error),
                        error.is_some()
                    );
                    assert_eq!(app.detail.rename.text, next);
                    assert_eq!(
                        o.attachments.as_ref().unwrap()[0]["label"],
                        if error.is_none() { "First" } else { "Original" }
                    );
                    if submit {
                        on_reply(
                            &mut app,
                            "txd.rename",
                            &crate::scene_reply(
                                json!({"attachment":{"id":"x","label":next}}),
                                None,
                            ),
                        );
                        assert!(app.detail.open.as_ref().unwrap().rename.is_none());
                    }
                }
            }
        }
    }

    #[test]
    fn cancelled_attachment_rename_leaves_the_preview_replaceable() {
        let mut app = crate::app::tests::quiet_app();
        open(&mut app, "old", "details");
        actions::start_rename(&mut app, "x", "Original");
        app.detail.open.as_mut().unwrap().rename = None;
        open_search_result(&mut app, "next");
        assert_eq!(app.detail.tabs.len(), 1);
        assert!(app.detail.rename.text.is_empty());
        assert!(!app.detail.rename.focused);
    }

    #[test]
    fn search_keeps_partial_tags_with_active_and_parked_previews() {
        for parked in [false, true] {
            let mut app = crate::app::tests::quiet_app();
            open(&mut app, "first", "details");
            pin(&mut app);
            open(&mut app, "edited", "details");
            app.detail.tag = TextEdit::new("partial");
            if parked {
                activate(&mut app, 0);
                assert!(app.detail.tag.text.is_empty());
            }
            open_search_result(&mut app, "next");
            assert_eq!(app.detail.tabs.len(), 3);
            assert!(app.detail.tag.text.is_empty());
            app.detail.tag = TextEdit::new("another");
            close(&mut app);
            assert_eq!(app.detail.tag.text, "partial");
            activate(&mut app, 0);
            assert!(app.detail.tag.text.is_empty());
            open_search_result(&mut app, "edited");
            assert_eq!(app.detail.tag.text, "partial");
            assert!(app.detail.open.as_ref().unwrap().draft.tags.is_empty());
        }
    }

    #[test]
    fn search_keeps_active_and_parked_split_previews() {
        for parked in [false, true] {
            for edit in ["payout", "asset", "policy", "saving"] {
                let mut app = crate::app::tests::quiet_app();
                open(&mut app, "first", "tax");
                pin(&mut app);
                open(&mut app, "split", "tax");
                let o = app.detail.open.as_mut().unwrap();
                let serial = o.serial;
                match edit {
                    "payout" => app.detail.split_payout = TextEdit::new("0.125"),
                    "asset" => o.split_asset = "LBTC".into(),
                    "policy" => o.split_policy = "taxable".into(),
                    "saving" => o.busy.split = true,
                    _ => unreachable!(),
                }
                if parked {
                    activate(&mut app, 0);
                }
                open_search_result(&mut app, "other");
                assert_eq!(app.detail.tabs.len(), 3, "{edit}, parked={parked}");
                assert!(app.detail.split_payout.text.is_empty());
                open_search_result(&mut app, "split");
                let o = app.detail.open.as_ref().unwrap();
                assert_eq!(o.serial, serial);
                if edit == "payout" {
                    assert_eq!(app.detail.split_payout.text, "0.125");
                }
            }
        }
    }

    /// The split card's inputs belong to their panel: another pinned transaction starts empty,
    /// and switching back brings each panel's own amounts (a save never pairs one panel's
    /// amounts with another's asset and policy).
    #[test]
    fn split_inputs_stay_with_their_panel() {
        let mut app = crate::app::tests::quiet_app();
        open(&mut app, "a", "tax");
        pin(&mut app);
        app.detail.split_out = TextEdit::new("0.5");
        app.detail.split_notes = TextEdit::new("A's note");
        open(&mut app, "b", "tax");
        assert_eq!(app.detail.active_tab, 1);
        assert_eq!(app.detail.split_out.text, "");
        assert_eq!(app.detail.split_notes.text, "");
        app.detail.split_out = TextEdit::new("0.2");
        activate(&mut app, 0);
        assert_eq!(app.detail.split_out.text, "0.5");
        assert_eq!(app.detail.split_notes.text, "A's note");
        activate(&mut app, 1);
        assert_eq!(app.detail.split_out.text, "0.2");
        close(&mut app);
        assert_eq!(app.detail.split_out.text, "0.5");
    }
}
