//! What the next question shares, built from typed state so the context cards the composer
//! shows and the `screen_context` the turn sends are one value.
//!
//! Every question shares the page it is asked on, shown as the page card beside the attached
//! files; removing it leaves the page (and the chart selection on it) out of the next question.
//! Once a question of this chat shared the page, later ones show it as a one-line pill instead
//! of the card (`page_known`): the same page, sent the same way, removed and restored the same.
//! Beyond the page, in order: the item (the pinned one, or else the transaction open in the
//! detail panel, or else the custody gap under review on the Transfers page) and the
//! Transactions chart selection as bounded filters; each has a removable card. Card labels name
//! things in plain words and stay on this device; only the typed entity, the route's capability
//! packs and bounded filters travel, and nothing travels before the user sends. Only a pinned
//! item's review packet is read for the model (`Focus::read`).

use serde_json::{Map, Value, json};

use super::{
    Focus, Kind,
    chat::{Book, Parked},
    gap_focus, screen, transaction_focus,
};
use crate::app::App;
use crate::transactions::model::ChartSel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// "Ask about this" pinned it; removing it unpins.
    Pinned,
    /// Open in the detail panel, or the gap under review; removing it keeps it out until another
    /// item opens.
    Open,
    /// The Transactions chart selection; removing it keeps it out until the selection changes.
    Chart,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chip {
    pub part: Part,
    pub label: String,
}

/// One turn's shared context: the chips, the `screen_context` they describe, and the item
/// (with the book it was captured in) whose review packet the daemon reads.
pub struct Shared {
    pub chips: Vec<Chip>,
    pub screen: Value,
    pub item: Option<Focus>,
}

#[derive(Clone, Debug)]
pub struct Selection {
    item: Option<(Part, Focus)>,
    chart: Option<ChartSel>,
    hidden: Option<(Kind, String)>,
}

fn current_item(app: &App) -> Option<(Part, Focus)> {
    match app.assistant.focus.clone() {
        Some(f) => Some((Part::Pinned, f)),
        None => open_item(app).map(|f| (Part::Open, f)),
    }
}

/// Keep the components separate so Edit can still remove a pin or restore
/// the original page after navigation.
pub fn capture(app: &App, book: Book) -> Parked {
    Parked {
        context: screen::current(app),
        book,
        page_off: app.assistant.page_off,
        selection: Some(Selection {
            item: current_item(app),
            chart: chart(app).cloned(),
            hidden: app.assistant.hidden_open.clone(),
        }),
    }
}

pub fn snapshot(p: &Parked) -> Shared {
    let selection = p.selection.as_ref();
    compose(
        p.context.clone(),
        selection.and_then(|s| s.item.clone()),
        selection.and_then(|s| s.chart.as_ref()),
        selection.and_then(|s| s.hidden.as_ref()),
        !p.page_off,
    )
}

/// The cards and transmitted context use the same frozen selection during an edit.
pub fn build(app: &App) -> Shared {
    if let Some(p) = &app.assistant.parked {
        return snapshot(p);
    }
    compose(
        screen::current(app),
        current_item(app),
        chart(app),
        app.assistant.hidden_open.as_ref(),
        !app.assistant.page_off,
    )
}

/// The page card: the page's title and whether the next question shares it. While a page's
/// request waits for a model, the page it was asked on (which it shares).
pub fn page_chip(app: &App) -> Option<(&'static str, bool)> {
    if let Some(p) = &app.assistant.parked {
        let route = p.context["route"].as_str();
        return Some((
            crate::shell::page_title(route.unwrap_or("/overview")),
            !p.page_off,
        ));
    }
    let page = screen::current(app);
    let route = page["route"].as_str().unwrap_or("/overview");
    Some((crate::shell::page_title(route), !app.assistant.page_off))
}

/// This chat already shared the open page with a question (`Ui::page_shared`): the composer
/// draws it as a one-line pill, not the card. A page's request waiting for a model shows its
/// own page as the card, whatever the chat shared before.
pub fn page_known(app: &App) -> bool {
    if app.assistant.parked.is_some() {
        return false;
    }
    let page = screen::current(app);
    let shared = app.assistant.page_shared.as_deref();
    shared.is_some() && shared == page["route"].as_str()
}

/// The page card's remove or restore press: leave the page out of the next question, or share it
/// again. A waiting request keeps the page it was asked on through both: removed, the draft
/// shares no page; restored, it shares that page again, not the one open now.
pub fn toggle_page(app: &mut App) {
    if let Some(p) = app.assistant.parked.as_mut() {
        p.page_off = !p.page_off;
        return;
    }
    app.assistant.page_off = !app.assistant.page_off;
}

/// The id of the transaction open in the detail panel, once its record is read.
pub fn open_id(app: &App) -> Option<&str> {
    app.detail
        .open
        .as_ref()
        .and_then(|o| o.id())
        .filter(|id| !id.is_empty())
}

/// The open item: the transaction open in the detail panel, else the custody gap under review.
pub fn open_entity(app: &App) -> Option<(Kind, String)> {
    open_id(app)
        .map(|id| (Kind::Transaction, id.to_owned()))
        .or_else(|| crate::custody::gaps::open_gap(app).map(|(id, _)| (Kind::CustodyGap, id)))
}

/// The open item, unless the user removed it; its book is the open book now (none while the
/// book's ids are unknown).
fn open_item(app: &App) -> Option<Focus> {
    use crate::txdetail::draft::opt_s;
    let open = open_entity(app)?;
    if app.assistant.hidden_open.as_ref() == Some(&open) {
        return None;
    }
    let book = super::chat::book_now(app)?;
    let mut item = match open.0 {
        Kind::Transaction => {
            let r = app.detail.open.as_ref()?.record.as_ref()?;
            let held = opt_s(r, "quarantineReason").is_some();
            transaction_focus(&open.1, opt_s(r, "date").as_deref(), held, book)
        }
        Kind::CustodyGap => {
            let (id, started) = crate::custody::gaps::open_gap(app)?;
            gap_focus(&id, started.as_deref(), book)
        }
    }?;
    item.read = false;
    Some(item)
}

/// The chart selection on the Transactions page, unless the user removed it.
fn chart(app: &App) -> Option<&ChartSel> {
    if app.shell.settings_open || app.route.path() != "/transactions" {
        return None;
    }
    let c = app.txs.filters.chart.as_ref()?;
    (app.assistant.hidden_chart.as_ref() != Some(c)).then_some(c)
}

/// The chart selection as filters: the flows shown, the segment and the bucket's period key
/// (`2024`, `2024-Q1`, `2024-03`), never its localized label.
fn chart_filters(c: &ChartSel) -> Vec<(&'static str, Value)> {
    let mut f = vec![(
        "chart_flows",
        json!(if c.external { "external" } else { "all" }),
    )];
    if let Some(s) = c.segment {
        f.push(("chart_segment", json!(s.param())));
    }
    if let Some(k) = c
        .bucket_key
        .as_deref()
        .filter(|k| k.len() <= 16 && screen::safe_entity_id(Some(k)).as_deref() == Some(*k))
    {
        f.push(("chart_bucket", json!(k)));
    }
    f
}

/// The page's context with the item's entity and capability packs and the chart's filters
/// added, and the chips that name each part. `hidden`: an item the user removed from the tray;
/// a page whose own address names it (`/source-of-funds?tx=`, `/review?tx=`,
/// `/transfers?…&gap=`) does not send it either. A transaction the page names that is still
/// shared is said on the page card.
fn compose(
    mut screen: Value,
    item: Option<(Part, Focus)>,
    chart: Option<&ChartSel>,
    hidden: Option<&(Kind, String)>,
    page: bool,
) -> Shared {
    let mut chips = Vec::new();
    let chart = chart.filter(|_| page);
    let item = item.filter(|(_, f)| {
        f.context["entity_type"].is_string() && f.context["entity_id"].is_string()
    });
    if item.is_none()
        && hidden.is_some_and(|(k, id)| {
            screen["entity_type"] == k.entity_type() && screen["entity_id"] == id.as_str()
        })
        && let Some(m) = screen.as_object_mut()
    {
        m.remove("entity_type");
        m.remove("entity_id");
    }
    if let Some((part, f)) = &item {
        screen["entity_type"] = f.context["entity_type"].clone();
        screen["entity_id"] = f.context["entity_id"].clone();
        let mut caps = screen["capabilities"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for c in f.context["capabilities"].as_array().into_iter().flatten() {
            if !caps.contains(c) {
                caps.push(c.clone());
            }
        }
        screen["capabilities"] = Value::Array(caps);
        chips.push(Chip {
            part: *part,
            label: f.label(),
        });
    }
    if let Some(c) = chart.filter(|_| screen["route"] == "/transactions") {
        let mut f: Map<String, Value> = screen["filters"].as_object().cloned().unwrap_or_default();
        f.extend(chart_filters(c).into_iter().map(|(k, v)| (k.to_owned(), v)));
        screen["filters"] = Value::Object(f);
        chips.push(Chip {
            part: Part::Chart,
            label: c.label(),
        });
    }
    if !page {
        // Only the item's typed entity and its own capability packs: no route, filters or counts.
        screen = match &item {
            Some((_, f)) => {
                let mut m = Map::new();
                m.insert("entity_type".into(), f.context["entity_type"].clone());
                m.insert("entity_id".into(), f.context["entity_id"].clone());
                if f.context["capabilities"].is_array() {
                    m.insert("capabilities".into(), f.context["capabilities"].clone());
                }
                Value::Object(m)
            }
            None => Value::Null,
        };
    }
    Shared {
        chips,
        screen,
        item: item.map(|(_, f)| f),
    }
}

/// The chip's remove button: unpin, or keep the open item or chart selection out.
pub fn remove(app: &mut App, part: Part) {
    if let Some(p) = &mut app.assistant.parked {
        if let Some(s) = &mut p.selection {
            match part {
                Part::Chart => s.chart = None,
                Part::Pinned | Part::Open => s.hidden = s.item.take().map(|(_, f)| (f.kind, f.id)),
            }
        }
        return;
    }
    match part {
        Part::Pinned => {
            // The same item open would otherwise take its place at once: one removal stops
            // sharing it.
            let pinned = app.assistant.focus.take().map(|f| (f.kind, f.id));
            if pinned.is_some() && pinned == open_entity(app) {
                app.assistant.hidden_open = pinned;
            }
        }
        Part::Open => app.assistant.hidden_open = open_entity(app),
        Part::Chart => app.assistant.hidden_chart = app.txs.filters.chart.clone(),
    }
}

/// Forget a removal once what it removed is gone: another item opened, the selection changed.
/// True when anything changed.
pub fn poll(app: &mut App) -> bool {
    let mut changed = false;
    if app.assistant.hidden_open.is_some() && app.assistant.hidden_open != open_entity(app) {
        app.assistant.hidden_open = None;
        changed = true;
    }
    if app.assistant.hidden_chart.is_some()
        && app.assistant.hidden_chart.as_ref() != app.txs.filters.chart.as_ref()
    {
        app.assistant.hidden_chart = None;
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transactions::model::Segment;

    fn book() -> super::super::chat::Book {
        ("w".to_owned(), "p".to_owned())
    }

    fn pin(id: &str, held: bool) -> Focus {
        transaction_focus(id, Some("2025-03-05 10:00"), held, book()).expect("safe id")
    }

    /// The open book's ids, as the profiles snapshot reports them.
    fn open_book(app: &mut App, profile: &str) {
        app.reads.insert(
            "ui.profiles.snapshot".into(),
            crate::app::Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeWorkspaceId": "w", "activeProfileId": profile}),
                error: None,
                error_detail: Value::Null,
                elapsed: std::time::Duration::ZERO,
            },
        );
    }

    /// The gap `id` under review on the Transfers page; `read`: its review packet named it.
    fn review_gap(app: &mut App, id: &str, read: bool) {
        app.prefs.developer_tools = true;
        app.route = crate::app::Route(format!("/transfers?section=advanced&tab=gaps&gap={id}"));
        let mut d = crate::custody::gaps::Detail::new(id);
        if read {
            d.ctx = Some(Ok(
                json!({"gaps": [{"gap_id": id, "started_at": "2024-01-01T00:00:00Z"}]}),
            ));
        }
        app.custody.gaps.detail = Some(d);
    }

    fn sel() -> ChartSel {
        ChartSel {
            bucket_key: Some("2025-Q1".into()),
            bucket_label: "Q1 2025".into(),
            segment: Some(Segment::Outgoing),
            external: true,
        }
    }

    /// The tray names exactly what the context carries beyond the page: an item chip iff the
    /// entity is the item's (and it is read), and a chart chip iff chart filters travel.
    fn assert_tray_is_json(s: &Shared) {
        let parts: Vec<Part> = s.chips.iter().map(|c| c.part).collect();
        let has_item = parts.contains(&Part::Pinned) || parts.contains(&Part::Open);
        assert_eq!(has_item, s.item.is_some());
        if let Some(f) = &s.item {
            assert_eq!(s.screen["entity_id"], f.context["entity_id"]);
        }
        let chart = s.screen["filters"]["chart_flows"].is_string();
        assert_eq!(parts.contains(&Part::Chart), chart);
        if s.screen["route"].is_null() {
            assert!(!parts.contains(&Part::Chart), "no chart without its page");
        }
        for c in &s.chips {
            assert!(!c.label.contains("tx-"), "no raw id in a chip: {}", c.label);
            assert!(!c.label.contains("cg_"), "no raw id in a chip: {}", c.label);
        }
    }

    #[test]
    fn the_page_alone() {
        let s = compose(
            screen::context_for("/reports", "year=2024"),
            None,
            None,
            None,
            true,
        );
        assert_tray_is_json(&s);
        assert!(s.chips.is_empty(), "the page alone shows no tray");
        assert_eq!(
            s.screen,
            json!({"route": "/reports", "capabilities": ["reports"], "filters": {"year": 2024}})
        );
    }

    #[test]
    fn an_open_transaction_on_another_page() {
        let s = compose(
            screen::context_for("/reports", ""),
            Some((Part::Open, pin("tx-1", false))),
            None,
            None,
            true,
        );
        assert_tray_is_json(&s);
        assert_eq!(s.chips[0].part, Part::Open);
        assert!(s.chips[0].label.contains("2025-03-05"));
        assert_eq!(
            s.screen,
            json!({"route": "/reports", "capabilities": ["reports", "transactions"], "entity_type": "transaction", "entity_id": "tx-1"})
        );
    }

    #[test]
    fn a_pinned_held_transaction_with_the_chart_selection() {
        let s = compose(
            screen::context_for("/transactions", "tab=pricing"),
            Some((Part::Pinned, pin("tx-2", true))),
            Some(&sel()),
            None,
            true,
        );
        assert_tray_is_json(&s);
        let parts: Vec<Part> = s.chips.iter().map(|c| c.part).collect();
        assert_eq!(parts, vec![Part::Pinned, Part::Chart]);
        assert_eq!(
            s.screen,
            json!({
                "route": "/transactions",
                "capabilities": ["transactions", "review"],
                "entity_type": "transaction",
                "entity_id": "tx-2",
                "filters": {
                    "tab": "pricing",
                    "chart_flows": "external",
                    "chart_segment": "outgoing",
                    "chart_bucket": "2025-Q1",
                },
            })
        );
    }

    #[test]
    fn the_chart_only_travels_on_transactions() {
        let mut c = sel();
        c.bucket_key = Some("2025 / Q1".into());
        c.segment = None;
        let s = compose(
            screen::context_for("/transactions", ""),
            None,
            Some(&c),
            None,
            true,
        );
        assert_tray_is_json(&s);
        assert_eq!(s.screen["filters"], json!({"chart_flows": "external"}));
        let s = compose(
            screen::context_for("/reports", ""),
            None,
            Some(&c),
            None,
            true,
        );
        assert_tray_is_json(&s);
        assert!(s.chips.is_empty());
    }

    /// The page card removed: no route, filters or chart selection travel; a pinned item keeps
    /// only its typed entity and capability packs, and with no item there is no context at all.
    #[test]
    fn an_unchecked_page_leaves_the_page_out() {
        let s = compose(
            screen::context_for("/transactions", "tab=pricing"),
            Some((Part::Pinned, pin("tx-2", true))),
            Some(&sel()),
            None,
            false,
        );
        assert_tray_is_json(&s);
        let parts: Vec<Part> = s.chips.iter().map(|c| c.part).collect();
        assert_eq!(parts, vec![Part::Pinned]);
        assert_eq!(
            s.screen,
            json!({"entity_type": "transaction", "entity_id": "tx-2", "capabilities": ["review"]})
        );
        let s = compose(
            screen::context_for("/source-of-funds", "tx=tx-5"),
            None,
            Some(&sel()),
            None,
            false,
        );
        assert!(s.chips.is_empty());
        assert_eq!(s.screen, Value::Null);
    }

    /// The page card leaves out one question's page: the submitted question queues without it,
    /// and the card is shared again for the next one.
    #[test]
    fn the_page_chip_applies_to_the_next_question() {
        let mut app = crate::app::tests::quiet_app();
        open_book(&mut app, "p");
        app.prefs.ai_features = true;
        app.route = crate::app::Route("/reports".into());
        app.assistant.selection = Some(("stub".into(), "stub-model".into()));
        app.assistant.streaming = true;
        assert_eq!(page_chip(&app).map(|(_, on)| on), Some(true));
        toggle_page(&mut app);
        assert_eq!(page_chip(&app).map(|(_, on)| on), Some(false));
        assert_eq!(build(&app).screen, Value::Null);
        assert!(super::super::chat::send_prompt(
            &mut app,
            "How am I doing?",
            None
        ));
        assert_eq!(app.assistant.queued.len(), 1);
        assert_eq!(
            snapshot(&app.assistant.queued[0].parked).screen,
            Value::Null
        );
        assert_eq!(page_chip(&app).map(|(_, on)| on), Some(true));
        assert_eq!(build(&app).screen["route"], "/reports");
        assert!(super::super::chat::send_prompt(&mut app, "And now?", None));
        assert_eq!(
            snapshot(&app.assistant.queued[1].parked).screen["route"],
            "/reports"
        );
    }

    /// The page is a card while it is news to the chat and a pill once a question shared it:
    /// the first question, another page, a page's own request and a fresh chat show the card.
    /// Either way the question sends the page.
    #[test]
    fn the_page_is_a_card_when_new_and_a_pill_after() {
        use super::super::chat::{remove_queued, send_prompt, tests::ready_app};
        let mut app = ready_app();
        assert!(!page_known(&app));
        assert!(send_prompt(&mut app, "How am I doing?", None));
        assert!(page_known(&app));
        toggle_page(&mut app);
        assert_eq!(page_chip(&app).map(|(_, on)| on), Some(false));
        assert!(page_known(&app));
        assert!(send_prompt(&mut app, "Without it", None));
        assert_eq!(
            snapshot(&app.assistant.queued[0].parked).screen,
            Value::Null
        );
        assert!(page_known(&app));
        app.route = crate::app::Route("/journals".into());
        assert!(send_prompt(&mut app, "And here?", None));
        let id = app.assistant.queued[1].id.clone();
        assert!(!page_known(&app));
        remove_queued(&mut app, &id);
        assert!(!page_known(&app));
        app.route = crate::app::Route("/reports".into());
        assert!(page_known(&app));
        // A page's own request shows its page as the card, whatever the chat shared.
        app.assistant.parked = Some(Parked::page(screen::context_for("/reports", ""), book()));
        assert!(!page_known(&app));
        app.assistant.parked = None;
        // A fresh conversation forgets it.
        super::super::chat::clear_chat(&mut app);
        assert!(!page_known(&app));
    }

    #[test]
    fn editing_preserves_the_original_selection_and_omissions() {
        use super::super::chat::{edit_queued, send_prompt, submit, tests::ready_app};
        let mut app = ready_app();
        app.route = crate::app::Route("/transactions".into());
        app.assistant.focus = Some(pin("original", false));
        app.txs.filters.chart = Some(sel());
        app.assistant.streaming = true;
        toggle_page(&mut app);
        assert!(send_prompt(&mut app, "Check", None));
        let id = app.assistant.queued[0].id.clone();
        app.route = crate::app::Route("/reports".into());
        app.assistant.focus = Some(pin("other", false));
        edit_queued(&mut app, &id);
        assert!(build(&app).screen.get("route").is_none());
        assert_eq!(build(&app).screen["entity_id"], "original");
        toggle_page(&mut app);
        assert_eq!(build(&app).screen["filters"]["chart_bucket"], "2025-Q1");
        remove(&mut app, Part::Pinned);
        remove(&mut app, Part::Chart);
        submit(&mut app);
        let sent = snapshot(&app.assistant.queued[0].parked);
        assert_eq!(sent.screen["route"], "/transactions");
        assert!(sent.screen.get("entity_id").is_none() && sent.chips.is_empty());
    }

    /// A page's request that waited for a model shows its page as a card, and removing the card
    /// sends the draft without it.
    #[test]
    fn a_waiting_request_shows_and_drops_its_page() {
        let mut app = crate::app::tests::quiet_app();
        open_book(&mut app, "p");
        app.prefs.ai_features = true;
        app.route = crate::app::Route("/reports".into());
        let handoff = super::super::chat::Parked::page(
            screen::context_for("/journals", ""),
            super::super::chat::book_now(&app).expect("book"),
        );
        assert!(super::super::chat::send_prompt(
            &mut app,
            "Why?",
            Some(handoff)
        ));
        assert!(app.assistant.parked.is_some(), "waits for a model");
        assert_eq!(
            page_chip(&app),
            Some((crate::shell::page_title("/journals"), true))
        );
        app.assistant.selection = Some(("stub".into(), "stub-model".into()));
        app.assistant.streaming = true;
        toggle_page(&mut app);
        assert_eq!(
            page_chip(&app),
            Some((crate::shell::page_title("/journals"), false))
        );
        assert!(super::super::chat::send_prompt(&mut app, "Why?", None));
        assert_eq!(
            snapshot(&app.assistant.queued[0].parked).screen,
            Value::Null
        );
    }

    /// A page's request waiting for a model, then a transaction pinned, then the page card
    /// removed: the question shares nothing (as its cards show), never the pinned
    /// transaction, and it stays a page request (`handoff`), so a book switch does not hand its
    /// text to another book's draft.
    #[test]
    fn a_waiting_request_without_its_page_shares_nothing() {
        let ask = |streaming: bool| {
            let mut app = crate::app::tests::quiet_app();
            open_book(&mut app, "p");
            app.prefs.ai_features = true;
            app.route = crate::app::Route("/reports".into());
            let handoff = super::super::chat::Parked::page(
                screen::context_for("/journals", ""),
                super::super::chat::book_now(&app).expect("book"),
            );
            assert!(super::super::chat::send_prompt(
                &mut app,
                "Why?",
                Some(handoff)
            ));
            app.assistant.focus = Some(pin("tx-1", false));
            toggle_page(&mut app);
            assert!(build(&app).chips.is_empty());
            assert_eq!(build(&app).screen, Value::Null);
            // A model is chosen in this book.
            let stub = crate::assistant::model::Provider::parse_list(&json!({"providers": [
                {"name": "stub", "base_url": "http://localhost:9/v1", "kind": "local"}]}));
            let row = crate::assistant::model::RowId::of(&stub[0]);
            app.assistant.providers = crate::app::Load::Ready(stub);
            crate::assistant::choose(&mut app, row, "stub-model".into());
            app.assistant.selection_settled = true;
            app.assistant.streaming = streaming;
            assert!(super::super::chat::send_prompt(&mut app, "Why?", None));
            app
        };
        let app = ask(true);
        let q = &app.assistant.queued[0];
        assert_eq!(
            (snapshot(&q.parked).screen, q.parked.handoff()),
            (Value::Null, true)
        );
        assert!(snapshot(&q.parked).item.is_none());
        let app = ask(false);
        let sent: Vec<&Value> = app
            .sent
            .iter()
            .filter(|(k, _)| k == "ai.chat")
            .map(|(_, a)| a)
            .collect();
        assert_eq!(sent.len(), 1, "{:?}", app.sent);
        assert_eq!(sent[0]["screen_context"], Value::Null);
        assert!(sent[0].get("read_pinned_entity").is_none());
    }

    /// A finished answer leaves nothing in flight, so the route progress line goes: it showed
    /// a count once that the answer's terminal could leave at one with nothing pending, and the
    /// line's looping slide then kept sweeping (and the window drawing) on an idle screen. An
    /// ordinary read alongside keeps it on until that read is answered, in either order.
    #[test]
    fn a_finished_answer_leaves_the_progress_line_off() {
        // None: the answer alone; Some(true): a read answered before the answer's terminal;
        // Some(false): a read answered after it.
        for read_first in [None, Some(true), Some(false)] {
            let mut app = crate::app::tests::quiet_app();
            open_book(&mut app, "p");
            app.prefs.ai_features = true;
            app.route = crate::app::Route("/overview".into());
            let stub = crate::assistant::model::Provider::parse_list(&json!({"providers": [
                {"name": "stub", "base_url": "http://localhost:9/v1", "kind": "local"}]}));
            let row = crate::assistant::model::RowId::of(&stub[0]);
            app.assistant.providers = crate::app::Load::Ready(stub);
            crate::assistant::choose(&mut app, row, "stub-model".into());
            app.assistant.selection_settled = true;
            let read = read_first
                .map(|_| crate::app::tests::inject(&mut app, "ui.review.badges", "app.badges"));
            if let (Some(true), Some(id)) = (read_first, &read) {
                crate::app::tests::answer(&mut app, id, "ui.review.badges", json!({}));
            }
            // The unit app has no daemon: the answer ends at once with the transport's error,
            // the same terminal path a finished answer takes.
            assert!(super::super::chat::send_prompt(&mut app, "Why?", None));
            assert!(
                app.sent.iter().any(|(k, _)| k == "ai.chat"),
                "{:?}",
                app.sent
            );
            if let (Some(false), Some(id)) = (read_first, &read) {
                crate::app::tests::answer(&mut app, id, "ui.review.badges", json!({}));
            }
            assert_eq!(app.foreground_busy(), read.is_some(), "{read_first:?}");
            for _ in 0..4 {
                app.pump();
            }
            assert!(app.pending.is_empty(), "{read_first:?}: {:?}", app.pending);
            assert!(!app.assistant.streaming, "{read_first:?}");
            assert!(!app.foreground_busy(), "{read_first:?}");
        }
    }

    /// An answer streaming on its own does not hold the line; a read beside it does.
    #[test]
    fn a_streaming_answer_alone_does_not_hold_the_progress_line() {
        let mut app = crate::app::tests::quiet_app();
        crate::app::tests::inject(&mut app, "ai.chat", "assistant.chat");
        assert!(!app.foreground_busy());
        let id = crate::app::tests::inject(&mut app, "ui.review.badges", "app.badges");
        assert!(app.foreground_busy());
        crate::app::tests::answer(&mut app, &id, "ui.review.badges", json!({}));
        app.pump();
        assert!(!app.foreground_busy());
    }

    /// After a book switch the remembered model may be another book's until this book's rows
    /// are read and checked: a list that failed to load leaves the chat waiting (and says
    /// so), and so does one not yet checked. A refetch that fails keeps the rows it had.
    #[test]
    fn a_failed_provider_list_keeps_the_chat_from_sending() {
        let mut app = crate::app::tests::quiet_app();
        open_book(&mut app, "p");
        app.prefs.ai_features = true;
        app.route = crate::app::Route("/reports".into());
        app.assistant.selection = Some(("codex".into(), "gpt-6.2-sol".into()));
        app.assistant.draft = rune::TextEdit::new("Hi");
        let failed = crate::app::Reply {
            kind: "ai.providers.list".into(),
            data: Value::Null,
            error: Some("unavailable".into()),
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        };
        app.assistant.providers = crate::app::Load::Loading;
        crate::assistant::on_reply(&mut app, "assistant.providers", &failed);
        assert!(app.assistant.providers_failed());
        assert!(!super::super::chat::ready(&app));
        assert!(!super::super::chat::can_submit(&app));
        assert_eq!(
            super::super::chat::send_blocked_reason(&app),
            Some(crate::i18n::t("assistant:composer.providerSettingsFailed"))
        );
        // A question asked anyway waits in the queue; nothing reaches a provider.
        assert!(super::super::chat::send_prompt(&mut app, "Hi", None));
        super::super::chat::poll(&mut app);
        assert!(
            app.sent.iter().all(|(k, _)| k != "ai.chat"),
            "{:?}",
            app.sent
        );
        assert_eq!(app.assistant.queued.len(), 1);
        // Read but not yet checked against the rows: still waiting.
        app.assistant.providers = crate::app::Load::Ready(vec![]);
        assert!(!super::super::chat::ready(&app));
        app.assistant.selection_settled = true;
        assert!(super::super::chat::ready(&app));
        // A later refetch that fails keeps this book's rows.
        crate::assistant::on_reply(&mut app, "assistant.providers", &failed);
        assert!(matches!(
            app.assistant.providers,
            crate::app::Load::Ready(_)
        ));
    }

    /// Removing a waiting request's page card and restoring it shares the page it was asked
    /// on, not the page open now.
    #[test]
    fn a_waiting_request_s_page_comes_back_as_it_was_captured() {
        let mut app = crate::app::tests::quiet_app();
        open_book(&mut app, "p");
        app.prefs.ai_features = true;
        app.route = crate::app::Route("/reports".into());
        let handoff = super::super::chat::Parked::page(
            screen::context_for("/journals", ""),
            super::super::chat::book_now(&app).expect("book"),
        );
        assert!(super::super::chat::send_prompt(
            &mut app,
            "Why?",
            Some(handoff)
        ));
        toggle_page(&mut app);
        toggle_page(&mut app);
        assert_eq!(
            page_chip(&app),
            Some((crate::shell::page_title("/journals"), true))
        );
        assert_eq!(build(&app).screen["route"], "/journals");
        app.assistant.selection = Some(("stub".into(), "stub-model".into()));
        app.assistant.streaming = true;
        assert!(super::super::chat::send_prompt(&mut app, "Why?", None));
        assert_eq!(
            snapshot(&app.assistant.queued[0].parked).screen["route"],
            "/journals"
        );
    }

    /// An unconfirmed transaction's card is worded in the language it is drawn in.
    #[test]
    fn an_unconfirmed_pin_is_worded_when_drawn() {
        let f = transaction_focus("tx-1", Some("1970-01-01T00:00:00Z"), false, book())
            .expect("safe id");
        crate::i18n::set_lang(crate::i18n::Lang::De);
        let de = f.label();
        crate::i18n::set_lang(crate::i18n::Lang::En);
        let en = f.label();
        assert!(
            en.contains(&crate::i18n::t("common:state.unconfirmed")),
            "{en}"
        );
        assert!(
            de.contains(&crate::i18n::t_in(
                "common:state.unconfirmed",
                crate::i18n::Lang::De
            )),
            "{de}"
        );
        assert_ne!(en, de);
    }

    /// A page whose address names a transaction sends it, and stops sending it once the user
    /// removed that transaction from the tray.
    #[test]
    fn a_transaction_the_page_names_is_shown_or_removed() {
        let page = || screen::context_for("/source-of-funds", "tx=tx-5");
        let s = compose(page(), None, None, None, true);
        assert_tray_is_json(&s);
        assert_eq!(s.screen["entity_id"], "tx-5");
        assert!(
            s.item.is_none(),
            "named by the page, not read for the model"
        );
        let hidden = |id: &str| (Kind::Transaction, id.to_owned());
        let s = compose(page(), None, None, Some(&hidden("tx-5")), true);
        assert_tray_is_json(&s);
        assert_eq!(s.screen["entity_id"], Value::Null);
        assert_eq!(s.screen["entity_type"], Value::Null);
        // Another removed transaction leaves the page's own alone.
        let s = compose(page(), None, None, Some(&hidden("tx-6")), true);
        // A removed gap of the same id is another item.
        let s2 = compose(
            page(),
            None,
            None,
            Some(&(Kind::CustodyGap, "tx-5".into())),
            true,
        );
        assert_eq!(s2.screen["entity_id"], "tx-5");
        assert_eq!(s.screen["entity_id"], "tx-5");
    }

    /// The tray as the composer draws it, headless, in both languages: every chip and remove
    /// button is labelled (the scene check's own rules) and no string is missing. Once with a
    /// pinned held transaction and the chart selection, once with the gap under review.
    #[test]
    fn the_tray_is_labelled_and_translated() {
        fn tx_app() -> App {
            let mut app = crate::app::tests::quiet_app();
            app.route = crate::app::Route("/transactions".into());
            app.prefs.ai_features = true;
            app.assistant.focus = Some(pin("tx-2", true));
            app.txs.filters.chart = Some(sel());
            app
        }
        fn gap_app() -> App {
            let mut app = crate::app::tests::quiet_app();
            app.prefs.ai_features = true;
            open_book(&mut app, "p");
            review_gap(&mut app, "cg_1", true);
            app
        }
        fn tray_view(app: &App, _cx: &mut rune::Cx<App>) -> rune::El {
            crate::i18n::set_lang(app.prefs.lang);
            let tk = app.tk();
            rune_kit::root(
                rune::row()
                    .w_full()
                    .padding(16.0)
                    .role("list")
                    .label("tray")
                    .children(super::super::composer::context_cards(
                        app, &tk, "panel", false,
                    )),
                vec![],
            )
        }
        type Make = fn() -> App;
        let cases: [(Make, &str, &str); 2] = [
            (tx_app, "2025-03-05", "tx-2"),
            (gap_app, "2024-01-01", "cg_1"),
        ];
        for (make, day, id) in cases {
            for lang in [crate::i18n::Lang::En, crate::i18n::Lang::De] {
                let mut rt =
                    rune::App::new(rune::AppSpec::new("tray", (900.0, 400.0), make, tray_view))
                        .headless_runtime((900.0, 400.0), rune::Env::new(true, 1.0));
                rt.state.prefs.lang = lang;
                for _ in 0..3 {
                    rt.frame(1.0 / 60.0);
                }
                let found = crate::checks::a11y_findings(&rt.accessibility_json(), &rt.elements());
                assert!(found.is_empty(), "{lang:?}: {found:?}");
                // The page as the card, then as the pill and the left-out pill: each names
                // the page and its one action.
                let page = page_chip(&rt.state).expect("a page").0;
                for (known, off) in [(false, false), (true, false), (true, true)] {
                    rt.update(|s: &mut App, _tx: &mut rune::Tx| {
                        let route = screen::current(s)["route"].as_str().map(str::to_owned);
                        s.assistant.page_shared = route.filter(|_| known);
                        s.assistant.page_off = off;
                    });
                    for _ in 0..3 {
                        rt.frame(1.0 / 60.0);
                    }
                    let found =
                        crate::checks::a11y_findings(&rt.accessibility_json(), &rt.elements());
                    assert!(found.is_empty(), "{lang:?} {known} {off}: {found:?}");
                    let tree = rt.accessibility_json().to_string();
                    let action = if off {
                        crate::i18n::tr("assistant:composer.sharePage", &[("page", page)])
                    } else {
                        crate::i18n::tr("assistant:panel.removeContext", &[("label", page)])
                    };
                    assert!(tree.contains(&action), "{lang:?} {known} {off}: {action}");
                    assert_eq!(
                        tree.contains(&crate::i18n::t("assistant:composer.contextPage")),
                        !known
                    );
                    assert_eq!(
                        rt.find("asst-context-page-panel-remove").is_some(),
                        !off,
                        "{lang:?} {known} {off}"
                    );
                    assert_eq!(
                        rt.find("asst-context-page-panel-restore").is_some(),
                        known && off,
                        "{lang:?} {known} {off}"
                    );
                }

                let missing: Vec<String> = crate::i18n::missing()
                    .into_iter()
                    .filter(|k| k.contains("assistant:panel.") || k.contains("assistant:composer."))
                    .collect();
                assert!(missing.is_empty(), "{lang:?}: {missing:?}");
                let tree = rt.accessibility_json().to_string();
                assert!(tree.contains(day), "{lang:?}: the item's chip");
                assert!(!tree.contains(id), "{lang:?}: no raw id on screen");
                if id == "cg_1" {
                    let word = if lang.is_german() {
                        "Verwahrungslücke"
                    } else {
                        "Custody gap"
                    };
                    assert!(tree.contains(word), "{lang:?}: the gap's chip names it");
                }
            }
        }
    }

    /// On the app: the custody gap under review joins once its packet named it in the open
    /// book, a removal keeps it out (the page's own gap too) until another opens, an open
    /// transaction or a pin wins over it, and a book switch takes it away.
    #[test]
    fn the_gap_under_review_is_an_item() {
        let mut app = crate::app::tests::quiet_app();
        open_book(&mut app, "p");
        review_gap(&mut app, "cg_1", false);
        let s = build(&app);
        assert!(s.item.is_none(), "not before its packet named it");
        assert_eq!(s.screen["entity_type"], "custody_gap", "the page names it");

        review_gap(&mut app, "cg_1", true);
        let s = build(&app);
        assert_tray_is_json(&s);
        assert_eq!(s.chips[0].part, Part::Open);
        assert!(s.chips[0].label.contains("2024-01-01"));
        let f = s.item.as_ref().unwrap();
        assert_eq!((f.kind, f.id.as_str()), (Kind::CustodyGap, "cg_1"));
        assert_eq!(f.book, book());
        assert_eq!(s.screen["entity_type"], "custody_gap");
        assert_eq!(s.screen["entity_id"], "cg_1");

        remove(&mut app, Part::Open);
        assert!(!poll(&mut app));
        let s = build(&app);
        assert_tray_is_json(&s);
        assert!(s.item.is_none());
        assert_eq!(s.screen["entity_id"], Value::Null);
        assert_eq!(s.screen["entity_type"], Value::Null);

        review_gap(&mut app, "cg_2", true);
        assert!(poll(&mut app));
        // The turn sends it as its entity; only open, it is not read for the model.
        let s = build(&app);
        assert!(!s.item.as_ref().unwrap().read);
        let live = s.item.as_ref().map(|_| true);
        let (screen, is_context) = super::super::chat::turn_context(None, s.screen, live);
        assert!(is_context);
        assert_eq!(
            (&screen["entity_type"], &screen["entity_id"]),
            (&json!("custody_gap"), &json!("cg_2"))
        );

        // A transaction open in the detail panel comes first.
        let mut o = crate::txdetail::Open::new("tx-1", crate::txdetail::Tab::Details, vec![]);
        o.record = Some(json!({"id": "tx-1", "date": "2025-03-05 10:00"}));
        app.detail.open = Some(Box::new(o));
        assert_eq!(build(&app).item.unwrap().kind, Kind::Transaction);
        app.detail.open = None;

        // Pinned with "Ask about this": unpinning the gap that is also open stops sharing it.
        assert!(super::super::pin(&mut app, |b| gap_focus("cg_2", None, b)));
        let s = build(&app);
        assert_eq!(s.chips[0].part, Part::Pinned);
        assert!(s.item.as_ref().unwrap().read, "an asked-about gap is read");
        assert!(s.chips[0].label.contains('—'));
        remove(&mut app, Part::Pinned);
        let s = build(&app);
        assert!(s.item.is_none());
        assert_eq!(s.screen["entity_id"], Value::Null);

        // Another book: the pin is dropped and the review state is gone.
        assert!(super::super::pin(&mut app, |b| gap_focus("cg_2", None, b)));
        open_book(&mut app, "q");
        super::super::chat::poll(&mut app);
        assert!(app.assistant.focus.is_none());
        app.reset_book_state();
        open_book(&mut app, "q");
        assert!(build(&app).item.is_none());
    }

    /// On the app: the open transaction joins on any route once the book is known, a removal
    /// keeps it out until another opens, and a pin wins over it.
    #[test]
    fn the_open_transaction_is_ambient_until_removed() {
        let mut app = crate::app::tests::quiet_app();
        app.route = crate::app::Route("/reports".into());
        let open = |app: &mut App, id: &str| {
            let mut o = crate::txdetail::Open::new(id, crate::txdetail::Tab::Details, vec![]);
            o.record = Some(json!({"id": id, "date": "2025-03-05 10:00"}));
            app.detail.open = Some(Box::new(o));
        };
        open(&mut app, "tx-1");
        assert!(
            build(&app).item.is_none(),
            "no item before the book is known"
        );
        open_book(&mut app, "p");
        let s = build(&app);
        assert_tray_is_json(&s);
        assert_eq!(s.chips[0].part, Part::Open);
        assert_eq!(s.item.as_ref().unwrap().book, book());
        // Shared as its typed entity, not read for the model: the user did not ask about it.
        assert!(!s.item.as_ref().unwrap().read);

        remove(&mut app, Part::Open);
        assert!(!poll(&mut app));
        let s = build(&app);
        assert_tray_is_json(&s);
        assert!(s.item.is_none());
        assert_eq!(s.screen["entity_id"], Value::Null);

        open(&mut app, "tx-3");
        assert!(poll(&mut app));
        assert_eq!(build(&app).screen["entity_id"], "tx-3");

        app.assistant.focus = Some(pin("tx-9", false));
        let s = build(&app);
        assert_tray_is_json(&s);
        assert_eq!(s.chips[0].part, Part::Pinned);
        assert_eq!(s.screen["entity_id"], "tx-9");
        assert!(s.item.as_ref().unwrap().read, "a pin is read for the model");

        // Unpinning the transaction that is also open stops sharing it in one click.
        app.assistant.focus = Some(pin("tx-3", false));
        remove(&mut app, Part::Pinned);
        let s = build(&app);
        assert_tray_is_json(&s);
        assert!(s.item.is_none());
        assert_eq!(s.screen["entity_id"], Value::Null);
    }
}
