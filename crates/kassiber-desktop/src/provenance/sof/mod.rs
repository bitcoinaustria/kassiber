//! Source of funds (`/source-of-funds`; `/proof-funds` redirects here):
//! transaction selection, report editing, local tracing and export.
//!
//! - `model`: the pure helpers (model.ts, caseScope.ts, journey.ts, findingCopy.ts,
//!   provenanceGraph.ts and the evidence graph's layout), unit-tested;
//! - `kit`: the shadcn pieces and Tailwind tones the stages use;
//! - `graph`: the interactive `EvidenceGraph` canvas over the report's `simplified_flow`;
//! - `target` / `trace` / `disclose`: the stages and their panels;
//! - `page`: navigation, case header, readiness alerts and confirmation.
//!
//! Case reads are local and scoped with the book's `expected_scope` from `ui.workspace.health`.
//! On entry the app checks for stale journals and can rebuild them without pairing.
//! Opening an incomplete route also runs `ui.source_funds.assemble`
//! once per (profile, target, input version), which derives structural chain edges from local
//! observations (no network). Explorer links on the disclosure list open the user's configured
//! explorer only from a press (egress the user asks for). Exports write into the book's
//! `exports/reports` folder, then ask where to keep a copy with the native Save dialog.

pub mod bank;
pub mod disclose;
pub mod graph;
mod held;
pub mod kit;
pub mod model;
pub mod page;
mod questions;
pub mod scenes;
mod statement;
pub mod target;
pub mod trace;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use rune::{FileDialogOptions, KeyEvent, TextEdit, Tx};
use serde_json::{Map, Value, json};

use crate::app::{App, Reply, ToastTone};
use crate::i18n::{t, tc, tr};
use model::{Filters, LinkForm, NO_ATTACHMENT};

pub const ROUTE: &str = "/source-of-funds";

/// A specific transaction opens directly on its evidence, with the whole amount.
pub fn trace_target(app: &mut App, id: &str) {
    app.navigate(&format!(
        "{ROUTE}?tx={}&stage=trace",
        crate::transactions::encode(id)
    ));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Target,
    Trace,
    Disclose,
    Export,
}

impl Stage {
    pub fn id(self) -> &'static str {
        match self {
            Stage::Target => "target",
            Stage::Trace => "trace",
            Stage::Disclose => "disclose",
            Stage::Export => "export",
        }
    }
    /// `migrateStage`: older drafts carry the retired wizard step names.
    pub fn parse(v: &str) -> Stage {
        match v {
            "trace" | "review" => Stage::Trace,
            "disclose" => Stage::Disclose,
            "export" => Stage::Export,
            _ => Stage::Target,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Popup {
    Filters(Option<&'static str>),
    Select(&'static str),
}

/// One local read the case keeps (a `useDaemon` query): replies cached by their argument key,
/// at most one request in flight; a key whose cache is stale refetches while still shown.
#[derive(Default)]
pub struct Query {
    pub cache: HashMap<String, Value>,
    pub errors: HashMap<String, String>,
    pub stale: HashSet<String>,
    pub inflight: Option<String>,
    /// `App::book_generation` the request in flight was sent in.
    pub inflight_generation: u64,
    pub current: String,
}

impl Query {
    pub fn data(&self) -> Option<&Value> {
        self.cache.get(&self.current)
    }
    pub fn fetching(&self) -> bool {
        self.inflight.as_deref() == Some(self.current.as_str())
    }
    /// No data yet for the current key and a request on its way (`isLoading`).
    pub fn loading(&self) -> bool {
        self.data().is_none()
            && !self.errors.contains_key(&self.current)
            && (self.fetching() || self.inflight.is_some())
    }
    pub fn error(&self) -> bool {
        self.errors.contains_key(&self.current)
    }
    pub fn success(&self) -> bool {
        self.data().is_some() && !self.error()
    }
    /// Marks everything stale (a mutation invalidated it); the current key refetches on the next
    /// poll while its data stays on screen.
    pub fn invalidate(&mut self) {
        let keep = self.current.clone();
        self.cache.retain(|k, _| *k == keep);
        self.errors.clear();
        self.stale = self.cache.keys().cloned().collect();
    }
}

/// The source / gap form (`sourceForm`).
pub struct SourceForm {
    pub source_type: String,
    pub link_type: String,
    pub label: TextEdit,
    pub asset: TextEdit,
    pub amount: TextEdit,
    pub description: TextEdit,
    pub attachment_id: String,
    pub to_transaction: String,
}

impl Default for SourceForm {
    fn default() -> Self {
        SourceForm {
            source_type: "fiat_purchase".into(),
            link_type: "manual_source".into(),
            label: TextEdit::new(""),
            asset: TextEdit::new("BTC"),
            amount: TextEdit::new(""),
            description: TextEdit::new(""),
            attachment_id: NO_ATTACHMENT.into(),
            to_transaction: String::new(),
        }
    }
}

impl SourceForm {
    fn select_type(&mut self, ty: &str) {
        self.source_type = ty.to_owned();
        if ty == "missing_history" {
            self.link_type = "missing_history".into();
        } else if self.link_type == "missing_history" {
            self.link_type = "manual_source".into();
        }
    }

    fn label_for_book(&self, focused: bool) -> String {
        if focused && (self.source_type == "missing_history" || self.label.text.trim().is_empty()) {
            t(&format!("sourceFunds:sourceType.{}", self.source_type))
        } else {
            self.label.text.to_owned()
        }
    }

    fn matching_gap<'a>(&self, report: &'a Value) -> Option<&'a Value> {
        model::arr(&report["explain_gates"], "blockers")
            .iter()
            .find(|f| {
                f["ref"] == self.to_transaction
                    && model::origin_gap(f)
                    && model::amount_input(&f["amount_msat"]) == self.amount.text.as_str()
                    && f["asset"] == self.asset.text.as_str()
            })
    }
}

/// The manual link form (`manualLinkForm`).
pub struct ManualForm {
    pub from_transaction: String,
    pub to_transaction: String,
    pub link_type: String,
    pub confidence: String,
    pub allocation: TextEdit,
    pub from_allocation: TextEdit,
    pub explanation: TextEdit,
    pub attachment_id: String,
}

impl Default for ManualForm {
    fn default() -> Self {
        ManualForm {
            from_transaction: String::new(),
            to_transaction: String::new(),
            link_type: "self_transfer".into(),
            confidence: "strong".into(),
            allocation: TextEdit::new(""),
            from_allocation: TextEdit::new(""),
            explanation: TextEdit::new(""),
            attachment_id: NO_ATTACHMENT.into(),
        }
    }
}

/// The link editor's text fields over `LinkForm`'s selects.
pub struct LinkEdit {
    pub link_type: String,
    pub confidence: String,
    pub allocation: TextEdit,
    pub from_allocation: TextEdit,
    pub explanation: TextEdit,
    pub attachment_id: String,
}

impl Default for LinkEdit {
    fn default() -> Self {
        LinkEdit::from(&LinkForm::default())
    }
}

impl LinkEdit {
    pub fn from(f: &LinkForm) -> LinkEdit {
        LinkEdit {
            link_type: f.link_type.clone(),
            confidence: f.confidence.clone(),
            allocation: TextEdit::new(&f.allocation_amount),
            from_allocation: TextEdit::new(&f.from_allocation_amount),
            explanation: TextEdit::new(&f.explanation),
            attachment_id: f.attachment_id.clone(),
        }
    }
    pub fn form(&self) -> LinkForm {
        LinkForm {
            link_type: self.link_type.clone(),
            confidence: self.confidence.clone(),
            allocation_amount: self.allocation.text.to_owned(),
            from_allocation_amount: self.from_allocation.text.to_owned(),
            explanation: self.explanation.text.to_owned(),
            attachment_id: self.attachment_id.clone(),
        }
    }
}

/// Per-book draft. Disclosure permissions only belong to the active review.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub target: String,
    pub target_amount: String,
    pub report_purpose: String,
    pub planned_destination: String,
    pub planned_note: String,
    pub diagram_detail: String,
    pub selected_recipient: String,
    pub current_step: String,
}

/// A finished export: the case it saved and the file it wrote, for the recipe it was made from.
#[derive(Clone, Debug)]
pub struct Completed {
    pub(crate) pdf: Option<crate::reports::report::print::Receipt>,
    pub recipe: String,
    pub path: String,
    pub case: Value,
    pub filename: String,
    pub bundle: bool,
    pub actions: Vec<crate::toastopen::ToastAction>,
}

/// A written export waiting for its Save As answer.
#[derive(Clone, Debug)]
pub struct Written {
    pub bundle: bool,
    pub path: String,
    pub filename: String,
}

/// The graph's camera and selection (`EvidenceGraph`).
#[derive(Clone, Debug, Default)]
pub struct GraphView {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub touched: bool,
    pub drag: Option<(f32, f32)>,
    pub selected: Option<(bool, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edition {
    Overview,
    PaymentPath,
    Technical,
}

impl Edition {
    fn compact(self) -> bool {
        self != Self::Technical
    }
    fn label(self) -> &'static str {
        match self {
            Self::Overview => "sourceFunds:review.summaryOnly",
            Self::PaymentPath => "sourceFunds:review.paymentPath",
            Self::Technical => "sourceFunds:review.technical",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum PathLoad {
    CheckJournals,
    Reading,
    Ready,
}

/// One mounted case (`SourceFundsCase`): reset whenever the route's target or the book changes.
pub struct Case {
    /// Initial view for routes without an explicit fragment.
    entry: Stage,
    pub purpose: String,
    pub target: TextEdit,
    pub amount: TextEdit,
    pub planned_destination: TextEdit,
    pub planned_note: TextEdit,
    pub reveal_mode: String,
    pub diagram_detail: String,
    pub amount_precision: String,
    /// Full report choices stay local until the user opts in on this target.
    pub edition: Edition,
    pub summary_target_id: bool,
    pub path_amounts: bool,
    pub mask_recipient: bool,
    pub omit_sections: Vec<String>,
    pub reveal_overrides: BTreeMap<String, String>,
    pub recipient: String,
    pub search: TextEdit,
    pub filters: Filters,
    pub show_advanced: bool,
    pub show_coverage: bool,
    pub open: HashSet<String>,
    pub selected_link: String,
    pub inspected: Option<Value>,
    pub link: LinkEdit,
    pub source: SourceForm,
    // Keep the manual editor intact while a specific missing origin is open.
    manual_source: Option<SourceForm>,
    origin_drafts: HashMap<String, SourceForm>,
    pub manual: ManualForm,
    pub assembled: Option<Value>,
    pub reviewed_fingerprint: Option<String>,
    pub completed: Option<Completed>,
    pub export_failure: Option<String>,
    /// The export running: (bundle?, recipe key it started from, saved case once saved).
    pub exporting: Option<(bool, String, Option<Value>)>,
    proof: bool,
    held: held::Held,
    pub graph: HashMap<&'static str, GraphView>,
    /// Transaction pages of the current filter key: rows and the next cursor.
    pub pages: Vec<Value>,
    pub next_cursor: Option<String>,
    pub pages_key: String,
    // Paired rows omit direction. Only the inbound query identifies a receipt.
    pages_receipts: bool,
    pub pages_error: bool,
    pub pages_loading: bool,
    pub last_target: String,
    path_load: PathLoad,
    /// The trace stage's bank statements panel.
    pub bank: bank::Panel,
    questions: questions::Panel,
    statement: statement::Panel,
}

impl Case {
    fn new(d: &Draft, initial: &str) -> Case {
        // A route opened for another transaction must not inherit the previous case amount/options.
        let fresh = Draft::default();
        let d = if !initial.is_empty() && initial != d.target {
            &fresh
        } else {
            d
        };
        let or = |v: &str, def: &str| {
            if v.is_empty() {
                def.to_owned()
            } else {
                v.to_owned()
            }
        };
        Case {
            entry: Stage::parse(&d.current_step),
            purpose: or(&d.report_purpose, "existing_transaction"),
            target: TextEdit::new(if initial.is_empty() {
                &d.target
            } else {
                initial
            }),
            amount: TextEdit::new(&d.target_amount),
            planned_destination: TextEdit::new(&d.planned_destination),
            planned_note: TextEdit::new(&d.planned_note),
            // A restored draft does not grant permission to reveal IDs.
            reveal_mode: "labels_only".into(),
            diagram_detail: or(&d.diagram_detail, "summary"),
            amount_precision: "btc".into(),
            edition: Edition::Overview,
            summary_target_id: false,
            path_amounts: false,
            mask_recipient: true,
            omit_sections: if d.diagram_detail == "detailed" {
                vec![]
            } else {
                ["flow_levels", "graph_nodes"]
                    .iter()
                    .map(|s| (*s).to_owned())
                    .collect()
            },
            reveal_overrides: BTreeMap::new(),
            recipient: d.selected_recipient.clone(),
            search: TextEdit::new(""),
            filters: Filters::default(),
            show_advanced: false,
            show_coverage: false,
            open: HashSet::new(),
            selected_link: String::new(),
            inspected: None,
            link: LinkEdit::default(),
            source: SourceForm::default(),
            manual_source: None,
            origin_drafts: HashMap::new(),
            manual: ManualForm::default(),
            assembled: None,
            reviewed_fingerprint: None,
            completed: None,
            export_failure: None,
            exporting: None,
            proof: false,
            held: held::Held::default(),
            graph: HashMap::new(),
            pages: vec![],
            next_cursor: None,
            pages_key: String::new(),
            pages_receipts: false,
            pages_error: false,
            pages_loading: false,
            last_target: String::new(),
            path_load: PathLoad::CheckJournals,
            bank: bank::Panel::default(),
            questions: questions::Panel::default(),
            statement: statement::Panel::default(),
        }
    }

    fn draft(&self, view: Stage) -> Draft {
        Draft {
            target: self.target.text.to_owned(),
            target_amount: self.amount.text.to_owned(),
            report_purpose: self.purpose.clone(),
            planned_destination: self.planned_destination.text.to_owned(),
            planned_note: self.planned_note.text.to_owned(),
            diagram_detail: self.diagram_detail.clone(),
            selected_recipient: self.recipient.clone(),
            current_step: view.id().to_owned(),
        }
    }

    fn change_edition(&mut self, edition: Edition) {
        if self.edition == edition {
            return;
        }
        self.edition = edition;
        self.reveal_mode = "labels_only".into();
        self.reveal_overrides.clear();
        self.mask_recipient = true;
        self.summary_target_id = false;
        self.path_amounts = false;
        self.reviewed_fingerprint = None;
        self.open.remove("path-options");
        self.open.remove("advanced-pdf");
        self.statement.clear_releases();
    }

    pub fn selected_target(&self) -> String {
        self.target.text.trim().to_owned()
    }

    fn edit_origin(&mut self, finding: &Value) {
        let id = model::s(finding, "ref");
        if self.manual_source.is_some() {
            return;
        }
        let mut form = self.origin_drafts.remove(id).unwrap_or_else(|| SourceForm {
            source_type: String::new(),
            to_transaction: id.to_owned(),
            ..SourceForm::default()
        });
        form.amount = TextEdit::new(model::amount_input(&finding["amount_msat"]));
        form.asset = TextEdit::new(model::s(finding, "asset"));
        self.manual_source = Some(std::mem::replace(&mut self.source, form));
    }

    fn close_origin(&mut self, keep: bool) {
        if let Some(editor) = self.manual_source.take() {
            let form = std::mem::replace(&mut self.source, editor);
            if keep {
                self.origin_drafts.insert(form.to_transaction.clone(), form);
            }
        }
    }

    fn open_editor(&mut self) {
        self.open.insert("trace-tools".into());
        self.show_advanced = true;
    }

    pub fn is_open(&self, k: &str) -> bool {
        self.open.contains(k)
    }
}

#[derive(Default)]
pub struct Sof {
    /// Keep a pinned or edited sheet available on Back without covering the trace.
    pub deferred_sheet: Option<u64>,
    /// `App::book_generation` the reads below were last checked against: a book refresh (an
    /// exclusion, reprocessed journals) marks them stale, so the investigation revalidates.
    pub generation: u64,
    /// `ui.workspace.health`: the canonical scope, None until it answers; Err when it failed.
    pub scope: Option<Result<(String, String), String>>,
    pub health_sent: bool,
    pub mounted: Option<String>,
    /// For each write in flight, by kind ("assemble", "create_link", "create_source",
    /// "source_link"), oldest first: the case (`mounted`) it was sent from. Its reply updates
    /// that case's form or summary only while it is still the one on screen.
    pub sent_from: HashMap<&'static str, std::collections::VecDeque<Option<String>>>,
    pub case: Option<Case>,
    /// The target list's scroll stands at its end (`crate::ui::more::watch`).
    pub targets_at_end: bool,
    pub drafts: HashMap<String, Draft>,
    pub auto_assembled: HashSet<String>,
    pub popup: Option<Popup>,
    pub trigger_w: HashMap<&'static str, f32>,
    pub preview: Query,
    pub resolved: Query,
    pub diagram: Query,
    pub coverage: Query,
    pub sources: Query,
    pub evidence: Query,
    pub recipients: Query,
    pub wallets: Query,
    /// Mutations in flight, by tag.
    pub busy: HashSet<&'static str>,
    pub pending_save: Option<Written>,
    /// For each source being created, in send order, the link it gets once created: the form
    /// as it was submitted, not as it reads when the source comes back.
    pub source_links: std::collections::VecDeque<Value>,
    /// A delayed reply must not clear the editor for a different payment.
    submitted_source: Option<(String, bool)>,
    /// For each link review in flight, in send order: the link, the evidence to attach once
    /// accepted, and its type (for the toast), as submitted. The page may be gone or showing
    /// another link when the answer comes.
    pub reviews: std::collections::VecDeque<(String, String, String)>,
    /// For each evidence attach in flight: the reviewed link's type (for the toast).
    pub attaching: std::collections::VecDeque<String>,
    /// For each case save of an export in flight: (bundle, recipe, arguments of a proof) as asked.
    /// The mounted case may be another one when the answer comes.
    pub saves: std::collections::VecDeque<(bool, String, Option<Value>)>,
    /// The copy button pressed last, and until when it says so.
    copied: Option<(String, f64)>,
    /// For each export render in flight: (bundle, recipe, the saved case) as asked.
    pub exports: std::collections::VecDeque<(bool, String, Value)>,
    /// The bank statements panel's reads.
    pub bank: bank::Reads,
    /// Keep a submitted decision alive across navigation, so other screens refresh too.
    review_apply: Option<(crate::app::Ticket, String)>,
}

// ---- Scope and requests -----------------------------------------------------------------------

fn scope_value(app: &App) -> Option<Value> {
    match &app.provenance.sof.scope {
        Some(Ok((w, p))) => Some(json!({"workspace_id": w, "profile_id": p})),
        _ => None,
    }
}

/// Every request inside the case carries the book's scope (`scopedDaemonArgs`).
fn scoped(app: &App, args: Value) -> Value {
    let mut a = match args {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if let Some(s) = scope_value(app) {
        a.insert("expected_scope".into(), s);
    }
    Value::Object(a)
}

fn send(app: &mut App, kind: &str, args: Value, tag: &'static str) -> bool {
    let a = scoped(app, args);
    app.send(kind, a, tag).is_some()
}

fn database_identity(app: &App) -> String {
    app.launch
        .data_root
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "local".into())
}

fn draft_key(app: &App) -> Option<String> {
    match &app.provenance.sof.scope {
        Some(Ok((w, p))) => Some(model::draft_key(&database_identity(app), w, p)),
        _ => None,
    }
}

/// Fragments name a view of the same case. They carry neither a transaction
/// identifier nor a disclosure choice and never change the request scope.
fn case_route(app: &App) -> &str {
    app.route.0.split('#').next().unwrap_or_default()
}

/// `?tx=` / `?transaction=` on the route.
pub fn initial_target(app: &App) -> String {
    let q = case_route(app)
        .split_once('?')
        .map(|(_, q)| q)
        .unwrap_or("");
    let mut tx = None;
    let mut transaction = None;
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = percent_decode(v);
        match k {
            "tx" => tx = Some(v),
            "transaction" => transaction = Some(v),
            _ => {}
        }
    }
    tx.or(transaction).unwrap_or_default()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 3 <= b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `previewArgs`.
pub fn preview_args(c: &Case) -> Value {
    let mut a = Map::new();
    a.insert("evidence_grades".into(), json!(true));
    a.insert("max_depth".into(), json!(32));
    a.insert("target_transaction".into(), json!(c.selected_target()));
    if !c.amount.text.is_empty() {
        a.insert(
            "target_amount".into(),
            json!(c.amount.text.trim().replace(',', ".")),
        );
    }
    a.insert("report_purpose".into(), json!(c.purpose));
    if c.purpose == "planned_exchange_sale" {
        if !c.planned_destination.text.is_empty() {
            a.insert(
                "planned_destination".into(),
                json!(c.planned_destination.text),
            );
        }
        if !c.planned_note.text.is_empty() {
            a.insert("planned_note".into(), json!(c.planned_note.text));
        }
    }
    if c.edition.compact() {
        let show_id = c.summary_target_id && c.purpose == "existing_transaction";
        a.insert(
            "reveal_mode".into(),
            json!(if show_id { "minimal" } else { "labels_only" }),
        );
        a.insert("report_options".into(), json!({
            "diagram_detail":if c.edition == Edition::PaymentPath && c.path_amounts {"detailed"} else {"summary"}, "amount_precision":c.amount_precision,
            "mask_recipient":true,
            "omit_sections": if c.edition == Edition::PaymentPath { vec!["identifying_details","intermediate_details"] } else { vec!["identifying_details"] },
            "reveal_overrides": if c.edition == Edition::PaymentPath { json!(c.reveal_overrides) } else { json!({}) }
        }));
        if c.statement.recipe.is_object() {
            a.insert("statement".into(), c.statement.recipe.clone());
        }
        return Value::Object(a);
    }
    a.insert("reveal_mode".into(), json!(c.reveal_mode));
    if !c.recipient.is_empty() {
        a.insert("recipient".into(), json!(c.recipient));
    }
    a.insert(
        "report_options".into(),
        json!({
            "diagram_detail": c.diagram_detail,
            "amount_precision": c.amount_precision,
            "mask_recipient": c.mask_recipient,
            "omit_sections": c.omit_sections,
            "reveal_overrides": c.reveal_overrides,
        }),
    );
    Value::Object(a)
}

/// Starts the read `q` for `key` when it has none (or a stale one) and nothing is in flight.
fn want(
    app: &mut App,
    pick: fn(&mut Sof) -> &mut Query,
    kind: &str,
    args: Value,
    tag: &'static str,
    enabled: bool,
) {
    let key = if enabled {
        args.to_string()
    } else {
        String::new()
    };
    let generation = app.book_generation;
    let q = pick(&mut app.provenance.sof);
    q.current = key.clone();
    if !enabled || q.inflight.is_some() {
        return;
    }
    let need =
        (!q.cache.contains_key(&key) && !q.errors.contains_key(&key)) || q.stale.contains(&key);
    if !need {
        return;
    }
    q.inflight = Some(key.clone());
    q.stale.remove(&key);
    q.inflight_generation = generation;
    if !send(app, kind, args, tag) {
        pick(&mut app.provenance.sof).inflight = None;
    }
}

fn landed(q: &mut Query, r: &Reply, generation: u64) {
    let Some(key) = q.inflight.take() else { return };
    if q.inflight_generation != generation {
        // Asked before the latest book refresh: not cached; the next poll reads it again.
        q.stale.insert(key);
        return;
    }
    match &r.error {
        Some(e) => {
            q.errors.insert(key.clone(), e.clone());
            q.cache.remove(&key);
        }
        None => {
            q.errors.remove(&key);
            q.cache.insert(key, r.data.clone());
        }
    }
}

/// The case's review packet (`preview.data.data`).
pub fn context(app: &App) -> Option<&Value> {
    app.provenance.sof.preview.data()
}

/// `report`: the canonical report, with the printable diagrams while disclosure is shown.
pub fn report(app: &App) -> Option<&Value> {
    context(app).map(|c| &c["report"]).filter(|r| r.is_object())
}

pub fn diagrams(app: &App) -> Option<&Value> {
    let sof = &app.provenance.sof;
    if sof.diagram.fetching() {
        return None;
    }
    sof.diagram
        .data()
        .map(|d| &d["diagrams"])
        .filter(|d| d.is_object())
}

pub fn selected_tx_id(app: &App) -> String {
    context(app)
        .map(|c| model::s(&c["target"], "transaction_id").to_owned())
        .unwrap_or_default()
}

pub fn selected_tx(app: &App) -> Option<&Value> {
    app.provenance
        .sof
        .resolved
        .data()
        .map(|d| &d["transaction"])
        .filter(|t| t.is_object())
}

pub fn exportable(app: &App) -> bool {
    report(app).is_some_and(|r| r["explain_gates"]["exportable"].as_bool() == Some(true))
}

/// Whether an export can carry a proof. The proof names the deposit's transaction ID, so the
/// reviewed report must show it. A ZIP carries none, and a compact report with originals can only be
/// saved as one.
fn provable(app: &App, c: &Case, bundle: bool) -> bool {
    let zip = bundle || c.edition.compact() && c.statement.originals();
    !zip && report(app).is_some_and(|r| !model::s(&r["target"], "external_id").is_empty())
}

/// Whether the proof the user asked for still lacks a wallet's signature. An option that is not
/// on screen holds nothing up.
fn unsigned(app: &App) -> bool {
    let case = app.provenance.sof.case.as_ref();
    case.is_some_and(|c| c.proof && c.held.waits(&selected_tx_id(app)) && provable(app, c, false))
}

pub fn fingerprint(app: &App) -> Option<String> {
    context(app)
        .map(|c| model::s(c, "review_fingerprint").to_owned())
        .filter(|s| !s.is_empty())
}

fn scope_truncated(app: &App) -> bool {
    context(app).is_some_and(|c| c["scope_truncated"].as_bool() == Some(true))
}

/// `current`: a report for the current recipe that is neither refreshing, failed nor truncated.
pub fn current(app: &App) -> bool {
    let sof = &app.provenance.sof;
    report(app).is_some_and(|r| {
        let limited = model::arr(&r["report_options"], "omit_sections")
            .iter()
            .any(|v| v == "identifying_details");
        let path = model::arr(&r["report_options"], "omit_sections")
            .iter()
            .any(|v| v == "intermediate_details");
        sof.case.as_ref().is_some_and(|c| {
            let args_key = preview_args(c).to_string();
            sof.preview.current == args_key
                && c.edition.compact() == limited
                && (c.edition == Edition::PaymentPath) == path
        })
    }) && !app.journals_updating()
        && !mutating(app)
        && !sof.preview.stale.contains(&sof.preview.current)
        && !sof.preview.fetching()
        && !sof.preview.error()
        && !sof.resolved.error()
        && !scope_truncated(app)
        && !sof
            .case
            .as_ref()
            .is_some_and(|c| c.edition.compact() && c.statement.edit.is_some())
}

pub fn preview_ready(app: &App) -> bool {
    let d = &app.provenance.sof.diagram;
    model::can_approve(
        current(app),
        exportable(app),
        d.fetching()
            || d.data().is_none()
            || d.current != app.provenance.sof.preview.current
            || d.stale.contains(&d.current),
        d.error(),
        fingerprint(app).as_deref(),
    )
}

pub fn can_export(app: &App) -> bool {
    let rf = app
        .provenance
        .sof
        .case
        .as_ref()
        .and_then(|c| c.reviewed_fingerprint.clone());
    model::is_reviewed(
        current(app),
        exportable(app),
        fingerprint(app).as_deref(),
        rf.as_deref(),
    )
}

/// The stage on screen: no target → target; export without a matching review → disclose.
pub fn stage(app: &App) -> Stage {
    let sof = &app.provenance.sof;
    let Some(c) = &sof.case else {
        return Stage::Target;
    };
    if c.selected_target().is_empty() {
        return Stage::Target;
    }
    let requested = app
        .route
        .0
        .split_once('#')
        .map(|(_, view)| Stage::parse(view))
        .unwrap_or(c.entry);
    if requested == Stage::Export {
        let still = model::is_reviewed(
            !sof.preview.error() && !sof.resolved.error() && !scope_truncated(app),
            exportable(app),
            fingerprint(app).as_deref(),
            c.reviewed_fingerprint.as_deref(),
        );
        if !still {
            return Stage::Disclose;
        }
    }
    requested
}

/// The recipe a completed export or a failure is bound to.
pub fn recipe_key(app: &App) -> String {
    let c = app.provenance.sof.case.as_ref();
    json!([c.map(preview_args).unwrap_or(Value::Null), fingerprint(app)]).to_string()
}

pub fn links(app: &App) -> Vec<Value> {
    context(app)
        .map(|c| model::arr(c, "links").to_vec())
        .unwrap_or_default()
}

pub fn sources(app: &App) -> Vec<Value> {
    let sof = &app.provenance.sof;
    let adv = sof.case.as_ref().is_some_and(|c| c.show_advanced);
    if adv && let Some(d) = sof.sources.data() {
        return model::arr(d, "sources").to_vec();
    }
    context(app)
        .map(|c| model::arr(c, "sources").to_vec())
        .unwrap_or_default()
}

pub fn evidence(app: &App) -> Vec<Value> {
    let sof = &app.provenance.sof;
    let adv = sof
        .case
        .as_ref()
        .is_some_and(|c| c.show_advanced || c.manual_source.is_some());
    if adv && let Some(d) = sof.evidence.data() {
        return model::arr(d, "attachments").to_vec();
    }
    context(app)
        .map(|c| model::arr(c, "evidence").to_vec())
        .unwrap_or_default()
}

pub fn bulk_eligible(app: &App) -> Vec<String> {
    context(app)
        .map(|c| {
            model::arr(&c["bulk_review"], "eligible_link_ids")
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The link the editor shows: the chosen one, else the first suggested, else the first.
pub fn selected_link(app: &App) -> Option<Value> {
    let ls = links(app);
    let id = app
        .provenance
        .sof
        .case
        .as_ref()
        .map(|c| c.selected_link.clone())
        .unwrap_or_default();
    ls.iter()
        .find(|l| model::s(l, "id") == id)
        .or_else(|| ls.iter().find(|l| model::s(l, "state") == "suggested"))
        .or(ls.first())
        .cloned()
}

/// Rows loaded so far (all pages) plus the resolved target (`txById`).
pub fn tx_by_id(app: &App) -> HashMap<String, Value> {
    let mut m = HashMap::new();
    let rows = app
        .provenance
        .sof
        .case
        .as_ref()
        .map(|c| c.pages.clone())
        .unwrap_or_default();
    for r in rows.iter().chain(selected_tx(app)) {
        for k in ["id", "transaction_id"] {
            let v = model::s(r, k);
            if !v.is_empty() {
                m.insert(v.to_owned(), r.clone());
            }
        }
    }
    m
}

pub fn tx_name(app: &App, id: &str) -> String {
    tx_by_id(app)
        .get(id)
        .map(model::tx_label)
        .unwrap_or_else(|| model::short_id(id))
}

pub fn source_name(app: &App, id: &str) -> String {
    sources(app)
        .iter()
        .find(|s| model::s(s, "id") == id)
        .map(|s| model::s(s, "label").to_owned())
        .unwrap_or_else(|| model::short_id(id))
}

// ---- Mount, poll and replies ------------------------------------------------------------------

fn direct_trace(app: &App) -> bool {
    case_route(app)
        .split(['?', '&'])
        .any(|p| p == "stage=trace")
        && !initial_target(app).is_empty()
}

fn mount(app: &mut App) {
    let key = draft_key(app).unwrap_or_default();
    let initial = initial_target(app);
    let case = if direct_trace(app) {
        let mut case = Case::new(&Draft::default(), &initial);
        case.entry = Stage::Trace;
        case
    } else {
        let d = app
            .provenance
            .sof
            .drafts
            .get(&key)
            .cloned()
            .unwrap_or_default();
        Case::new(&d, &initial)
    };
    app.provenance.sof.case = Some(case);
    app.provenance.sof.popup = None;
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(w) = app.provenance.sof.pending_save.take() {
        ask_save(w, tx);
        changed = true;
    }
    changed | sync(app)
}

/// Mounts the case for the route and starts its reads (no `Tx` needed: headless primes too).
fn sync(app: &mut App) -> bool {
    let mut changed = false;
    if app.route.path() != ROUTE {
        app.provenance.sof.deferred_sheet = None;
        if app.provenance.sof.mounted.take().is_some() {
            app.provenance.sof.case = None;
            app.provenance.sof.popup = None;
            changed = true;
        }
        return changed;
    }
    // The scope wrapper: health first (unscoped), then a case per (book, route target).
    if !app.provenance.sof.health_sent {
        app.provenance.sof.health_sent = true;
        app.send("ui.workspace.health", Value::Null, "provenance.sof.health");
        return true;
    }
    let Some(Ok(_)) = &app.provenance.sof.scope else {
        return changed;
    };
    let mount_key = format!("{}|{}", draft_key(app).unwrap_or_default(), case_route(app));
    if app.provenance.sof.mounted.as_deref() != Some(mount_key.as_str()) {
        app.provenance.sof.mounted = Some(mount_key);
        mount(app);
        changed = true;
    }
    changed | step(app)
}

/// Every frame on the route: persist the draft, start the reads the case needs, run the
/// auto-assembly effect.
fn step(app: &mut App) -> bool {
    if app.provenance.sof.generation != app.book_generation {
        app.provenance.sof.generation = app.book_generation;
        invalidate(app);
    }
    let Some(c) = app.provenance.sof.case.as_ref() else {
        return false;
    };
    let before = app.pending.len();
    let stage_now = stage(app);
    // A transaction shortcut must not overwrite the book's planned-sale draft.
    if !direct_trace(app)
        && let Some(k) = draft_key(app)
    {
        app.provenance.sof.drafts.insert(k, c.draft(stage_now));
    }
    let c = app.provenance.sof.case.as_ref().expect("case");
    let selected = c.selected_target();
    let show_adv = c.show_advanced || c.manual_source.is_some();
    let show_cov = c.show_coverage;
    let disclosure = matches!(stage_now, Stage::Disclose | Stage::Export);
    // Target switch: forms follow it; the assembled summary belongs to one target.
    if app
        .provenance
        .sof
        .case
        .as_ref()
        .is_some_and(|c| c.last_target != selected)
        && !selected.is_empty()
    {
        let c = app.provenance.sof.case.as_mut().expect("case");
        if !c.last_target.is_empty() {
            c.edition = Edition::Overview;
            c.summary_target_id = false;
            c.path_amounts = false;
            c.reveal_mode = "labels_only".into();
            c.reveal_overrides.clear();
            c.mask_recipient = true;
            c.reviewed_fingerprint = None;
        }
        c.close_origin(false);
        c.origin_drafts.clear();
        c.graph.clear();
        c.open.remove("trace-all");
        c.last_target = selected.clone();
        c.path_load = PathLoad::CheckJournals;
        c.questions = questions::Panel::default();
        c.statement = statement::Panel::default();
        c.assembled = None;
        c.source.to_transaction = selected.clone();
        c.manual.to_transaction = selected.clone();
    }
    // Check once per visit, including restored drafts and direct transaction shortcuts.
    // Switching between the graph and the PDF never starts another check.
    let c = app.provenance.sof.case.as_mut().expect("case");
    if stage_now == Stage::Target {
        c.path_load = PathLoad::CheckJournals;
    } else if c.path_load == PathLoad::CheckJournals {
        if app
            .pending
            .values()
            .any(|(tag, _, _)| *tag == "app.profiles")
        {
            return false;
        }
        c.path_load = PathLoad::Reading;
        c.held.outdated();
        app.provenance.sof.preview.invalidate();
        app.provenance.sof.diagram.invalidate();
        if scope_value(app).as_ref() == Some(&app.expected_scope()) {
            app.check_report_journals();
        }
    }
    if stage_now != Stage::Target && app.journals_updating() {
        if app.automatic_journals() {
            // Don't flash pre-rebuild findings or re-use their approval while
            // the new packet and disclosure-filtered diagram are loading.
            let sof = &mut app.provenance.sof;
            sof.preview.cache.clear();
            sof.diagram.cache.clear();
            if let Some(c) = &mut sof.case {
                c.path_load = PathLoad::Reading;
                c.reviewed_fingerprint = None;
                c.held.outdated();
            }
        }
        return app.pending.len() != before;
    }
    // Transaction pages: a new filter key restarts from the first page.
    let c = app.provenance.sof.case.as_ref().expect("case");
    let args = preview_args(c);
    let mut fl = c.filters.clone();
    // The local link editor also needs payments sent from these wallets.
    if stage_now == Stage::Trace && show_adv && fl.flow == "receipts" {
        fl.flow = "all".into();
    }
    fl.query = c.search.text.to_owned();
    let now_ms = (crate::format::now_secs() * 1000.0) as i64;
    let targs = model::target_query_args(&fl, now_ms, local_offset(now_ms / 1000));
    // The picker also supplies the report heading. Rebuilt journals can
    // turn an incoming row into a transfer without changing its ID or filters.
    let tkey = format!("{}:{targs}", app.book_generation);
    if c.pages_key != tkey && !c.pages_loading {
        let c = app.provenance.sof.case.as_mut().expect("case");
        c.pages_key = tkey;
        c.pages_receipts = fl.flow == "receipts";
        c.pages.clear();
        c.next_cursor = None;
        c.pages_error = false;
        c.pages_loading = true;
        if send(app, "ui.transactions.list", targs, "provenance.sof.txs") {
            sent_from(app, "txs");
        } else {
            app.provenance
                .sof
                .case
                .as_mut()
                .expect("case")
                .pages_loading = false;
        }
    }
    want(
        app,
        |s| &mut s.wallets,
        "ui.wallets.list",
        json!({}),
        "provenance.sof.wallets",
        true,
    );
    want(
        app,
        |s| &mut s.recipients,
        "ui.source_funds.recipients.list",
        json!({"include_inactive": true}),
        "provenance.sof.recipients",
        true,
    );
    want(
        app,
        |s| &mut s.preview,
        "ui.source_funds.review_context",
        args.clone(),
        "provenance.sof.preview",
        !selected.is_empty(),
    );
    let sof = &mut app.provenance.sof;
    if !sof.preview.fetching()
        && (sof.preview.error() || sof.preview.success())
        && let Some(c) = sof.case.as_mut()
        && c.edition.compact()
    {
        c.statement.validated(sof.preview.success());
    }
    let target_id = selected_tx_id(app);
    want(
        app,
        |s| &mut s.resolved,
        "ui.transactions.resolve",
        json!({"query": target_id}),
        "provenance.sof.resolve",
        !target_id.is_empty(),
    );
    // A proof asked for one deposit may go on with another.
    if app.provenance.sof.case.as_ref().is_some_and(|c| c.proof) {
        held::ask(app);
    }
    want(
        app,
        |s| &mut s.sources,
        "ui.source_funds.sources.list",
        json!({}),
        "provenance.sof.sources",
        show_adv,
    );
    want(
        app,
        |s| &mut s.evidence,
        "ui.source_funds.evidence.list",
        json!({}),
        "provenance.sof.evidence",
        show_adv,
    );
    want(
        app,
        |s| &mut s.coverage,
        "ui.source_funds.coverage",
        json!({}),
        "provenance.sof.coverage",
        show_cov,
    );
    want(
        app,
        |s| &mut s.diagram,
        "ui.source_funds.preview",
        args,
        "provenance.sof.diagram",
        disclosure && !target_id.is_empty(),
    );
    let bank_open = app
        .provenance
        .sof
        .case
        .as_ref()
        .is_some_and(|c| c.is_open("trace-tools") && c.bank.open);
    bank::want_reads(app, bank_open && stage_now == Stage::Trace);
    if stage_now == Stage::Trace
        && app
            .provenance
            .sof
            .case
            .as_ref()
            .is_some_and(|c| c.is_open("trace-tools"))
    {
        questions::load(app);
    }
    reconcile_link(app);
    if stage_now != Stage::Target && !app.journals_updating() {
        auto_assemble(app);
        // Keep one progress line through the first review and transaction
        // lookup. Later edits refresh in place so text fields keep focus.
        let sof = &mut app.provenance.sof;
        if !sof.preview.loading()
            && !sof.preview.fetching()
            && !sof.resolved.loading()
            && !sof.busy.contains("assemble")
            && let Some(c) = &mut sof.case
        {
            c.path_load = PathLoad::Ready;
        }
    }
    app.pending.len() != before
}

/// Keeps the link editor on the selected link (`reconcileLinkForm` on every change).
fn reconcile_link(app: &mut App) {
    let latest = selected_link(app);
    let read = context(app).is_some();
    let c = app.provenance.sof.case.as_mut().expect("case");
    let Some(latest) = latest else {
        // While the links are read again, a changed form still belongs to the one it was made
        // from.
        let changed = |i: &Value| !model::form_matches_link(&c.link.form(), i);
        if !read && c.inspected.as_ref().is_some_and(changed) {
            return;
        }
        c.inspected = None;
        return;
    };
    if let Some(i) = &c.inspected {
        let same = |k: &str| i[k] == latest[k];
        if same("id")
            && same("updated_at")
            && same("allocation_amount_msat")
            && same("from_allocation_amount_msat")
        {
            return;
        }
    }
    c.selected_link = model::s(&latest, "id").to_owned();
    let (form, inspected) =
        model::reconcile_link_form(&c.link.form(), c.inspected.as_ref(), &latest);
    if c.inspected.as_ref() != Some(&inspected) || c.link.form() != form {
        let attach = c.link.attachment_id.clone();
        c.link = LinkEdit::from(&form);
        if c.inspected
            .as_ref()
            .is_some_and(|i| i["id"] == inspected["id"])
        {
            c.link.attachment_id = attach;
        }
    }
    c.inspected = Some(inspected);
}

fn mutating(app: &App) -> bool {
    if app.provenance.sof.review_apply.is_some() {
        return true;
    }
    let b = &app.provenance.sof.busy;
    [
        "assemble",
        "suggest",
        "bulk",
        "review",
        "attach",
        "create_link",
        "create_source",
    ]
    .iter()
    .any(|k| b.contains(k))
}

fn has_drafts(c: &Case) -> bool {
    let d = model::Drafts {
        source_label: &c.source.label.text,
        source_amount: &c.source.amount.text,
        source_description: &c.source.description.text,
        source_attachment: &c.source.attachment_id,
        manual_from: &c.manual.from_transaction,
        manual_allocation: &c.manual.allocation.text,
        manual_from_allocation: &c.manual.from_allocation.text,
        manual_explanation: &c.manual.explanation.text,
        manual_attachment: &c.manual.attachment_id,
    };
    model::has_unsaved_drafts(&c.link.form(), c.inspected.as_ref(), &d)
}

/// Resume a partial trace after a book decision opens another hop. An attested gap
/// is a warning rather than a blocker and doesn't by itself trigger assembly.
fn auto_assemble(app: &mut App) {
    let Some(ctx) = context(app) else { return };
    let target = model::s(&ctx["target"], "transaction_id").to_owned();
    let key = model::auto_assemble_key(
        model::s(ctx, "profile_id"),
        &target,
        ctx["input_version"].as_i64(),
    );
    let c = app.provenance.sof.case.as_ref().expect("case");
    let busy = app.provenance.sof.preview.fetching() || mutating(app) || has_drafts(c);
    if !model::should_auto_assemble(
        &target,
        &ctx["report"],
        busy,
        &key,
        &app.provenance.sof.auto_assembled,
    ) {
        return;
    }
    app.provenance.sof.auto_assembled.insert(key);
    run_assembly(app, false);
}

pub fn on_reply(app: &mut App, tag: &str, r: &Reply) {
    let Some(sub) = tag.strip_prefix("provenance.sof.") else {
        return;
    };
    if sub.starts_with("statement.") {
        statement::reply(app, sub, r);
        return;
    }
    if sub.starts_with("questions.") {
        questions::reply(app, sub, r);
        return;
    }
    if sub == "signers" {
        held::reply(app, r);
        return;
    }
    if sub == "txs" && !from_this_case(app, "txs") {
        return;
    }
    let generation = app.book_generation;
    let sof = &mut app.provenance.sof;
    match sub {
        "health" => {
            sof.scope = Some(match &r.error {
                Some(e) => Err(e.clone()),
                None => {
                    let w = r.data["workspace"]["id"].as_str().unwrap_or("").to_owned();
                    let p = r.data["profile"]["id"].as_str().unwrap_or("").to_owned();
                    if w.is_empty() || p.is_empty() {
                        Err(String::new())
                    } else {
                        Ok((w, p))
                    }
                }
            });
        }
        "txs" => {
            if let Some(c) = sof.case.as_mut() {
                c.pages_loading = false;
                match &r.error {
                    Some(_) => c.pages_error = true,
                    None => {
                        c.pages.extend(model::transaction_rows(&r.data));
                        c.next_cursor = r.data["nextCursor"]
                            .as_str()
                            .map(str::to_owned)
                            .filter(|s| !s.is_empty());
                    }
                }
            }
        }
        "wallets" => landed(&mut sof.wallets, r, generation),
        "recipients" => landed(&mut sof.recipients, r, generation),
        "preview" => landed(&mut sof.preview, r, generation),
        "resolve" => landed(&mut sof.resolved, r, generation),
        "sources" => landed(&mut sof.sources, r, generation),
        "evidence" => landed(&mut sof.evidence, r, generation),
        "coverage" => landed(&mut sof.coverage, r, generation),
        "diagram" => landed(&mut sof.diagram, r, generation),
        "assemble" | "assemble.quiet" => {
            sof.busy.remove("assemble");
            on_assembled(app, r, sub == "assemble");
        }
        "review.reviewed" | "review.rejected" => {
            sof.busy.remove("review");
            on_reviewed(app, r, sub == "review.reviewed");
        }
        "attach" => {
            sof.busy.remove("attach");
            let ty = sof.attaching.pop_front().unwrap_or_default();
            invalidate(app);
            match &r.error {
                // The review stands; the evidence did not attach (e.g. deleted meanwhile).
                Some(e) => app.toast(
                    ToastTone::Warning,
                    &t("sourceFunds:toast.evidenceAttachFailed"),
                    Some(tr(
                        "sourceFunds:toast.evidenceAttachFailedBody",
                        &[("error", e)],
                    )),
                    Some("sof"),
                ),
                None => {
                    app.refresh_reads();
                    reviewed_toast(app, true, &ty)
                }
            }
        }
        "create_link" => {
            sof.busy.remove("create_link");
            invalidate(app);
            let mine = from_this_case(app, "create_link");
            if r.error.is_none() {
                app.refresh_reads();
            }
            match &r.error {
                Some(e) => app.toast(
                    ToastTone::Error,
                    &t("sourceFunds:header.title"),
                    Some(e.clone()),
                    Some("sof"),
                ),
                None => {
                    if mine && let Some(c) = app.provenance.sof.case.as_mut() {
                        c.manual.allocation = TextEdit::new("");
                        c.manual.from_allocation = TextEdit::new("");
                        c.manual.explanation = TextEdit::new("");
                        c.manual.attachment_id = NO_ATTACHMENT.into();
                    }
                    app.toast(
                        ToastTone::Success,
                        &t("sourceFunds:toast.manualLinkAdded"),
                        Some(t("sourceFunds:toast.manualLinkBody")),
                        Some("sof"),
                    );
                }
            }
        }
        "create_source" => on_source_created(app, r),
        "source_link" => {
            sof.busy.remove("create_link");
            let submitted = sof.submitted_source.take();
            invalidate(app);
            let mine = from_this_case(app, "source_link");
            // The source was created either way (a failed link leaves it standing).
            app.refresh_reads();
            match &r.error {
                Some(e) => app.toast(
                    ToastTone::Error,
                    &t("sourceFunds:header.title"),
                    Some(e.clone()),
                    Some("sof"),
                ),
                None => {
                    let gap = submitted.as_ref().is_some_and(|(_, gap)| *gap);
                    if mine
                        && let Some(c) = app.provenance.sof.case.as_mut()
                        && submitted.is_some_and(|(tx, _)| tx == c.source.to_transaction)
                    {
                        c.source.label = TextEdit::new("");
                        c.source.amount = TextEdit::new("");
                        c.source.description = TextEdit::new("");
                        c.source.attachment_id = NO_ATTACHMENT.into();
                        c.close_origin(false);
                    }
                    app.toast(
                        ToastTone::Success,
                        &t(if gap {
                            "sourceFunds:toast.gapMarked"
                        } else {
                            "sourceFunds:toast.sourceLinked"
                        }),
                        Some(t("sourceFunds:toast.sourcePathBody")),
                        Some("sof"),
                    );
                }
            }
        }
        "save" => on_saved(app, r),
        b if b.starts_with("bank.") => bank::on_reply(app, &b["bank.".len()..], r),
        "export" => on_exported(app, r),
        _ => {}
    }
}

/// A source-funds write refreshes every case read (`refreshDaemonQueries`).
pub fn invalidate(app: &mut App) {
    let s = &mut app.provenance.sof;
    for q in [
        &mut s.preview,
        &mut s.resolved,
        &mut s.diagram,
        &mut s.coverage,
        &mut s.sources,
        &mut s.evidence,
        &mut s.recipients,
        &mut s.wallets,
        &mut s.bank.suggest,
        &mut s.bank.lines,
    ] {
        q.invalidate();
    }
    if let Some(c) = s.case.as_mut() {
        c.held.outdated();
    }
}

// ---- Actions ----------------------------------------------------------------------------------

/// `runAssembly`: local assembly of the reviewed flow graph behind the target.
pub fn run_assembly(app: &mut App, notify: bool) {
    let Some(c) = app.provenance.sof.case.as_ref() else {
        return;
    };
    let target = c.selected_target();
    if target.is_empty() || mutating(app) {
        return;
    }
    if let Some(c) = app.provenance.sof.case.as_mut() {
        c.assembled = None;
    }
    if send(
        app,
        "ui.source_funds.assemble",
        json!({"target_transaction": target, "max_passes": 16, "attestation_wallets": true}),
        if notify {
            "provenance.sof.assemble"
        } else {
            "provenance.sof.assemble.quiet"
        },
    ) {
        app.provenance.sof.busy.insert("assemble");
        sent_from(app, "assemble");
    }
}

/// Not a gap in history: the observer never recorded which inputs were its own, and Kassiber
/// cannot read the wallet again by itself. The notification center keeps it until an assembly
/// connects them.
pub(crate) fn rescan_needed(app: &mut App, payments: usize, notify: bool) {
    let title = t("sourceFunds:toast.rescanNeeded");
    let body = tc("sourceFunds:toast.rescanNeededBody", payments, &[]);
    let at = app.clock;
    app.shell
        .note(&title, Some(body.clone()), ToastTone::Warning, at);
    if notify {
        app.toast(ToastTone::Warning, &title, Some(body), Some("sof"));
    }
}

fn on_assembled(app: &mut App, r: &Reply, notify: bool) {
    let mine = from_this_case(app, "assemble");
    // The reviewed flow graph changed: every book read follows. The quiet assembly a case runs
    // when it opens refreshes only when it reviewed something, so opening a case is no refresh.
    if r.error.is_some() || notify || r.data["auto_reviewed"].as_u64().unwrap_or(0) > 0 {
        app.refresh_reads();
    }
    // Another case (or none) is on screen now: its summary and form are not this one's.
    if !mine {
        invalidate(app);
        return;
    }
    if r.error.is_some() {
        invalidate(app);
        app.toast(
            ToastTone::Warning,
            &t("sourceFunds:toast.assemblyFailed"),
            Some(t("sourceFunds:toast.assemblyFailedBody")),
            Some("sof"),
        );
        return;
    }
    invalidate(app);
    let d = r.data.clone();
    let reviewed = d["auto_reviewed"].as_u64().unwrap_or(0) as usize;
    let manual = d["awaiting_manual_review"].as_u64().unwrap_or(0) as usize;
    let missing = model::arr(&d, "chain_attestation_missing").len();
    if let Some(c) = app.provenance.sof.case.as_mut() {
        c.assembled = Some(d.clone());
    }
    if missing > 0 && reviewed == 0 {
        let wallets = (d["chain_attestation_wallets"]
            .as_object()
            .into_iter()
            .flatten())
        .map(|(id, count)| (id.clone(), count.as_u64().unwrap_or(1) as usize))
        .collect();
        if !crate::wallets::upkeep::complete(app, wallets) {
            rescan_needed(app, missing, notify);
        } else if notify {
            app.toast(
                ToastTone::Info,
                &t("sourceFunds:toast.completing"),
                Some(t("sourceFunds:toast.completingBody")),
                Some("sof"),
            );
        }
        return;
    }
    if notify {
        let title = t(if reviewed > 0 {
            "sourceFunds:case.historyAssembled"
        } else {
            "sourceFunds:actionsBar.assembleResultEmpty"
        });
        let body = if reviewed > 0 {
            tc("sourceFunds:toast.assembledBody", reviewed, &[])
        } else {
            tr(
                "sourceFunds:toast.deterministicBody",
                &[
                    ("count", &reviewed.to_string()),
                    ("reviewed", &reviewed.to_string()),
                    ("skipped", &manual.to_string()),
                ],
            )
        };
        app.toast(
            if reviewed > 0 {
                ToastTone::Success
            } else {
                ToastTone::Info
            },
            &title,
            Some(body),
            Some("sof"),
        );
    }
}

/// `reviewSelectedLink`: accept or reject the inspected link with only the deliberate edits.
pub fn review_link(app: &mut App, accept: bool) {
    let Some(sel) = selected_link(app) else {
        return;
    };
    if app.provenance.sof.busy.contains("review") {
        return;
    }
    let Some(c) = app.provenance.sof.case.as_ref() else {
        return;
    };
    let base = c.inspected.clone().unwrap_or(sel);
    let payload = model::link_review_payload(
        &base,
        &c.link.form(),
        if accept { "reviewed" } else { "rejected" },
    );
    let asked = (
        c.selected_link.clone(),
        c.link.attachment_id.clone(),
        c.link.link_type.clone(),
    );
    if send(
        app,
        "ui.source_funds.links.review",
        payload,
        if accept {
            "provenance.sof.review.reviewed"
        } else {
            "provenance.sof.review.rejected"
        },
    ) {
        app.provenance.sof.busy.insert("review");
        app.provenance.sof.reviews.push_back(asked);
    }
}

fn on_reviewed(app: &mut App, r: &Reply, accepted: bool) {
    // What was submitted, whatever the page shows now (or if it was left).
    let (link_id, attach, link_type) = app.provenance.sof.reviews.pop_front().unwrap_or_default();
    if r.error.is_some() {
        // A stale inspection is not retryable as-is: reload it.
        let stale = r.error_detail["code"].as_str() == Some("source_funds_link_stale");
        if stale {
            invalidate(app);
        }
        app.toast(
            ToastTone::Warning,
            &t("sourceFunds:toast.linkReviewFailed"),
            Some(t(if stale {
                "sourceFunds:toast.linkReviewStaleBody"
            } else {
                "sourceFunds:toast.linkReviewFailedBody"
            })),
            Some("sof"),
        );
        return;
    }
    invalidate(app);
    app.refresh_reads();
    if accepted && !attach.is_empty() && attach != NO_ATTACHMENT && !link_id.is_empty() {
        if send(
            app,
            "ui.source_funds.links.attach",
            json!({"link": link_id, "attachment_id": attach}),
            "provenance.sof.attach",
        ) {
            app.provenance.sof.busy.insert("attach");
            app.provenance.sof.attaching.push_back(link_type);
        }
        return;
    }
    reviewed_toast(app, accepted, &link_type);
}

fn reviewed_toast(app: &mut App, accepted: bool, ty: &str) {
    let label = link_type_label(ty);
    app.toast(
        if accepted {
            ToastTone::Success
        } else {
            ToastTone::Info
        },
        &t(if accepted {
            "sourceFunds:toast.linkAccepted"
        } else {
            "sourceFunds:toast.linkRejected"
        }),
        Some(tr(
            if accepted {
                "sourceFunds:toast.linkReviewedBody"
            } else {
                "sourceFunds:toast.linkRejectedBody"
            },
            &[("type", &label)],
        )),
        Some("sof"),
    );
}

pub fn link_type_label(ty: &str) -> String {
    let k = format!("sourceFunds:linkType.{ty}");
    if crate::i18n::has(&k) {
        t(&k)
    } else {
        model::pretty(ty)
    }
}

/// `createManualLink`: a reviewed, explicit link between two transactions.
pub fn create_manual_link(app: &mut App) {
    let Some(c) = app.provenance.sof.case.as_ref() else {
        return;
    };
    let m = &c.manual;
    let mut a = json!({
        "from_transaction": m.from_transaction,
        "to_transaction": if m.to_transaction.is_empty() { c.selected_target() } else { m.to_transaction.clone() },
        "link_type": m.link_type,
        "state": "reviewed",
        "confidence": m.confidence,
        "method": "manual",
        "allocation_amount": m.allocation.text,
        "allocation_policy": "explicit",
        "explanation": m.explanation.text,
    });
    if !m.from_allocation.text.is_empty() {
        a["from_allocation_amount"] = json!(m.from_allocation.text);
    }
    if m.attachment_id != NO_ATTACHMENT {
        a["attachment_id"] = json!(m.attachment_id);
    }
    if send(
        app,
        "ui.source_funds.links.create",
        a,
        "provenance.sof.create_link",
    ) {
        app.provenance.sof.busy.insert("create_link");
        sent_from(app, "create_link");
    }
}

/// `createSourceLink`, step 1: the reviewed root source (or attested gap).
pub fn create_source_link(app: &mut App) {
    let Some(c) = app.provenance.sof.case.as_ref() else {
        return;
    };
    let s = &c.source;
    if mutating(app)
        || (c.manual_source.is_some()
            && (stage(app) != Stage::Trace
                || !current(app)
                || report(app).and_then(|r| s.matching_gap(r)).is_none()
                || !model::source_types(true).any(|ty| ty == s.source_type)))
    {
        return;
    }
    let submitted = (s.to_transaction.clone(), s.source_type == "missing_history");
    let mut a = json!({
        "source_type": s.source_type,
        "label": s.label_for_book(c.manual_source.is_some()),
        "asset": s.asset.text,
        "amount": s.amount.text,
        "description": s.description.text,
    });
    let mut link = json!({
        "to_transaction": if s.to_transaction.is_empty() { c.selected_target() } else { s.to_transaction.clone() },
        "link_type": s.link_type,
        "state": "reviewed",
        "confidence": if s.source_type == "missing_history" { "unknown" } else { "strong" },
        "method": "manual",
        "allocation_amount": s.amount.text,
        "allocation_policy": "explicit",
        "explanation": s.description.text,
    });
    if s.attachment_id != NO_ATTACHMENT
        && !(c.manual_source.is_some() && s.source_type == "missing_history")
    {
        a["attachment_id"] = json!(s.attachment_id);
        link["attachment_id"] = json!(s.attachment_id);
    }
    if send(
        app,
        "ui.source_funds.sources.create",
        a,
        "provenance.sof.create_source",
    ) {
        app.provenance.sof.source_links.push_back(link);
        app.provenance.sof.submitted_source = Some(submitted);
        app.provenance.sof.busy.insert("create_source");
        sent_from(app, "create_source");
    }
}

/// Step 2: link the new source to the transaction it funds.
fn on_source_created(app: &mut App, r: &Reply) {
    app.provenance.sof.busy.remove("create_source");
    let link = app.provenance.sof.source_links.pop_front();
    let origin = app
        .provenance
        .sof
        .sent_from
        .get_mut("create_source")
        .and_then(|q| q.pop_front())
        .flatten();
    if let Some(e) = &r.error {
        app.toast(
            ToastTone::Error,
            &t("sourceFunds:header.title"),
            Some(e.clone()),
            Some("sof"),
        );
        return;
    }
    let (Some(id), Some(mut a)) = (r.data["id"].as_str().map(str::to_owned), link) else {
        return;
    };
    a["from_source"] = json!(id);
    if send(
        app,
        "ui.source_funds.links.create",
        a,
        "provenance.sof.source_link",
    ) {
        app.provenance.sof.busy.insert("create_link");
        // The link step belongs to the case the source was created from.
        app.provenance
            .sof
            .sent_from
            .entry("source_link")
            .or_default()
            .push_back(origin);
    } else {
        // The source exists even though its link was not sent.
        app.refresh_reads();
    }
}

/// `prefillOriginForm`: document where funds came from (never defaults to attesting a gap).
pub fn prefill_origin(app: &mut App, gap: Option<&Value>) {
    let ids = tx_by_id(app);
    let Some(c) = app.provenance.sof.case.as_mut() else {
        return;
    };
    let amount_default = c.amount.text.to_owned();
    let s = &mut c.source;
    if s.source_type == "missing_history" {
        s.source_type = "fiat_purchase".into();
    }
    s.link_type = "manual_source".into();
    if let Some(g) = gap {
        let asset = model::s(g, "asset");
        if !asset.is_empty() {
            s.asset = TextEdit::new(asset);
        }
        let reff = model::s(g, "ref");
        if !reff.is_empty() && ids.contains_key(reff) {
            s.to_transaction = reff.to_owned();
        }
    }
    let amt = gap
        .map(|g| model::amount_input(&g["amount_msat"]))
        .unwrap_or_default();
    let next = if !amt.is_empty() {
        amt
    } else if !s.amount.text.is_empty() {
        s.amount.text.to_owned()
    } else {
        amount_default
    };
    s.amount = TextEdit::new(&next);
}

/// `prefillGapForm`: attest that the history is genuinely missing.
pub fn prefill_gap(app: &mut App, gap: Option<&Value>) {
    let ids = tx_by_id(app);
    let Some(c) = app.provenance.sof.case.as_mut() else {
        return;
    };
    let amount_default = c.amount.text.to_owned();
    let s = &mut c.source;
    s.source_type = "missing_history".into();
    s.link_type = "missing_history".into();
    if s.label.text.is_empty() {
        s.label = TextEdit::new(t("sourceFunds:gapDefaults.label"));
    }
    if let Some(g) = gap {
        let asset = model::s(g, "asset");
        if !asset.is_empty() {
            s.asset = TextEdit::new(asset);
        }
        let reff = model::s(g, "ref");
        if !reff.is_empty() && ids.contains_key(reff) {
            s.to_transaction = reff.to_owned();
        }
    }
    let amt = gap
        .map(|g| model::amount_input(&g["amount_msat"]))
        .unwrap_or_default();
    let next = if !amt.is_empty() {
        amt
    } else if !s.amount.text.is_empty() {
        s.amount.text.to_owned()
    } else {
        amount_default
    };
    s.amount = TextEdit::new(&next);
    if s.description.text.is_empty() {
        s.description = TextEdit::new(t("sourceFunds:gapDefaults.description"));
    }
}

/// `GateRow`'s action dispatch.
pub fn gap_action(app: &mut App, action: &str, finding: &Value) {
    let reff = model::s(finding, "ref").to_owned();
    let set_adv = |a: &mut App| {
        if let Some(c) = a.provenance.sof.case.as_mut() {
            c.open_editor();
        }
    };
    match action {
        "open_source_creator" | "document_gap" if model::origin_gap(finding) => {
            if let Some(c) = app.provenance.sof.case.as_mut()
                && c.manual_source.is_none()
            {
                c.edit_origin(finding);
                if action == "document_gap" {
                    c.source.select_type("missing_history");
                } else if c.source.source_type == "missing_history" {
                    c.source.select_type("");
                }
            }
        }
        "open_source_creator" => {
            prefill_origin(app, Some(finding));
            set_adv(app);
        }
        "attest_missing_history" => {
            prefill_gap(app, Some(finding));
            set_adv(app);
        }
        "open_link_review" => {
            if !reff.is_empty() && links(app).iter().any(|l| model::s(l, "id") == reff) {
                if let Some(c) = app.provenance.sof.case.as_mut() {
                    c.selected_link = reff.clone();
                }
            } else if !reff.is_empty() && tx_by_id(app).contains_key(&reff) {
                open_tx(app, &reff);
            }
            set_adv(app);
        }
        "open_review_queue" | "open_source" => set_adv(app),
        "open_transaction" if !reff.is_empty() && tx_by_id(app).contains_key(&reff) => {
            open_tx(app, &reff)
        }
        _ => {}
    }
}

/// `openTxDetailById`: the shared transaction detail panel.
pub fn open_tx(app: &mut App, id: &str) {
    if !id.is_empty() {
        crate::txdetail::open(app, id, "details");
    }
}

/// Use the shell's history for the report, graph and export. The case stays
/// mounted, including local edits. Returning via history still runs `stage`.
pub fn go_stage(app: &mut App, s: Stage) {
    app.provenance.sof.popup = None;
    if app.route.path() != ROUTE || app.provenance.sof.case.is_none() {
        return;
    }
    let base = case_route(app);
    let next = if s == Stage::Target && !initial_target(app).is_empty() {
        format!("{ROUTE}#target")
    } else {
        format!("{base}#{}", s.id())
    };
    let from = stage(app);
    if app.route.0 == next || from == s {
        return;
    }
    // A bare route can reopen on a different draft step after remount.
    // Record the actual view before putting it on the history stack.
    if !app.route.0.contains('#') {
        app.route.0 = format!("{base}#{}", from.id());
    }
    // Changing the transaction from its graph also leaves the report behind.
    // The next row selection will clear these forward entries.
    if s == Stage::Target
        && initial_target(app).is_empty()
        && let Some(distance) = app
            .back
            .iter()
            .rev()
            .take_while(|r| r.0.split_once('#').is_some_and(|(route, _)| route == ROUTE))
            .position(|r| r.0 == next)
    {
        for _ in 0..=distance {
            app.go_back();
        }
    } else if from != Stage::Target
        && s != Stage::Export
        && app.back.last().is_some_and(|r| r.0 == next)
    {
        app.go_back();
    } else {
        app.navigate(&next);
    }
}

/// Opening a report is independent of approval. A new row starts at its full amount.
pub(super) fn select_row(app: &mut App, id: &str) {
    if let Some(c) = app.provenance.sof.case.as_mut() {
        if c.selected_target() != id {
            c.target = TextEdit::new(id);
            c.amount = TextEdit::new("");
            c.open.remove("amount");
            c.reviewed_fingerprint = None;
        }
        go_stage(app, Stage::Disclose);
    }
}

/// Only an unmodified overview with no statement or references has a single
/// possible file. All other recipes keep the separate handover review.
fn simple_pdf(c: &Case, preview: &Value) -> bool {
    c.edition == Edition::Overview
        && c.purpose == "existing_transaction"
        && !c.summary_target_id
        && c.statement.recipe.is_null()
        && preview.is_object()
        && model::arr(preview, "txids").is_empty()
        && model::arr(preview, "attachments").is_empty()
        && statement::released_details(preview, true).is_empty()
}

pub(crate) fn selected_originals(app: &App) -> bool {
    app.provenance
        .sof
        .case
        .as_ref()
        .is_some_and(|c| c.statement.originals())
}

pub(crate) fn inline_pdf(app: &App) -> bool {
    app.provenance
        .sof
        .case
        .as_ref()
        .zip(report(app))
        .is_some_and(|(c, report)| simple_pdf(c, &report["disclosure_preview"]))
}

/// Bind the press to the exact preview the user saw, even if a refresh landed
/// between rendering the button and dispatching its event.
pub(crate) fn confirm_pdf(app: &mut App, shown: &str) {
    if stage(app) != Stage::Disclose
        || app
            .provenance
            .sof
            .case
            .as_ref()
            .is_some_and(|c| c.exporting.is_some())
        || !inline_pdf(app)
        || !preview_ready(app)
        || unsigned(app)
        || recipe_key(app) != shown
    {
        return;
    }
    let fp = fingerprint(app);
    if let Some(c) = app.provenance.sof.case.as_mut() {
        c.reviewed_fingerprint = fp;
    }
    export(app, false);
}

/// Open the report or explicitly confirm its current preview.
pub fn forward(app: &mut App) {
    match stage(app) {
        Stage::Target if !selected_tx_id(app).is_empty() => go_stage(app, Stage::Disclose),
        Stage::Trace => go_stage(app, Stage::Disclose),
        Stage::Disclose if preview_ready(app) => {
            // The explicit confirmation: bound to the fingerprint of the preview on screen.
            let fp = fingerprint(app);
            if let Some(c) = app.provenance.sof.case.as_mut() {
                c.reviewed_fingerprint = fp;
            }
            go_stage(app, Stage::Export);
        }
        _ => {}
    }
}

/// `investigate`: hands the exact recipe to the assistant (parked in its composer).
pub fn investigate(app: &mut App) {
    if !assistant_available(app) {
        return;
    }
    let Some(ctx) = context(app) else { return };
    let prompt = tr(
        "sourceFunds:case.assistantPrompt",
        &[
            ("target", model::s(&ctx["target"], "transaction_id")),
            ("recipe", &ctx["recipe"].to_string()),
        ],
    );
    crate::assistant::hand_off(app, &prompt);
}

pub fn assistant_available(app: &App) -> bool {
    app.prefs.ai_features
        && context(app).is_some()
        && !app.provenance.sof.preview.fetching()
        && !app.assistant.streaming
}

pub fn retry_preview(app: &mut App) {
    let s = &mut app.provenance.sof;
    let k = s.preview.current.clone();
    s.preview.errors.remove(&k);
    s.preview.stale.insert(k);
}

pub fn retry_diagram(app: &mut App) {
    let s = &mut app.provenance.sof;
    let k = s.diagram.current.clone();
    s.diagram.errors.remove(&k);
    s.diagram.stale.insert(k);
}

pub fn load_more(app: &mut App) {
    let Some(c) = app.provenance.sof.case.as_ref() else {
        return;
    };
    let Some(cursor) = c.next_cursor.clone() else {
        return;
    };
    if c.pages_loading {
        return;
    }
    let mut fl = c.filters.clone();
    fl.query = c.search.text.to_owned();
    let now_ms = (crate::format::now_secs() * 1000.0) as i64;
    let mut a = model::target_query_args(&fl, now_ms, local_offset(now_ms / 1000));
    a["cursor"] = json!(cursor);
    app.provenance
        .sof
        .case
        .as_mut()
        .expect("case")
        .pages_loading = true;
    if send(app, "ui.transactions.list", a, "provenance.sof.txs") {
        sent_from(app, "txs");
    } else {
        app.provenance
            .sof
            .case
            .as_mut()
            .expect("case")
            .pages_loading = false;
    }
}

// ---- Export -----------------------------------------------------------------------------------

/// `handleExport`: save the reviewed case (bound to the inspected fingerprint), then render
/// the PDF or bundle from that frozen snapshot.
pub fn export(app: &mut App, bundle: bool) {
    if !can_export(app)
        || !bundle && unsigned(app)
        || app
            .provenance
            .sof
            .case
            .as_ref()
            .is_some_and(|c| c.edition.compact() && bundle != c.statement.originals())
    {
        return;
    }
    if app
        .provenance
        .sof
        .case
        .as_ref()
        .is_some_and(|c| c.exporting.is_some())
    {
        return;
    }
    let recipe = recipe_key(app);
    let Some(c) = app.provenance.sof.case.as_ref() else {
        return;
    };
    let mut args = preview_args(c);
    args["expected_review_fingerprint"] = json!(fingerprint(app));
    let provable = provable(app, c, bundle);
    let deposit = selected_tx_id(app);
    let Some(c) = app.provenance.sof.case.as_mut() else {
        return;
    };
    let proof = (std::mem::take(&mut c.proof) && provable).then(|| {
        let mut args = json!({"proof": true});
        c.held.sign(&deposit, &mut args);
        args
    });
    c.export_failure = None;
    c.completed = None;
    c.exporting = Some((bundle, recipe.clone(), None));
    if send(
        app,
        "ui.source_funds.cases.save",
        args,
        "provenance.sof.save",
    ) {
        app.provenance.sof.saves.push_back((bundle, recipe, proof));
    } else if let Some(c) = app.provenance.sof.case.as_mut() {
        c.exporting = None;
    }
}

/// Ends the mounted case's running export if it is the one for `recipe`.
fn end_export(app: &mut App, recipe: &str) -> bool {
    match app.provenance.sof.case.as_mut() {
        Some(c) if c.exporting.as_ref().is_some_and(|e| e.1 == recipe) => {
            c.exporting = None;
            true
        }
        _ => false,
    }
}

/// Records that write `kind` was just sent from the case on screen.
fn sent_from(app: &mut App, kind: &'static str) {
    let m = app.provenance.sof.mounted.clone();
    app.provenance
        .sof
        .sent_from
        .entry(kind)
        .or_default()
        .push_back(m);
}

/// Whether the oldest write `kind` in flight was sent from the case on screen (and drains it).
fn from_this_case(app: &mut App, kind: &'static str) -> bool {
    let asked = app
        .provenance
        .sof
        .sent_from
        .get_mut(kind)
        .and_then(|q| q.pop_front());
    asked.is_some_and(|m| m.is_some() && m == app.provenance.sof.mounted)
}

/// Whether the export started for `recipe` still belongs to the case on screen.
fn still_current(app: &App, recipe: &str) -> bool {
    app.route.path() == ROUTE && recipe_key(app) == recipe
}

fn on_saved(app: &mut App, r: &Reply) {
    // The export this save was for, whatever case is mounted now.
    let Some((bundle, recipe, proof)) = app.provenance.sof.saves.pop_front() else {
        return;
    };
    if r.error.is_some() {
        if end_export(app, &recipe)
            && let Some(c) = app.provenance.sof.case.as_mut()
        {
            c.export_failure = Some(recipe);
        }
        invalidate(app);
        return;
    }
    let case = r.data["case"].clone();
    let id = case["id"].as_str().map(str::to_owned);
    if !still_current(app, &recipe) || !can_export(app) || id.is_none() {
        end_export(app, &recipe);
        return;
    }
    let kind = if bundle {
        "ui.source_funds.export_bundle"
    } else {
        "ui.source_funds.export_pdf"
    };
    if let Some(c) = app.provenance.sof.case.as_mut() {
        c.exporting = Some((bundle, recipe.clone(), Some(case.clone())));
    }
    let mut args = proof.unwrap_or_else(|| json!({}));
    args["case"] = json!(id);
    if send(app, kind, args, "provenance.sof.export") {
        app.provenance.sof.exports.push_back((bundle, recipe, case));
    } else {
        end_export(app, &recipe);
    }
}

fn on_exported(app: &mut App, r: &Reply) {
    // The case this render was for, as saved; not whichever case is mounted now.
    let Some((bundle, recipe, case)) = app.provenance.sof.exports.pop_front() else {
        return;
    };
    let mounted = end_export(app, &recipe);
    if let Some(e) = &r.error {
        if mounted && let Some(c) = app.provenance.sof.case.as_mut() {
            c.export_failure = Some(recipe);
        }
        app.toast(
            ToastTone::Error,
            &t("sourceFunds:case.exportError"),
            Some(e.clone()),
            Some("sof-export"),
        );
        return;
    }
    if !still_current(app, &recipe) {
        return;
    }
    if mounted && !bundle {
        crate::reports::report::print::exported(app, "provenance.sof.export", r);
    }
    let filename = r.data["filename"].as_str().unwrap_or("").to_owned();
    let path = r.data["file"].as_str().unwrap_or("").to_owned();
    let actions = if crate::reports::report::managed(app, Path::new(&path)).is_ok() {
        crate::toastopen::for_path(&path, true)
    } else {
        Vec::new()
    };
    let pdf = if !bundle {
        crate::reports::report::print::Receipt::funds(app, &path)
    } else {
        None
    };
    if let Some(c) = app.provenance.sof.case.as_mut() {
        c.completed = Some(Completed {
            pdf,
            path: path.clone(),
            recipe,
            case,
            filename: filename.clone(),
            bundle,
            actions,
        });
    }
    if !path.is_empty() {
        let w = Written {
            bundle,
            path,
            filename,
        };
        if !bundle {
            finish(app, &w, Ok(None));
        } else {
            app.provenance.sof.pending_save = Some(w);
        }
    }
}

/// The completed export of the recipe on screen.
pub fn completed(app: &App) -> Option<&Completed> {
    let rk = recipe_key(app);
    app.provenance
        .sof
        .case
        .as_ref()
        .and_then(|c| c.completed.as_ref())
        .filter(|c| c.recipe == rk)
}

pub fn export_error(app: &App) -> bool {
    let rk = recipe_key(app);
    app.provenance
        .sof
        .case
        .as_ref()
        .and_then(|c| c.export_failure.as_ref())
        .is_some_and(|f| *f == rk)
}

/// The Save As for a written export: a native Save dialog named after the managed file.
fn ask_save(w: Written, tx: &mut Tx) {
    let source = PathBuf::from(&w.path);
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_owned();
    let options = FileDialogOptions {
        title: t("reports:files.saveDialogTitle"),
        file_name: Some(name),
        ..Default::default()
    };
    let options = if w.bundle {
        options.filter("ZIP", &["zip"])
    } else {
        options.filter("PDF", &["pdf"])
    };
    tx.save_file(options, move |a: &mut App, result, _tx| {
        let answer = match result {
            Ok(Some(dest)) => save_copy(a, &source, &dest, w.bundle).map(Some),
            Ok(None) => Ok(None),
            Err(e) => Err(e.to_string()),
        };
        finish(a, &w, answer);
    });
}

/// The export's outcome once the Save As answered (`Ok(None)`: cancelled, the managed file stays).
pub fn finish(app: &mut App, w: &Written, answer: Result<Option<String>, String>) {
    match answer {
        Err(e) => app.toast(
            ToastTone::Error,
            &t("chrome:notifications.feedback.reportSaveFailed"),
            Some(e),
            Some("sof-export"),
        ),
        Ok(saved) => {
            let file = saved
                .as_deref()
                .map(basename)
                .unwrap_or_else(|| w.filename.clone());
            let title = t(if saved.is_some() {
                "chrome:notifications.result.fileSaved.title"
            } else {
                "sourceFunds:case.savedInBook"
            });
            let at = app.clock;
            app.shell
                .note(&title, Some(file.clone()), ToastTone::Info, at);
            // `toastopen`: Open / Show in Finder for the copy (or the managed file).
            let (path, managed) = match &saved {
                Some(dest) => (dest.as_str(), false),
                None => (w.path.as_str(), true),
            };
            // Reuse the receipt's managed-file checks and action targets.
            let actions = if managed && let Some(c) = completed(app).filter(|c| c.path == path) {
                c.actions.clone()
            } else {
                crate::toastopen::for_path(path, managed)
            };
            app.toast_with(
                ToastTone::Success,
                &title,
                Some(match crate::toastopen::share_note(&actions, path, true) {
                    Some(note) => format!("{file}\n{note}"),
                    None => file,
                }),
                Some("sof-export"),
                actions,
            );
        }
    }
}

fn basename(p: &str) -> String {
    p.rsplit(['/', '\\'])
        .find(|s| !s.is_empty())
        .unwrap_or(p)
        .to_owned()
}

fn state_root(app: &App) -> Option<PathBuf> {
    let data = app.data_root()?;
    Some(
        if data.file_name().and_then(|n| n.to_str()) == Some("data") {
            data.parent().map(Path::to_path_buf).unwrap_or(data)
        } else {
            data
        },
    )
}

/// `validated_report_export_target` + `save_exported_file_as`: the source must sit directly in
/// the book's `exports/reports` folder; the copy lands outside it with a `.pdf` / `.zip` name.
fn save_copy(app: &mut App, source: &Path, dest: &Path, bundle: bool) -> Result<String, String> {
    let root = state_root(app).ok_or("Managed report export folder could not be found.")?;
    let managed = std::fs::canonicalize(root.join("exports").join("reports"))
        .map_err(|e| format!("Managed report export folder could not be found: {e}"))?;
    let source = std::fs::canonicalize(source)
        .map_err(|e| format!("Report export file could not be found: {e}"))?;
    if source.parent() != Some(managed.as_path()) || !source.is_file() {
        return Err("Only exports from the active Kassiber project can be opened or saved.".into());
    }
    let parent = dest
        .parent()
        .ok_or("Report export destination must include a parent folder.")?;
    let parent = std::fs::canonicalize(parent)
        .map_err(|e| format!("Could not inspect report export destination folder: {e}"))?;
    if parent.starts_with(&managed) {
        return Err("Choose a destination outside Kassiber's managed exports folder.".into());
    }
    let ext = dest
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    if ext.as_deref() != Some(if bundle { "zip" } else { "pdf" }) {
        return Err(format!(
            "Report export destination must use .{}.",
            if bundle { "zip" } else { "pdf" }
        ));
    }
    std::fs::copy(&source, dest).map_err(|e| format!("Could not save report export: {e}"))?;
    crate::verify_qr::carry(app, &source, dest);
    Ok(dest.to_string_lossy().into_owned())
}

// ---- Keys -------------------------------------------------------------------------------------

pub fn on_key(app: &mut App, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if app.route.path() != ROUTE {
        return false;
    }
    if matches!(ev.key, rune::Key::Escape) && app.provenance.sof.popup.is_some() {
        app.provenance.sof.popup = None;
        return true;
    }
    false
}

/// The local UTC offset (seconds) at `secs`, as the webview's `Date` applies it.
pub fn local_offset(secs: i64) -> i64 {
    crate::localtime::offset_secs(secs)
}

// ---- Headless ---------------------------------------------------------------------------------

/// Pumps the daemon until the case's reads have landed (up to 20 s).
pub fn prime(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut quiet = 0;
    loop {
        let _ = sync(app);
        app.pump();
        let busy = app.journals_updating()
            || app
                .pending
                .values()
                .any(|(tag, _, _)| tag.starts_with("provenance.sof."));
        quiet = if busy { 0 } else { quiet + 1 };
        if quiet > 3 || std::time::Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(test)]
mod source_link_tests {
    use super::*;

    #[test]
    fn book_refresh_reloads_the_rows_used_for_the_payment_heading() {
        let mut app = crate::app::tests::quiet_app();
        app.navigate(ROUTE);
        mount(&mut app);
        step(&mut app);
        let c = app.provenance.sof.case.as_mut().unwrap();
        c.pages_loading = false;
        c.pages.push(json!({"id":"target","flow":"incoming"}));
        c.next_cursor = Some("old".into());
        app.sent.clear();
        step(&mut app);
        assert_eq!(app.provenance.sof.case.as_ref().unwrap().pages.len(), 1);
        app.book_generation += 1;
        step(&mut app);
        step(&mut app);
        let c = app.provenance.sof.case.as_ref().unwrap();
        assert!(c.pages.is_empty() && c.next_cursor.is_none());
        assert_eq!(
            app.sent
                .iter()
                .filter(|(k, _)| k == "ui.transactions.list")
                .count(),
            1
        );
    }

    #[test]
    fn opening_a_payment_checks_journals_before_assembly_or_export() {
        use crate::app::tests::{answer, inject, quiet_app};
        let mut app = quiet_app();
        let kind = "ui.profiles.snapshot";
        let id = inject(&mut app, kind, "app.profiles");
        answer(
            &mut app,
            &id,
            kind,
            json!({"activeWorkspaceId":"w", "activeProfileId":"p"}),
        );
        app.pump();
        app.onboarding.identity = Some(Default::default());
        app.provenance.sof.scope = Some(Ok(("w".into(), "p".into())));
        app.navigate(ROUTE);
        mount(&mut app);
        step(&mut app);
        assert!(!app.journals_updating());
        app.sent.clear();
        select_row(&mut app, "target");
        step(&mut app);
        go_stage(&mut app, Stage::Trace);
        step(&mut app);
        assert!(app.journals_updating());
        assert!(!preview_ready(&app) && !can_export(&app));
        assert_eq!(app.sent, [("ui.workspace.health".into(), Value::Null)]);
    }

    #[test]
    fn document_gap_only_opens_a_draft_and_never_submits_it() {
        let mut app = crate::app::tests::quiet_app();
        app.provenance.sof.case = Some(Case::new(&Draft::default(), "destination"));
        let finding = json!({"code":"missing_history","ref":"incoming","asset":"BTC",
            "amount_msat":"125000001","severity":"blocker",
            "message":"The path stops at a transaction without a reviewed root source or missing-history attestation."});
        let sent = app.sent.len();
        gap_action(&mut app, "document_gap", &finding);
        let c = app.provenance.sof.case.as_mut().unwrap();
        assert_eq!(c.source.source_type, "missing_history");
        assert_eq!(c.source.link_type, "missing_history");
        assert_eq!(c.source.to_transaction, "incoming");
        assert_eq!(c.source.amount.text, "0.00125000001");
        c.close_origin(true);
        gap_action(&mut app, "open_source_creator", &finding);
        let c = app.provenance.sof.case.as_ref().unwrap();
        assert!(c.source.source_type.is_empty());
        assert_eq!(c.source.link_type, "manual_source");
        assert_eq!(app.sent.len(), sent);
    }

    #[test]
    fn guided_origin_offers_a_gap_without_an_uncategorized_root() {
        assert!(model::source_types(false).any(|ty| ty == "unknown"));
        assert!(!model::source_types(true).any(|ty| ty == "unknown"));
        assert!(model::source_types(true).any(|ty| ty == "missing_history"));
    }

    #[test]
    fn origin_drafts_follow_the_exact_gap_even_outside_the_picker_page() {
        let mut c = Case::new(&Draft::default(), "destination");
        c.source.label = TextEdit::new("other draft");
        let mut finding = json!({"code":"missing_history","ref":"incoming","asset":"BTC",
            "amount_msat":"125000001","severity":"blocker",
            "message":"The path stops at a transaction without a reviewed root source or missing-history attestation."});
        assert!(model::origin_gap(&finding));
        c.edit_origin(&finding);
        assert_eq!(c.source.to_transaction, "incoming");
        assert!(c.source.source_type.is_empty());
        assert_eq!(c.source.amount.text, "0.00125000001");
        c.source.label = TextEdit::new("draft");
        let mut r = json!({"explain_gates":{"blockers":[finding]}});
        assert!(c.source.matching_gap(&r).is_some());
        r["explain_gates"]["blockers"][0]["amount_msat"] = json!("125000000");
        assert!(c.source.matching_gap(&r).is_none());
        r["explain_gates"]["blockers"][0]["code"] = json!("missing_pricing");
        assert!(!model::only_history_gaps(&r));
        c.close_origin(true);
        assert_eq!(c.source.label.text, "other draft");
        finding["ref"] = json!("next");
        c.edit_origin(&finding);
        assert!(c.source.label.text.is_empty());
        c.close_origin(true);
        finding["ref"] = json!("incoming");
        c.edit_origin(&finding);
        assert_eq!(c.source.label.text, "draft");
        c.source.source_type = "missing_history".into();
        assert_ne!(c.source.label_for_book(true), "draft");
    }

    #[test]
    fn opening_a_finding_reveals_its_editor_without_granting_disclosure() {
        let mut app = crate::app::tests::quiet_app();
        app.provenance.sof.case = Some(Case::new(&Draft::default(), "target"));
        let before = recipe_key(&app);
        gap_action(&mut app, "open_link_review", &json!({}));
        let case = app.provenance.sof.case.as_ref().unwrap();
        assert!(case.is_open("trace-tools") && case.show_advanced);
        assert!(case.reviewed_fingerprint.is_none());
        assert_eq!(before, recipe_key(&app));
    }

    #[test]
    fn history_preserves_the_case_without_granting_export() {
        let mut app = crate::app::tests::quiet_app();
        app.onboarding.identity = Some(Default::default());
        app.navigate(ROUTE);
        mount(&mut app);
        select_row(&mut app, "first");
        let c = app.provenance.sof.case.as_mut().unwrap();
        c.amount = TextEdit::new("0,25");
        c.summary_target_id = true;
        go_stage(&mut app, Stage::Trace);
        assert_eq!(stage(&app), Stage::Trace);
        app.go_back();
        assert_eq!(stage(&app), Stage::Disclose);
        app.go_back();
        assert_eq!(stage(&app), Stage::Target);
        app.go_forward();
        assert_eq!(stage(&app), Stage::Disclose);
        app.go_forward();
        assert_eq!(stage(&app), Stage::Trace);
        let c = app.provenance.sof.case.as_ref().unwrap();
        assert!(c.summary_target_id);
        assert_eq!(c.amount.text, "0,25");
        app.navigate(&format!("{ROUTE}#export"));
        assert_eq!(stage(&app), Stage::Disclose);
        assert!(!can_export(&app));
        app.go_back();
        go_stage(&mut app, Stage::Target);
        assert_eq!(stage(&app), Stage::Target);
        select_row(&mut app, "second");
        assert!(app.forward.is_empty());
        app.go_back();
        assert_eq!(stage(&app), Stage::Target);
        assert!(app.back.last().is_none_or(|r| r.path() != ROUTE));
    }

    #[test]
    fn shortcut_keeps_its_target_across_views_and_returns_to_a_clean_picker() {
        let mut app = crate::app::tests::quiet_app();
        app.onboarding.identity = Some(Default::default());
        trace_target(&mut app, "one#two");
        mount(&mut app);
        assert_eq!(stage(&app), Stage::Trace);
        go_stage(&mut app, Stage::Disclose);
        assert_eq!(initial_target(&app), "one#two");
        assert!(direct_trace(&app));
        assert_eq!(stage(&app), Stage::Disclose);
        app.go_back();
        assert_eq!(stage(&app), Stage::Trace);
        go_stage(&mut app, Stage::Target);
        mount(&mut app);
        assert!(initial_target(&app).is_empty());
        assert!(!direct_trace(&app));
        assert_eq!(stage(&app), Stage::Target);
    }

    #[test]
    fn choosing_a_row_opens_the_report_without_approving_another_target() {
        let mut app = crate::app::tests::quiet_app();
        app.onboarding.identity = Some(Default::default());
        app.navigate(ROUTE);
        let mut c = Case::new(&Draft::default(), "old");
        c.amount = TextEdit::new("0,25");
        c.reviewed_fingerprint = Some("old-review".into());
        app.provenance.sof.case = Some(c);
        select_row(&mut app, "old");
        assert_eq!(stage(&app), Stage::Disclose);
        assert_eq!(
            preview_args(app.provenance.sof.case.as_ref().unwrap())["target_amount"],
            "0.25"
        );
        select_row(&mut app, "new");
        let c = app.provenance.sof.case.as_ref().unwrap();
        assert_eq!(c.selected_target(), "new");
        assert!(c.amount.text.is_empty());
        assert!(c.reviewed_fingerprint.is_none());
        assert!(!can_export(&app));
    }

    #[test]
    fn a_single_press_only_confirms_the_unmodified_overview_on_screen() {
        let mut app = crate::app::tests::quiet_app();
        let mut c = Case::new(&Draft::default(), "target");
        c.entry = Stage::Disclose;
        assert!(!simple_pdf(&c, &Value::Null));
        assert!(!simple_pdf(&c, &json!({"txids":["id"]})));
        assert!(!simple_pdf(&c, &json!({"attachments":[{}]})));
        assert!(!simple_pdf(
            &c,
            &json!({"statement":{"sale":{"eur":"1000"}}})
        ));
        c.summary_target_id = true;
        assert!(!simple_pdf(&c, &json!({})));
        c.change_edition(Edition::PaymentPath);
        assert!(!simple_pdf(&c, &json!({})));
        c.change_edition(Edition::Overview);
        let key = preview_args(&c).to_string();
        let sof = &mut app.provenance.sof;
        sof.case = Some(c);
        sof.preview.current = key.clone();
        sof.preview.cache.insert(key.clone(), json!({
            "review_fingerprint":"fresh",
            "report":{"report_options":{"omit_sections":["identifying_details"]},"target":{"external_id":"ab"},
                "explain_gates":{"exportable":true}, "disclosure_preview":{"txids":[],"attachments":[]}}
        }));
        sof.diagram.current = key.clone();
        sof.diagram.cache.insert(key.clone(), json!({}));
        let case = app.provenance.sof.case.as_ref().unwrap();
        assert!(provable(&app, case, false));
        let shown = recipe_key(&app);
        app.provenance.sof.case.as_mut().unwrap().proof = true;
        confirm_pdf(&mut app, "older preview");
        assert!(!can_export(&app));
        app.provenance.sof.diagram.stale.insert(key);
        confirm_pdf(&mut app, &shown);
        assert!(app.provenance.sof.saves.is_empty());
        app.provenance.sof.diagram.stale.clear();
        app.provenance.sof.case.as_mut().unwrap().completed = Some(Completed {
            recipe: shown.clone(),
            case: json!({}),
            filename: "previous.pdf".into(),
            pdf: None,
            path: String::new(),
            bundle: false,
            actions: vec![],
        });
        assert!(completed(&app).is_some());
        // A signature the user asked for is missing. Only the save waits for it, and only while
        // the option is on screen.
        let case = app.provenance.sof.case.as_mut().unwrap();
        case.held = held::missing_signature();
        assert!(preview_ready(&app) && unsigned(&app));
        confirm_pdf(&mut app, &shown);
        assert!(app.provenance.sof.saves.is_empty());
        app.provenance.sof.case.as_mut().unwrap().proof = false;
        assert!(!unsigned(&app));
        // Nor does one that was asked for about another deposit.
        let case = app.provenance.sof.case.as_mut().unwrap();
        (case.proof, case.held) = (true, held::missing_signature().about("another"));
        assert!(!unsigned(&app));
        let case = app.provenance.sof.case.as_mut().unwrap();
        (case.proof, case.held) = (true, held::Held::default());
        confirm_pdf(&mut app, &shown);
        assert!(completed(&app).is_none());
        assert!(can_export(&app));
        assert_eq!(
            app.provenance.sof.saves.front(),
            Some(&(false, shown, Some(json!({"proof": true}))))
        );
        assert!(!app.provenance.sof.case.as_ref().unwrap().proof);
        // Only the PDF carries a proof, and a compact report with originals has none.
        let mut case = app.provenance.sof.case.take().unwrap();
        assert!(provable(&app, &case, false) && !provable(&app, &case, true));
        let recipe = std::mem::replace(
            &mut case.statement.recipe,
            json!({"documents": [{"release": "original"}]}),
        );
        assert!(!provable(&app, &case, false));
        case.statement.recipe = recipe;
        app.provenance.sof.case = Some(case);
        app.provenance.sof.case.as_mut().unwrap().amount = TextEdit::new("0.1");
        assert!(!can_export(&app));
    }

    /// "Applies to" changed while the source is being created: its link still goes to the
    /// transaction that was submitted.
    #[test]
    fn a_source_link_uses_the_submitted_form() {
        let mut app = crate::app::tests::quiet_app();
        let mut case = Case::new(&Draft::default(), "tx-a");
        case.source.to_transaction = "tx-a".into();
        case.source.amount = TextEdit::new("0.5");
        app.provenance.sof.case = Some(case);
        create_source_link(&mut app);
        let c = app.provenance.sof.case.as_mut().unwrap();
        c.source.to_transaction = "tx-b".into();
        c.source.amount = TextEdit::new("0.9");
        let link = app
            .provenance
            .sof
            .source_links
            .front()
            .expect("snapshot")
            .clone();
        assert_eq!(link["to_transaction"], "tx-a");
        assert_eq!(link["allocation_amount"], "0.5");
        let reply = Reply {
            kind: "ui.source_funds.sources.create".into(),
            data: json!({ "id": "src-1" }),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        on_source_created(&mut app, &reply);
        assert!(app.provenance.sof.source_links.is_empty());
        assert!(app.provenance.sof.busy.contains("create_link"));
    }

    /// Case A's export saving, then case B opened and its export started: A's save answer must
    /// not render A's case under B's export (nor end B's).
    #[test]
    fn an_earlier_cases_save_answer_does_not_export_under_another_case() {
        let mut app = crate::app::tests::quiet_app();
        app.provenance
            .sof
            .saves
            .push_back((false, "recipe-a".into(), None));
        let mut b = Case::new(&Draft::default(), "tx-b");
        b.exporting = Some((false, "recipe-b".into(), None));
        app.provenance.sof.case = Some(b);
        let saved_a = Reply {
            kind: "ui.source_funds.cases.save".into(),
            data: json!({"case": {"id": "case-a"}}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        on_saved(&mut app, &saved_a);
        assert!(app.provenance.sof.saves.is_empty());
        assert!(
            app.provenance.sof.exports.is_empty(),
            "A's case is not rendered"
        );
        let running = app.provenance.sof.case.as_ref().unwrap().exporting.clone();
        assert_eq!(running.map(|e| e.1), Some("recipe-b".to_owned()));
    }

    /// Accepting a link, then leaving the page (or picking other evidence) before the answer:
    /// the answer attaches the evidence that was submitted, to the link that was reviewed, and
    /// does not need the page.
    #[test]
    fn a_review_answer_after_leaving_uses_what_was_submitted() {
        let mut app = crate::app::tests::quiet_app();
        let mut case = Case::new(&Draft::default(), "tx-a");
        case.selected_link = "link-1".into();
        case.link.attachment_id = "att-1".into();
        case.link.link_type = "purchase".into();
        app.provenance.sof.case = Some(case);
        app.provenance
            .sof
            .reviews
            .push_back(("link-1".into(), "att-1".into(), "purchase".into()));
        // The page is left; then the answer comes.
        app.provenance.sof.case = None;
        let ok = Reply {
            kind: "ui.source_funds.links.review".into(),
            data: json!({}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        on_reviewed(&mut app, &ok, true);
        assert!(app.provenance.sof.reviews.is_empty());
        let attaches = app
            .pending
            .values()
            .filter(|(tag, _, _)| *tag == "provenance.sof.attach")
            .count();
        assert_eq!(attaches, 1, "the attach is sent once");
        assert!(
            app.pending
                .values()
                .any(|(tag, _, _)| *tag == "provenance.sof.attach")
        );
        assert_eq!(app.provenance.sof.attaching.front().unwrap(), "purchase");
    }
}

#[cfg(test)]
mod generation_tests {
    use super::*;

    /// A read asked before a book refresh (an exclusion elsewhere) is not cached as current:
    /// its key stays stale so the investigation reads it again.
    #[test]
    fn a_pre_refresh_answer_is_not_cached() {
        let mut q = Query {
            inflight: Some("k".into()),
            inflight_generation: 1,
            current: "k".into(),
            ..Query::default()
        };
        let r = Reply {
            kind: "ui.source_funds.preview".into(),
            data: json!({"ready": true}),
            error: None,
            error_detail: Value::Null,
            elapsed: Default::default(),
        };
        landed(&mut q, &r, 2);
        assert!(q.data().is_none());
        assert!(q.stale.contains("k"));
        assert!(q.inflight.is_none());
    }

    /// A book refresh marks the cached reads stale (shown, but read again).
    #[test]
    fn a_book_refresh_marks_the_reads_stale() {
        let mut app = crate::app::tests::quiet_app();
        app.provenance.sof.preview.current = "k".into();
        app.provenance
            .sof
            .preview
            .cache
            .insert("k".into(), json!({}));
        app.book_generation += 1;
        step(&mut app);
        assert!(app.provenance.sof.preview.stale.contains("k"));
        assert_eq!(app.provenance.sof.generation, app.book_generation);
    }
}
