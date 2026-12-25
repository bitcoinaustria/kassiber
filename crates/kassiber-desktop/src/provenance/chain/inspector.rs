//! Selection details beside the graph or below it in narrow windows.

use rune::{El, Tx, col, row, text};
use serde_json::{Value, json};

use super::kit::{self, fact, fact_text, fact_value};
use super::model::{self, Query, Sel};
use super::{panels, st};
use crate::app::App;
use crate::i18n::t;
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::button::{self, Size, Variant, button};
use crate::ui::sensitive;

pub const WIDTH: f32 = 310.0;
const HEIGHT: f32 = super::graph::HEIGHT + 40.;

pub fn view(app: &App, tk: &Tk, layer: &mut Vec<El>, stacked: bool) -> Option<El> {
    let s = &app.provenance.chain;
    let r = s.result.as_ref()?;
    let sel = s.sel.as_ref()?;
    let node = (!sel.edge).then(|| r.node(&sel.id)).flatten();
    let edge = sel.edge.then(|| r.edge(&sel.id)).flatten();
    if node.is_none() && edge.is_none() {
        return None;
    }
    let hide = app.prefs.hide_sensitive();
    let mut c = col()
        .w_full()
        .min_w(0.0)
        .h_full()
        .max_h(HEIGHT)
        .padding(tk.r(1.0))
        .border_sides(
            if stacked {
                [1., 0., 0., 0.]
            } else {
                [0., 0., 0., 1.]
            },
            tk.border,
        )
        .role("complementary")
        .label(t("chainAnalysis:inspect"));
    if let Some(n) = node
        .filter(|n| !hide && n.kind == "output" && (n.chain == "bitcoin" || n.chain == "liquid"))
    {
        let q = Query {
            mode: "trace".into(),
            subject: Some(n.id.clone()),
            chain: Some(n.chain.clone()),
            network: Some(model::network_input(Some(&n.network))),
            observer: r.query.observer.clone(),
            direction: "forward".into(),
            depth: 2,
            node_limit: 100,
            edge_limit: 200,
            include_relations: false,
            include_hypotheses: false,
            ..Query::default()
        };
        c = c.child(panels::watch_action(
            app,
            tk,
            layer,
            &format!("insp:{}", n.id),
            q,
            None,
            true,
        ));
    }
    let heading = node
        .map(|n| {
            if hide {
                format!("{} · {}", kit::node_kind(&n.kind), r.private_ref(&n.id))
            } else if n.label.is_empty() {
                kit::node_kind(&n.kind)
            } else {
                n.label.clone()
            }
        })
        .or(edge.map(|e| {
            if hide || e.label.is_empty() {
                kit::edge_kind(&e.kind)
            } else {
                e.label.clone()
            }
        }))
        .unwrap_or_default();
    let mut actions = row().center_y();
    if !hide {
        let copied = s.copied.is_some_and(|until| until > app.clock);
        let copy_label = t(if copied {
            "chainAnalysis:copied"
        } else {
            "chainAnalysis:copy"
        });
        let id = node.map_or(sel.id.as_str(), |n| n.identity()).to_owned();
        let copy = button::icon_button(
            tk,
            "ca-insp-copy",
            Variant::Ghost,
            tk.r(2.0),
            if copied { &I::CHECK } else { &I::COPY },
            tk.r(0.875),
            copy_label,
        )
        .on_press(move |a: &mut App, tx: &mut Tx| {
            if a.prefs.hide_sensitive() {
                return;
            }
            crate::settings::effects::copy(a, tx, id.clone());
            st(a).copied = Some(a.clock + 1.5);
            tx.wake_after(std::time::Duration::from_millis(1550));
        });
        actions = actions.child(copy);
    }
    let close = button::icon_button(
        tk,
        "ca-insp-close",
        Variant::Ghost,
        tk.r(2.0),
        &I::X,
        tk.r(0.875),
        t("chainAnalysis:workbench.clearSelection"),
    )
    .on_press(move |a: &mut App, tx: &mut Tx| {
        let s = st(a);
        s.sel = None;
        if let Some(y) = s.inspector_return.take()
            && stacked
        {
            tx.scroll_to_instant("app-main", 0., y);
        }
    });
    c = c.child(
        row()
            .w_full()
            .gap(tk.r(0.5))
            .items_start()
            .justify_between()
            .child(
                text(heading)
                    .font(tk.tsm(600.0))
                    .color(tk.fg)
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0)
                    .role("heading")
                    .level(2),
            )
            .child(actions.child(close)),
    );
    if let Some(n) = node {
        let busy = super::running(app);
        if n.amount_msat.is_some() {
            c = c.child(
                sensitive(
                    n.display_amount(hide),
                    tk.tlg(400.0).mono().tracking(-0.45),
                    tk.fg,
                    hide,
                )
                .mt(tk.r(0.25)),
            );
        }
        let back = button(
            tk,
            "ca-insp-back",
            Variant::Outline,
            Size::Sm,
            Some(&I::ARROW_DOWN_LEFT),
            &t("chainAnalysis:backward"),
            !busy,
        );
        let fwd = button(
            tk,
            "ca-insp-fwd",
            Variant::Outline,
            Size::Sm,
            Some(&I::ARROW_UP_RIGHT),
            &t("chainAnalysis:forward"),
            !busy,
        );
        let subject = n.id.clone();
        let target = button::button_trailing(
            tk,
            "ca-insp-target",
            Variant::Ghost,
            Size::Sm,
            None,
            &t("chainAnalysis:setTarget"),
            &I::CHEVRON_RIGHT,
            true,
        )
        .w_full()
        .on_press(move |a: &mut App| {
            let q = &mut st(a).query;
            q.mode = "path".into();
            q.target = Some(subject.clone());
            super::sync_edits(a);
        });
        c = c.child(
            col()
                .w_full()
                .my(tk.r(1.0))
                .gap(tk.r(0.5))
                .child(
                    row()
                        .w_full()
                        .gap(tk.r(0.5))
                        .child(if busy {
                            back.grow(1.0)
                        } else {
                            back.grow(1.0)
                                .on_press(|a: &mut App| super::trace(a, "backward"))
                        })
                        .child(if busy {
                            fwd.grow(1.0)
                        } else {
                            fwd.grow(1.0)
                                .on_press(|a: &mut App| super::trace(a, "forward"))
                        }),
                )
                .child(target),
        );
        if let Some(links) = neighbors(app, tk, r, &n.id) {
            c = c.child(links.mb(tk.r(1.0)));
        }
        let status = n.status.as_ref().map(|s| translated_status(s));
        let mut facts = vec![
            fact(
                tk,
                &t("chainAnalysis:kind"),
                &json!(kit::node_kind(&n.kind)),
            ),
            fact(
                tk,
                &t("chainAnalysis:network"),
                &json!(format!("{} / {}", n.chain, n.network)),
            ),
            fact(tk, &t("chainAnalysis:status"), &json!(status)),
        ];
        if !hide {
            facts.extend([
                fact(tk, &t("chainAnalysis:id"), &json!(n.id)),
                fact(tk, &t("chainAnalysis:txid"), &json!(n.txid)),
                fact(tk, &t("chainAnalysis:outpoint"), &json!(n.outpoint)),
                n.address.as_deref().map(|address| {
                    fact_value(
                        tk,
                        &t("chainAnalysis:address"),
                        crate::ui::address::text(address),
                    )
                }),
                fact(tk, &t("chainAnalysis:wallets"), &json!(n.wallet_ids)),
            ]);
        }
        c = c.child(
            col()
                .w_full()
                .gap(tk.r(0.75))
                .children(facts.into_iter().flatten()),
        );
        let key = if hide {
            r.private_ref(&n.id)
        } else {
            n.id.clone()
        };
        c = c.child(kit::evidence(
            tk,
            app,
            &format!("ev-node-{key}"),
            &n.evidence,
            None,
        ));
        if let Some(f) = r.features(&n.id) {
            c = c.child(features(app, tk, &format!("feat-{key}"), f).mt(tk.r(1.25)));
        }
    }
    if let Some(e) = edge {
        let mut facts: Vec<El> = [
            fact(
                tk,
                &t("chainAnalysis:kind"),
                &json!(kit::edge_kind(&e.kind)),
            ),
            fact(
                tk,
                &t("chainAnalysis:showEvidence"),
                &json!(e.evidence_level),
            ),
            fact(
                tk,
                &t("chainAnalysis:status"),
                &json!(translated_status(e.status.as_deref().unwrap_or("unknown"))),
            ),
            Some(fact_text(
                tk,
                &t("chainAnalysis:amount"),
                if hide {
                    crate::theme::MASK.to_owned()
                } else {
                    model::format_amount(e.amount_msat.as_deref(), e.asset.as_deref())
                },
            )),
        ]
        .into_iter()
        .flatten()
        .collect();
        for (k, to) in [("from", e.source.clone()), ("to", e.target.clone())] {
            let id = if hide { r.private_ref(&to) } else { to.clone() };
            facts.push(
                col()
                    .gap(tk.r(0.25))
                    .child(kit::detail_key(tk, &t(&format!("chainAnalysis:{k}"))))
                    .child(
                        kit::underlined(&id, tk.txs(400.0).mono(), tk.fg)
                            .wrap_anywhere()
                            .key(format!("ca-insp-{k}"))
                            .role("button")
                            .label(id.clone())
                            .focusable(true)
                            .on_press(move |a: &mut App| super::select(a, Sel::node(to.clone()))),
                    ),
            );
        }
        c = c.child(col().w_full().mt(tk.r(1.0)).gap(tk.r(0.75)).children(facts));
        c = c.child(kit::evidence(
            tk,
            app,
            &if hide {
                "ev-edge-hidden".to_owned()
            } else {
                format!("ev-edge-{}", e.id)
            },
            &e.evidence,
            None,
        ));
    }
    // Graph and Flow can put the same selection on different sides of
    // the layout breakpoint. Rune keeps the outer scroll target mounted.
    let details = c
        .key(if stacked {
            "ca-insp-below"
        } else {
            "ca-insp-side"
        })
        .on_mount(move |a: &mut App, tx| {
            st(a).inspector_return = None;
            if stacked {
                tx.read_scroll_offset("app-main", |a: &mut App, pos, tx| {
                    let Some(pos) = pos else { return };
                    st(a).inspector_return = Some(pos.offset[1]);
                    if pos.viewport[1] < HEIGHT {
                        // Align the top so the close button stays reachable.
                        tx.scroll_key_to("ca-inspector", 0.);
                    } else {
                        tx.scroll_into_view_in("app-main", "ca-inspector");
                    }
                });
            }
        })
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        });
    Some(
        (if stacked {
            col().w_full()
        } else {
            col().w(WIDTH)
        })
        .key("ca-inspector")
        .h(HEIGHT)
        .child(details),
    )
}

/// Jump within this result. Only the explicit trace actions run a new query.
fn neighbors(app: &App, tk: &Tk, r: &model::AResult, id: &str) -> Option<El> {
    let links: Vec<_> = r
        .edges
        .iter()
        .enumerate()
        .filter_map(|(i, edge)| {
            let (direction, other) = if edge.source == id {
                ("to", &edge.target)
            } else if edge.target == id {
                ("from", &edge.source)
            } else {
                return None;
            };
            Some((i, edge, direction, r.node(other)?))
        })
        .collect();
    if links.is_empty() {
        return None;
    }
    let mut list = col().w_full().gap(tk.r(0.25));
    let title = kit::detail_key(
        tk,
        &format!("{} ({})", t("chainAnalysis:graph.connections"), links.len()),
    );
    if links.len() > 3 {
        let key = if app.prefs.hide_sensitive() {
            format!("ca-links-{}", r.private_ref(id))
        } else {
            format!("ca-links-{id}")
        };
        list = list.child(kit::summary(tk, app, &key, title, [0., 4.]));
        if !kit::is_open(app, &key) {
            return Some(list);
        }
    } else {
        list = list.child(title);
    }
    for (i, edge, direction, node) in links {
        let relation = kit::edge_kind(&edge.kind);
        let mut info = format!("{} · {relation}", t(&format!("chainAnalysis:{direction}")));
        if let Some(status @ ("stale" | "conflicting" | "missing")) = edge.status.as_deref() {
            info.push_str(&format!(" · {}", translated_status(status)));
        }
        let target = node.id.clone();
        let (identity, caption) = if app.prefs.hide_sensitive() {
            let id = r.private_ref(&target);
            (id.clone(), id)
        } else {
            (node.identity().to_owned(), model::node_caption(node, 26))
        };
        list = list.child(
            col()
                .key(if app.prefs.hide_sensitive() {
                    format!("ca-link-#{i}")
                } else {
                    format!("ca-link-{}", edge.id)
                })
                .role("button")
                .focusable(true)
                .cursor(rune::Cursor::Pointer)
                .label(format!("{info} · {identity}"))
                .py(tk.r(0.25))
                .w_full()
                .child(text(info).font(tk.txs(400.)).color(tk.muted_fg).wrap())
                .child(
                    kit::underlined(&caption, tk.txs(500.).mono(), tk.fg)
                        .single_line()
                        .truncate(),
                )
                .on_press(move |a: &mut App| super::select(a, Sel::node(target.clone()))),
        );
    }
    Some(list)
}

/// `observationStatus.<status>`, or the status itself.
pub fn translated_status(s: &str) -> String {
    let k = format!("chainAnalysis:observationStatus.{s}");
    if crate::i18n::has(&k) {
        t(&k)
    } else {
        s.to_owned()
    }
}

/// `FeatureDetails`: each feature a disclosure of its value and assumptions.
pub fn features(app: &App, tk: &Tk, k: &str, snapshot: &Value) -> El {
    let s = |key: &str| {
        snapshot
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let mut list = col()
        .w_full()
        .radius(tk.r(0.5))
        .border(1.0, tk.border)
        .border_layout();
    let rows = snapshot
        .get("features")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for (i, f) in rows.iter().enumerate() {
        let code = f.get("code").and_then(Value::as_str).unwrap_or("");
        let key = format!("{k}-{code}");
        let open = kit::is_open(app, &key);
        let summary = kit::summary(
            tk,
            app,
            &key,
            row()
                .gap(tk.r(0.75))
                .child(
                    text(code.replace('_', " "))
                        .font(tk.txs(500.0))
                        .color(tk.fg),
                )
                .child(
                    text(
                        f.get("availability")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                    )
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg),
                ),
            [12.0, 12.0],
        );
        let mut item = col().w_full().child(summary);
        if i > 0 {
            item = item.border_sides([1.0, 0.0, 0.0, 0.0], tk.border);
        }
        if open {
            // Feature payloads can contain exact amounts and fees at any depth.
            let value = if app.prefs.hide_sensitive() {
                text(t("common:state.hidden"))
                    .font(tk.txs(400.0))
                    .color(tk.muted_fg)
            } else {
                kit::structured(tk, f.get("value").unwrap_or(&Value::Null), 0)
            };
            let mut body = col()
                .px(tk.r(0.75))
                .pb(tk.r(0.75))
                .gap(tk.r(0.5))
                .child(value);
            if let Some(l) = kit::code_list(
                tk,
                &t("chainAnalysis:entropyPanel.assumptions"),
                f.get("assumptions"),
            ) {
                body = body.child(l);
            }
            item = item.child(body);
        }
        list = list.child(item);
    }
    let mut c = col()
        .w_full()
        .gap(tk.r(0.75))
        .child(
            text(t("chainAnalysis:workbench.features"))
                .font(tk.tsm(500.0))
                .color(tk.fg)
                .role("heading")
                .level(3),
        )
        .child(
            text(format!("{} · {}", s("extractor_version"), s("source")))
                .font(tk.t3xs(400.0))
                .color(tk.muted_fg),
        )
        .child(list);
    if let Some(l) = kit::code_list(
        tk,
        &t("chainAnalysis:entropyPanel.limitations"),
        snapshot.get("limitations"),
    ) {
        c = c.child(l);
    }
    c
}

#[test]
fn expanded_chain_details_follow_privacy_changes() {
    use crate::app::Privacy;
    let size = (620., 800.);
    let mut rt = rune::App::new(rune::AppSpec::new(
        "chain-details",
        size,
        crate::app::tests::quiet_app,
        |app: &App, _| {
            let tk = app.tk();
            let data = json!({"features":[{"code":"fee_rate","value":{"fee_sats":914237}}]});
            col()
                .w_full()
                .child(features(app, &tk, "feat", &data))
                .child(kit::evidence(
                    &tk,
                    app,
                    "ev",
                    &json!({"amount_msat":"125963021"}),
                    None,
                ))
        },
    ))
    .headless_runtime(size, rune::Env::new(true, 1.));
    rt.frame(1. / 60.);
    rt.click("feat-fee_rate-summary");
    rt.click("ev-summary");
    for mode in [
        Privacy::Normal,
        Privacy::HideAmounts,
        Privacy::HideAll,
        Privacy::Normal,
    ] {
        rt.update(|a, _| a.prefs.privacy = mode);
        rt.frame(1. / 60.);
        let tree = rt.accessibility_json().to_string();
        let els = rt.elements();
        for value in ["914237", "125963021"] {
            assert_eq!(tree.contains(value), mode == Privacy::Normal);
            assert_eq!(
                els.iter()
                    .any(|e| e.text.as_deref().is_some_and(|s| s.contains(value))),
                mode == Privacy::Normal
            );
        }
    }
}
