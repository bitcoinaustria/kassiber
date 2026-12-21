//! The node table shares the graph's result and inspector. Only build rows
//! near the viewport, including when a focused trail opens a large graph.
use super::{
    kit,
    model::{self, AResult, Node, Sel},
};
use crate::{app::App, i18n::t, theme::Tk, ui::table as tb};
use rune::{El, col, el, row, text};

fn slot(index: usize) -> String {
    format!("ca-slot-{index}")
}

fn origin(s: &super::State) -> Option<usize> {
    let result = s.result.as_deref()?;
    let id = if let Some(sel) = &s.sel {
        // The table contains nodes only. Never infer a row from an edge.
        if sel.edge {
            return None;
        }
        sel.id.clone()
    } else if s.trail.active {
        s.trail.path.as_ref()?.selected_id(&s.trail)
    } else if s.flow.active {
        s.flow.focus(result)?.id
    } else {
        s.graph
            .anchor
            .as_ref()
            .map(|n| n.id.clone())
            .or_else(|| result.subject_node_id())?
    };
    result.nodes.iter().position(|node| node.id == id)
}

/// Reveal once on entry, so subsequent scrolling remains under user control.
/// The public row key works before the virtual row is mounted and in both privacy modes.
pub(super) fn reveal_origin(s: &mut super::State, tx: &mut rune::Tx) {
    let index = origin(s);
    s.table_anchor = index.filter(|_| s.sel.is_none());
    if let Some(i) = index {
        tx.scroll_center_in_instant("ca-table", slot(i));
    }
}

#[derive(Clone, Copy)]
struct Columns {
    compact: bool,
    hide: bool,
}

impl Columns {
    fn cells(
        self,
        tk: &Tk,
        line: El,
        kind: El,
        identity: El,
        amount: Option<El>,
        network: El,
    ) -> El {
        // Keep the focused link in the same column when the inspector,
        // side panel or privacy mode changes the set of fields.
        let kind = kind.key("kind");
        let identity = identity.key("identity");
        let network = network.key("network");
        let flex = |e: El| e.w(0.).min_w(0.).grow(1.);
        let mut line = if self.compact {
            line.child(flex(identity))
        } else if self.hide {
            return line
                .child(flex(kind))
                .child(flex(identity))
                .child(flex(network));
        } else {
            line.child(kind.w(tk.r(7.))).child(flex(identity))
        };
        if let Some(amount) = amount {
            line = line.child(amount.key("amount").w(tk.r(10.)));
        }
        if !self.compact {
            line = line.child(network.w(tk.r(9.)));
        }
        line
    }

    fn header(self, tk: &Tk) -> El {
        let title = |key| {
            row()
                .h(tk.r(tb::HEAD_H_COMPACT))
                .px(tk.r(tb::PX))
                .center_y()
                .child(tb::th_text_compact(tk, t(key)))
        };
        self.cells(
            tk,
            tb::head(tk),
            title("chainAnalysis:kind"),
            title("chainAnalysis:id"),
            (!self.hide).then(|| title("chainAnalysis:amount").justify_end()),
            title("chainAnalysis:network"),
        )
    }

    fn entry(self, app: &App, tk: &Tk, n: &Node, index: usize) -> El {
        let state = &app.provenance.chain;
        let selected = state
            .sel
            .as_ref()
            .map_or(state.table_anchor == Some(index), |s| {
                !s.edge && s.id == n.id
            });
        let id = n.id.clone();
        let identity = if self.hide {
            model::node_number(index)
        } else {
            n.identity().to_owned()
        };
        let kind = kit::node_kind(&n.kind);
        let network = format!("{} / {}", n.chain, n.network);
        // Keep the output index next to the end of the txid, even when
        // the column is just a few characters too narrow for the full id.
        let weight = if selected { 600. } else { 400. };
        let link = kit::underlined(&identity, tk.txs(weight).mono(), tk.fg)
            .truncate_middle()
            .help_when_truncated(identity.clone())
            .key(format!(
                "ca-row-{}",
                if self.hide { &identity } else { &n.id }
            ))
            .role("button")
            .label(identity)
            .checked(selected)
            .focusable(true)
            .on_press(move |a: &mut App| super::select(a, Sel::node(id.clone())));
        let pad = tk.r(tb::PX);
        let mut primary = col().padding(pad).child(link);
        if self.compact {
            primary = primary.gap(tk.r(0.125)).child(
                text(format!("{kind} · {network}"))
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .wrap()
                    .w_full(),
            );
        }
        let line = tb::tr(tk, false).items_start();
        let line = if selected {
            line.fill(tk.primary.alpha(0.10))
        } else {
            line
        };
        self.cells(
            tk,
            line,
            tb::cell_text(kind, tk.txs(400.), tk.fg).padding(pad),
            primary,
            (!self.hide).then(|| {
                col().padding(pad).items_end().child(
                    text(n.display_amount(false))
                        .font(tk.txs(400.).features("'tnum' 1"))
                        .color(tk.fg)
                        .wrap_anywhere(),
                )
            }),
            tb::cell_text(network, tk.txs(400.), tk.fg).padding(pad),
        )
    }
}

pub(super) fn view(app: &App, tk: &Tk, result: &AResult, width: f32) -> El {
    let hide = app.prefs.hide_sensitive();
    let columns = Columns {
        compact: width < tk.r(if hide { 28. } else { 41. }),
        hide,
    };
    let count = result.nodes.len();
    let theme = tk.clone();
    let build = move |a: &App, i| {
        let Some(node) = a
            .provenance
            .chain
            .result
            .as_ref()
            .and_then(|r| r.nodes.get(i))
        else {
            return el();
        };
        columns.entry(a, &theme, node, i)
    };
    let rows = col().key("ca-table-rows").w_full();
    let virtualize = count > 48;
    let rows = if virtualize {
        // Outer keys identify slots. The inner link is keyed by the node
        // (its local number in private mode) and selects by id, never index.
        rows.growth(rune::GrowthSpec::default())
            .virtual_rows(
                count,
                tk.r(if columns.compact { 3.4 } else { 2.1 }),
                |_: &App, i| slot(i).into(),
                build,
            )
            .virtual_rows_version((&result.snapshot_id, columns.compact, hide))
            .virtual_overscan(0.5, 0.25)
    } else {
        rows.children((0..count).map(|i| build(app, i).key(slot(i))))
    };
    let viewport = col().key("ca-table").w_full().scroll(rune::ScrollSpec {
        stick_bottom: false,
    });
    let viewport = if virtualize {
        viewport.h(tk.r(30.))
    } else {
        viewport.max_h(tk.r(30.))
    };
    col()
        .w_full()
        .child(columns.header(tk))
        .child(viewport.child(rows))
}

#[cfg(test)]
#[test]
fn large_tables_mount_a_window_and_mask_rows_across_scroll_and_selection() {
    use crate::app::Privacy;
    use serde_json::json;
    let size = (904., 650.);
    let spec = rune::AppSpec::new("table", size, crate::app::tests::quiet_app, |a: &App, _| {
        view(
            a,
            &a.tk(),
            a.provenance.chain.result.as_ref().unwrap(),
            a.shell.window_w,
        )
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    let nodes: Vec<_> = (0..2000).map(|i| json!({
        "id":format!("private-node-{i}"), "kind":"output", "chain":"bitcoin", "network":"regtest",
        "outpoint":format!("private-outpoint-{i:064}:0"), "amount_msat":"12500000000", "asset":"BTC"
    })).collect();
    rt.update(|a, _| {
        a.prefs.privacy = Privacy::Normal;
        a.shell.window_w = size.0;
        a.provenance.chain.result = Some(AResult::parse(json!({"nodes":nodes})).into());
    });
    rt.frame(0.);
    let first = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("ca-row-private-node-0"))
        .unwrap();
    assert!(first.text_cut && !first.wrap);
    let full = format!("private-outpoint-{:064}:0", 0);
    assert_eq!(first.help.as_ref(), Some(&full));
    assert_eq!(first.accessible_name.as_ref(), Some(&full));
    let count = rt
        .elements()
        .iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("ca-row-")))
        .count();
    assert!((1..100).contains(&count), "mounted {count} rows");
    for (width, mode) in [(980., Privacy::HideAmounts), (412., Privacy::HideAll)] {
        rt.set_viewport((width, size.1), 1.);
        rt.update(|a, _| {
            a.prefs.privacy = mode;
            a.shell.window_w = width;
        });
        rt.frame(0.);
        rt.update(|_, tx| tx.scroll_to_instant("ca-table", 0., 1_000_000.));
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
        let els = rt.elements();
        let tree = rt.accessibility_json().to_string();
        for token in ["private-", "0.125"] {
            assert!(!tree.contains(token), "{token}");
            assert!(els.iter().all(|e| !e.path.contains(token)
                && !e.help.as_deref().is_some_and(|s| s.contains(token))));
        }
        assert!(crate::checks::a11y_findings(&rt, &els).is_empty());
        assert!(rt.find("ca-row-#2000").is_some());
        rt.click("ca-row-#2000");
        rt.frame(0.);
        assert_eq!(
            rt.state.provenance.chain.sel.as_ref().unwrap().id,
            "private-node-1999"
        );
    }
}
