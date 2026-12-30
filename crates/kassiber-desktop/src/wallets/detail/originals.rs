//! File references belong to a wallet. Rows are read only while expanded.
use super::Tab;
use crate::{
    app::{App, Reply, Ticket},
    i18n::t,
    icons as I,
    theme::Tk,
    ui::{
        self,
        button::{Size, Variant, button},
        oneline::{Cut, revealed},
    },
};
use rune::{El, col, row, text};
use serde_json::{Value, json};

pub(super) const TAG: &str = "wallets.detail.originals";
const LIST: &str = "ui.attachments.import_sources";
const PAGE: &str = "ui.attachments.preview_original";

#[derive(Default)]
pub(super) struct State {
    scope: Value,
    sources: Vec<Value>,
    prices: Vec<Value>,
    list_failed: bool,
    listing: Option<Ticket>,
    preview: Option<Ticket>,
    selected: Option<usize>,
    page: Value,
    failed: bool,
}
fn active(app: &App) -> bool {
    let d = &app.wallets.detail;
    d.encrypted
        && !app.locked
        && !super::switching_book(app)
        && !app.prefs.hide_sensitive()
        && d.tab == Tab::Details
        && crate::wallets::route_id(app).as_deref() == Some(d.wallet.as_str())
        && !d.wallet.is_empty()
}
pub(super) fn poll(app: &mut App) -> bool {
    let st = &app.wallets.detail.originals;
    if !active(app) {
        if st.scope.is_null() {
            return false;
        }
        app.wallets.detail.originals = State::default();
        return true;
    }
    let scope = app.expected_scope();
    if st.scope == scope || scope["profile_id"].is_null() {
        return false;
    }
    app.wallets.detail.originals = State {
        scope,
        ..State::default()
    };
    read_list(app);
    true
}

fn read_list(app: &mut App) {
    let d = &app.wallets.detail;
    let args = json!({"wallet":d.wallet,"expected_scope":d.originals.scope});
    let ticket = app.send_independent(LIST, args, TAG).1;
    let st = &mut app.wallets.detail.originals;
    st.listing = Some(ticket);
    st.list_failed = false;
}

pub(super) fn reply(app: &mut App, r: &Reply) {
    let st = &app.wallets.detail.originals;
    let ticket = if r.kind == LIST {
        &st.listing
    } else {
        &st.preview
    };
    if !active(app)
        || app.expected_scope() != st.scope
        || !ticket.as_ref().is_some_and(|t| t.answers(app))
    {
        return;
    }
    let st = &mut app.wallets.detail.originals;
    if r.kind == LIST {
        st.listing = None;
        let Some(sources) = r.data["sources"].as_array().filter(|_| r.error.is_none()) else {
            st.list_failed = true;
            return;
        };
        // A newly restored file can move the selected file, even mid-request.
        if let Some(index) = st.selected {
            let file = &st.sources[index];
            if let Some(next) = sources
                .iter()
                .position(|s| s["batch"] == file["batch"] && s["sha256"] == file["sha256"])
            {
                st.selected = Some(next);
            } else {
                st.close();
            }
        }
        st.sources = sources.clone();
        // One later export can cover several runs. Show that file once.
        let mut seen = std::collections::BTreeSet::new();
        st.prices = st
            .sources
            .iter()
            .filter(|s| s["prices"] == true && seen.insert(s["sha256"].as_str()))
            .map(|s| {
                json!({"id":s["batch"],"source_filename":s["name"],
                "imported_at":s["date"],"price_evidence":true})
            })
            .collect();
    } else {
        st.preview = None;
        st.failed = r.error.is_some();
        st.page = r.data.clone();
    }
}

pub(super) fn list_failed(app: &App) -> bool {
    let st = &app.wallets.detail.originals;
    st.list_failed && active(app) && st.scope == app.expected_scope()
}

pub(super) fn retry(app: &mut App) {
    if list_failed(app) {
        read_list(app);
    }
}

pub(super) fn prices(app: &App) -> &[Value] {
    let st = &app.wallets.detail.originals;
    if active(app) && st.scope == app.expected_scope() {
        &st.prices
    } else {
        &[]
    }
}

fn show(app: &mut App, index: usize, start: usize, member: usize) {
    let st = &app.wallets.detail.originals;
    if !active(app) || app.expected_scope() != st.scope {
        return;
    }
    let Some(source) = st.sources.get(index) else {
        return;
    };
    let args = json!({"wallet":app.wallets.detail.wallet,"batch":source["batch"],"sha256":source["sha256"],
        "expected_scope":st.scope,"start":start,"member":member});
    let ticket = app.send_independent(PAGE, args, TAG).1;
    let st = &mut app.wallets.detail.originals;
    st.selected = Some(index);
    st.preview = Some(ticket);
    st.failed = false;
    st.page = Value::Null;
}
/// A missing original is absent from the wallet list, including for linked
/// price evidence. Replace even a pending list without requesting any rows.
pub(crate) fn original_restored(app: &mut App, batch: &str) {
    let st = &app.wallets.detail.originals;
    if !active(app) || st.scope.is_null() || st.scope != app.expected_scope() {
        return;
    }
    if let Some(index) = st.selected
        && (st.failed || st.preview.is_some())
        && st.sources.get(index).is_some_and(|s| s["batch"] == batch)
    {
        app.wallets.detail.originals.close();
    }
    read_list(app);
}

impl State {
    fn close(&mut self) {
        self.selected = None;
        self.page = Value::Null;
        self.preview = None;
        self.failed = false;
    }
}

fn toggle(app: &mut App, index: usize) {
    let st = &mut app.wallets.detail.originals;
    if st.selected == Some(index) {
        st.close();
    } else {
        show(app, index, 1, 0)
    }
}

pub(super) fn title(app: &App, tk: &Tk, b: &Value, i: usize, name: String) -> El {
    let st = &app.wallets.detail.originals;
    let label = revealed(name.clone(), Cut::Middle)
        .font(tk.tsm(500.))
        .color(tk.fg);
    let Some(index) = st.sources.iter().position(|v| v["batch"] == b["id"]) else {
        return label;
    };
    if !active(app) || st.scope != app.expected_scope() {
        return label;
    }
    let open = st
        .selected
        .is_some_and(|n| st.sources.get(n).is_some_and(|v| v["batch"] == b["id"]));
    row()
        .key(format!("wd-original-{i}"))
        .gap(tk.r(0.5))
        .center_y()
        .min_w(0.)
        .shrink()
        .child(ui::ic(&I::FILE_SPREADSHEET, tk.r(1.), tk.muted_fg))
        .child(label)
        .child(ui::ic(
            if open {
                &I::CHEVRON_UP
            } else {
                &I::CHEVRON_DOWN
            },
            tk.r(0.875),
            tk.muted_fg,
        ))
        .role("button")
        .label(name)
        .expanded(open)
        .focusable(true)
        .cursor(rune::Cursor::Pointer)
        .on_press(move |a: &mut App| {
            toggle(
                a,
                if open {
                    a.wallets.detail.originals.selected.unwrap_or(index)
                } else {
                    index
                },
            )
        })
}

pub(super) fn view(app: &App, tk: &Tk, b: &Value, i: usize) -> Option<El> {
    let st = &app.wallets.detail.originals;
    let selected = st.selected?;
    let item = st.sources.get(selected)?;
    if item["batch"] != b["id"] || !active(app) || app.expected_scope() != st.scope {
        return None;
    }
    let mut panel = col().w_full().min_w(0.).pb(tk.r(0.75)).gap(tk.r(0.5));
    let sources = st
        .sources
        .iter()
        .enumerate()
        .filter(|(_, v)| v["batch"] == b["id"])
        .collect::<Vec<_>>();
    if sources.len() > 1 || item["name"] != b["source_filename"] {
        let mut line = row().w_full().flex_wrap().gap(tk.r(0.5)).center_y();
        for (j, source) in sources {
            let name = source["name"].as_str().unwrap_or_default();
            if j == selected {
                line = line.child(revealed(name, Cut::Middle).font(tk.txs(500.)).color(tk.fg));
            } else {
                line = line.child(
                    button(
                        tk,
                        format!("wd-original-{i}-{j}"),
                        Variant::Link,
                        Size::Xs,
                        None,
                        name,
                        true,
                    )
                    .on_press(move |a: &mut App| show(a, j, 1, 0)),
                )
            }
        }
        panel = panel.child(line);
    }
    if st.failed {
        return Some(
            panel.child(
                text(t("transactions:original.previewUnavailable"))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg),
            ),
        );
    }
    if st.preview.is_some() {
        return Some(panel.child(ui::loading(tk.r(1.), tk.muted_fg)));
    }
    let member = st.page["member"].as_u64().unwrap_or_default() as usize;
    let count = st.page["members"].as_u64().unwrap_or_default() as usize;
    if count > 1 {
        let mut line = row().w_full().center_y().gap(tk.r(0.5));
        for next in [false, true] {
            let target = if next {
                member + 1
            } else {
                member.saturating_sub(1)
            };
            let key = if next {
                "common:actions.next"
            } else {
                "common:actions.back"
            };
            line = line.child(
                button(
                    tk,
                    format!("wd-member-{next}"),
                    Variant::Outline,
                    Size::Xs,
                    None,
                    &t(key),
                    target != member && target < count,
                )
                .on_press(move |a: &mut App| show(a, selected, 1, target)),
            );
            if !next {
                line = line.child(
                    text(format!("{} / {count}", member + 1))
                        .font(tk.txs(500.))
                        .color(tk.fg),
                )
            }
        }
        panel = panel.child(line);
    }
    if st.page["empty"] == true || st.page["unavailable"] == true {
        let key = if st.page["empty"] == true {
            "connections:inbox.emptyExport"
        } else {
            "transactions:original.previewUnavailable"
        };
        return Some(panel.child(text(t(key)).font(tk.txs(400.)).color(tk.muted_fg)));
    }
    Some(
        panel.children(ui::original::table(tk, &st.page, false, move |a, start| {
            show(a, selected, start, member)
        })),
    )
}

/// Synthetic original in a connection, without storing any file in the scene book.
pub(super) fn scene(app: &mut App) {
    crate::wallets::common::settle(app);
    let Some(wallet) = crate::wallets::conn::all(app).into_iter().next() else {
        return;
    };
    crate::wallets::scene_route(app, &format!("/connections/{}", wallet.id));
    let scope = app.expected_scope();
    let d = &mut app.wallets.detail;
    d.tab = Tab::Details;
    d.encrypted = true;
    d.imports = vec![
        json!({"id":"example","whole_import":"whole:example","source_filename":"Kraken-Ledgers.csv","rows_present":12,"imported_at":"2026-03-01T10:00:00Z"}),
    ];
    d.originals = State {
        scope,
        selected: Some(0),
        sources: vec![json!({"batch":"example","name":"Kraken-Ledgers.csv"})],
        page: json!({"header":["time","type","asset","amount","fee","balance"], "matched":0,"start":1,"end":3,"total":3,
            "rows":[{"number":2,"cells":["2026-01-02","deposit","ETH","2.00","0","2.00"]},
                    {"number":3,"cells":["2026-02-02","trade","ETH","-0.8","0.001","1.199"]},
                    {"number":4,"cells":["2026-02-02","trade","EUR","1500","2","1498"]}]}),
        ..Default::default()
    };
}

/// A price-only connection may have no direct imports to reveal a failed read.
pub(super) fn retry_scene(app: &mut App) {
    scene(app);
    let d = &mut app.wallets.detail;
    d.imports.clear();
    d.originals = State {
        scope: d.originals.scope.take(),
        list_failed: true,
        ..Default::default()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Privacy, Route, tests::quiet_app};

    fn book() -> App {
        let mut a = quiet_app();
        a.locked = false;
        a.onboarding.identity = Some(Default::default());
        a.route = Route("/connections/w".into());
        a.reads.insert(
            "ui.profiles.snapshot".into(),
            Reply {
                kind: "ui.profiles.snapshot".into(),
                data: json!({"activeProfileId":"p","activeWorkspaceId":"ws"}),
                error: None,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
        let d = &mut a.wallets.detail;
        d.tab = Tab::Details;
        d.wallet = "w".into();
        d.encrypted = true;
        d.imports = vec![json!({"id":"batch"})];
        a
    }
    fn pending(a: &App, kind: &str) -> String {
        a.pending
            .iter()
            .find(|(_, p)| p.0 == TAG && p.1 == kind)
            .unwrap()
            .0
            .clone()
    }
    fn deliver(a: &mut App, id: String, kind: &str, data: Value) {
        deliver_result(a, id, kind, data, None);
    }
    fn deliver_result(a: &mut App, id: String, kind: &str, data: Value, error: Option<String>) {
        a.pending.remove(&id);
        a.deliver_as(
            TAG,
            &id,
            Reply {
                kind: kind.into(),
                data,
                error,
                error_detail: Value::Null,
                elapsed: Default::default(),
            },
        );
    }
    #[test]
    fn failed_source_lists_wait_for_retry_even_without_direct_imports() {
        for error in [None, Some("read failed".to_owned())] {
            let mut a = book();
            a.wallets.detail.imports.clear();
            assert!(poll(&mut a));
            let id = pending(&a, LIST);
            let data = if error.is_some() {
                json!({"sources":[]})
            } else {
                Value::Null
            };
            deliver_result(&mut a, id, LIST, data, error);
            assert!(list_failed(&a));
            assert!(!poll(&mut a));
            let before = a.sent.len();
            a.prefs.privacy = Privacy::HideAmounts;
            assert!(!list_failed(&a));
            retry(&mut a);
            assert_eq!(a.sent.len(), before);
            a.prefs.privacy = Privacy::Normal;
            retry(&mut a);
            retry(&mut a);
            assert!(!list_failed(&a));
            assert_eq!(a.sent.len(), before + 1);
            let id = pending(&a, LIST);
            deliver(
                &mut a,
                id,
                LIST,
                json!({"sources":[{"batch":"b","sha256":"one","prices":true}]}),
            );
            assert_eq!(prices(&a).len(), 1);
            assert!(!poll(&mut a));
        }
    }

    #[test]
    fn linked_prices_need_no_direct_import_and_disappear_with_privacy() {
        let mut a = book();
        a.wallets.detail.imports.clear();
        assert!(poll(&mut a));
        let id = pending(&a, LIST);
        deliver(
            &mut a,
            id,
            LIST,
            json!({"sources":[
                {"batch":"a","prices":true,"name":"prices.csv","sha256":"same"},
                {"batch":"b","prices":true,"name":"prices.csv","sha256":"same"}
            ]}),
        );
        assert_eq!(prices(&a).len(), 1);
        assert_eq!(prices(&a)[0]["price_evidence"], true);
        a.prefs.privacy = Privacy::HideAmounts;
        assert!(prices(&a).is_empty());
    }

    #[test]
    fn tab_reaches_the_saved_file_and_space_toggles_its_preview() {
        fn setup() -> App {
            let mut a = book();
            a.wallets.detail.originals.scope = a.expected_scope();
            a.wallets.detail.originals.sources =
                vec![json!({"batch":"batch","name":"orders.csv","sha256":"digest"})];
            a
        }
        fn row_view(a: &App, _: &mut rune::Cx<App>) -> El {
            title(
                a,
                &a.tk(),
                &a.wallets.detail.imports[0],
                0,
                "orders.csv".into(),
            )
        }
        let size = (410., 100.);
        let mut rt = rune::App::new(rune::AppSpec::new("original", size, setup, row_view))
            .headless_runtime(size, rune::Env::new(true, 1.));
        rt.frame(1. / 60.);
        let press = |rt: &mut rune::Runtime<App>, key| {
            rt.key(rune::KeyEvent {
                key,
                mods: Default::default(),
            });
            rt.frame(1. / 60.);
        };
        press(&mut rt, rune::Key::Tab);
        assert!(rt.state.sent.iter().all(|(kind, _)| kind != PAGE));
        press(&mut rt, rune::Key::Text(" ".into()));
        assert_eq!(rt.state.wallets.detail.originals.selected, Some(0));
        press(&mut rt, rune::Key::Text(" ".into()));
        assert_eq!(rt.state.wallets.detail.originals.selected, None);
        assert_eq!(
            rt.state
                .sent
                .iter()
                .filter(|(kind, _)| kind == PAGE)
                .count(),
            1
        );
    }

    #[test]
    fn a_restore_refreshes_missing_sources_and_supersedes_an_older_list() {
        for pending_list in [false, true] {
            let mut a = book();
            assert!(poll(&mut a));
            let old = pending(&a, LIST);
            if !pending_list {
                deliver(&mut a, old.clone(), LIST, json!({"sources":[]}));
            }
            original_restored(&mut a, "batch");
            if pending_list {
                deliver(&mut a, old, LIST, json!({"sources":[]}));
            }
            let id = pending(&a, LIST);
            deliver(
                &mut a,
                id,
                LIST,
                json!({"sources":[{"batch":"batch","sha256":"restored"}]}),
            );
            assert!(!poll(&mut a));
            assert!(a.sent.iter().all(|(kind, _)| kind != PAGE));
            toggle(&mut a, 0);
            assert_eq!(a.sent.last().unwrap().1["sha256"], "restored");
        }
    }

    #[test]
    fn restoring_another_file_keeps_the_pending_preview_with_its_source() {
        let mut a = book();
        assert!(poll(&mut a));
        let id = pending(&a, LIST);
        let file = json!({"batch":"batch","sha256":"existing"});
        deliver(&mut a, id, LIST, json!({"sources":[file]}));
        toggle(&mut a, 0);
        let page = pending(&a, PAGE);
        original_restored(&mut a, "restored");
        let id = pending(&a, LIST);
        deliver(
            &mut a,
            id,
            LIST,
            json!({"sources":[{"batch":"restored","sha256":"new"},file]}),
        );
        deliver(&mut a, page, PAGE, json!({"rows":["existing"]}));
        let st = &a.wallets.detail.originals;
        assert_eq!(st.selected, Some(1));
        assert_eq!(st.page["rows"][0], "existing");
    }

    #[test]
    fn a_restore_retires_only_the_matching_wallet_preview_in_the_same_book() {
        let mut a = book();
        assert!(poll(&mut a));
        let id = pending(&a, LIST);
        deliver(
            &mut a,
            id,
            LIST,
            json!({"sources":[{"batch":"batch","sha256":"digest"}]}),
        );
        toggle(&mut a, 0);
        let id = pending(&a, PAGE);
        deliver_result(&mut a, id, PAGE, Value::Null, Some("missing".into()));
        original_restored(&mut a, "other");
        let before = a.sent.len();
        a.locked = true;
        original_restored(&mut a, "batch");
        a.locked = false;
        a.wallets.detail.originals.scope["profile_id"] = json!("elsewhere");
        original_restored(&mut a, "batch");
        assert!(a.wallets.detail.originals.failed);
        assert_eq!(a.sent.len(), before);
        a.wallets.detail.originals.scope = a.expected_scope();
        original_restored(&mut a, "batch");
        assert!(!a.wallets.detail.originals.failed);
        assert!(a.wallets.detail.originals.selected.is_none());
        assert_eq!(a.sent[before].0, LIST);

        toggle(&mut a, 0);
        let id = pending(&a, PAGE);
        original_restored(&mut a, "batch");
        deliver_result(&mut a, id, PAGE, Value::Null, Some("late".into()));
        assert!(!a.wallets.detail.originals.failed);
        assert!(a.wallets.detail.originals.selected.is_none());
    }

    #[test]
    fn only_a_press_loads_rows_and_a_late_page_cannot_reopen() {
        let mut a = book();
        a.wallets.detail.encrypted = false;
        assert!(!poll(&mut a));
        a.wallets.detail.encrypted = true;
        assert!(poll(&mut a));
        let id = pending(&a, LIST);
        deliver(
            &mut a,
            id,
            LIST,
            json!({"sources":[{"batch":"batch","name":"orders.csv","sha256":"digest"}]}),
        );
        assert_eq!(a.wallets.detail.originals.sources.len(), 1);
        assert!(a.sent.iter().all(|(kind, _)| kind != PAGE));
        toggle(&mut a, 0);
        let id = pending(&a, PAGE);
        let args = &a.sent.iter().find(|(kind, _)| kind == PAGE).unwrap().1;
        assert_eq!(args["wallet"], "w");
        assert_eq!(args["expected_scope"], a.expected_scope());
        toggle(&mut a, 0);
        deliver(&mut a, id, PAGE, json!({"rows":["late"]}));
        assert!(a.wallets.detail.originals.page.is_null());
        toggle(&mut a, 0);
        let id = pending(&a, PAGE);
        a.prefs.privacy = Privacy::HideAmounts;
        assert!(poll(&mut a));
        deliver(&mut a, id, PAGE, json!({"rows":["private"]}));
        assert!(a.wallets.detail.originals.page.is_null());
        assert!(a.wallets.detail.originals.sources.is_empty());
    }
}
