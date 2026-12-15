//! Run with `cargo test --locked --release large_book_interactions -- --ignored --nocapture`.
//! Set `KASSIBER_BENCH_HZ` to change the simulated 120 Hz tick. The benchmark excludes
//! GPU presentation and daemon I/O. It times full Rune frames and isolated operations
//! separately. Snapshot delivery reports both UI time and elapsed time including the worker.

use crate::app::{
    App,
    tests::{answer, inject, quiet_app},
};
use crate::overview::grid::model::{Size, WidgetId};
use crate::transactions::model::{Dir, SortKey};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

// Account separately for the UI's two short polls and the elapsed worker time.
fn deliver(a: &mut App) -> Duration {
    let (wake, ready) = std::sync::mpsc::channel();
    a.set_waker(std::sync::Arc::new(move || {
        let _ = wake.send(());
    }));
    let start = Instant::now();
    a.pump();
    let dispatch = start.elapsed();
    ready.recv_timeout(Duration::from_secs(10)).unwrap();
    let finish = Instant::now();
    a.pump();
    dispatch + finish.elapsed()
}

fn sample(kind: &str, label: &str, mut work: impl FnMut(usize)) {
    let mut times = Vec::with_capacity(40);
    for i in 0..45 {
        let start = Instant::now();
        work(i);
        if i >= 5 {
            times.push(start.elapsed());
        }
    }
    times.sort_unstable();
    eprintln!(
        "[{kind}] {label}  median {:?}  p95 {:?}",
        times[19], times[37]
    );
}

/// Builds a realistic diverse synthetic book: 80 wallets (On-chain, Lightning, Liquid, Exchange,
/// BTCPay, plus archived), ~1,600-day portfolio series with missing-rate gaps, and 10,000 diverse
/// activity transactions.
fn build_synthetic_book() -> (Value, Value, Vec<Value>) {
    let accounts = [
        "Cold Vault",
        "Daily Spend",
        "Lightning Node",
        "Liquid Reserve",
        "Kraken Exchange",
        "BTCPay Store A",
        "BTCPay Store B",
        "Savings",
    ];
    let counters = [
        "Deposit",
        "Bitrefill",
        "Kraken Withdrawal",
        "Lightning Routing",
        "Merchant Payout",
        "Hardware Sweep",
        "Salary DCA",
        "Coffee Shop",
    ];
    let tx_types = ["Receive", "Send", "Transfer", "Swap", "Fee"];

    let mut connections = Vec::with_capacity(80);
    for i in 0..80 {
        let archived = i >= 72;
        let (kind, chain, asset) = match i % 6 {
            0 => ("descriptor", "bitcoin", "BTC"),
            1 => ("lnd", "bitcoin", "LN-BTC"),
            2 => ("descriptor", "liquid", "LBTC"),
            3 => ("kraken", "bitcoin", "BTC"),
            4 => ("btcpay", "bitcoin", "BTC"),
            _ => ("xpub", "bitcoin", "BTC"),
        };
        let status = if archived {
            "synced"
        } else if i % 15 == 1 {
            "behind"
        } else if i % 23 == 2 {
            "error"
        } else {
            "synced"
        };
        connections.push(json!({
            "id": format!("w-{i:03}"),
            "label": if i < accounts.len() {
                accounts[i].to_owned()
            } else {
                format!("{kind} Vault {i}")
            },
            "kind": kind,
            "chain": chain,
            "network": "mainnet",
            "asset": asset,
            "status": status,
            "balance": if archived { 0.0 } else { 0.02 * (i as f64 + 1.0) },
            "transactionCount": if archived { 4 } else { 50 + (i * 17) % 600 },
            "deprecated": archived,
            "addresses": if kind == "descriptor" || kind == "xpub" { Some(120 + i) } else { None },
            "channels": if kind == "lnd" { Some(6 + (i % 8)) } else { None },
            "coverage": {
                "freshness_state": if status == "behind" { "behind" } else { "current" },
                "needs_action": status == "behind" || status == "error",
                "mode": if i % 5 == 0 { "manual" } else { "live" },
                "live": { "last_sync_at": "2026-04-01T10:00:00Z" },
                "covered_through": if status == "behind" { "2025-11-30" } else { "2026-04-01" }
            }
        }));
    }

    let mut portfolio_series = Vec::with_capacity(1700);
    let mut balance_series = Vec::with_capacity(120);
    let mut running_bal = 0.0_f64;
    let mut running_basis = 0.0_f64;
    let mut history = Vec::with_capacity(10_000);
    for i in 0..10_000usize {
        let day_offset = (i / 6) as i64;
        let day = crate::format::Day::from_epoch_days(19_000 + day_offset);
        let tx_type = tx_types[i % tx_types.len()];
        let signed_sat: i64 = match tx_type {
            "Receive" => 25_000 + ((i % 19) as i64) * 1_000,
            "Send" => -(8_000 + ((i % 11) as i64) * 500),
            "Transfer" => 0,
            "Swap" => 12_000,
            _ => -1_500,
        };
        let fee_sat = if i % 4 == 0 { 450 } else { 0 };
        running_bal = (running_bal + signed_sat as f64 / 1e8).max(0.01);
        let rate = 35_000.0 + (day_offset as f64) * 32.0 + ((i % 31) as f64) * 140.0;
        let priced = i % 29 != 0;
        let eur = priced.then(|| (signed_sat as f64 / 1e8) * rate);
        if signed_sat > 0 {
            running_basis += (signed_sat as f64 / 1e8) * rate;
        }
        let account = accounts[i % accounts.len()];
        let counter = counters[(i * 3) % counters.len()];
        let mut row = json!({
            "id": format!("tx{i}"),
            "externalId": format!("{i:064x}"),
            "date": format!("{} 12:{:02}", day.iso(), (i % 6) * 8),
            "account": account,
            "counter": counter,
            "type": tx_type,
            "asset": if i % 9 == 0 { "LBTC" } else { "BTC" },
            "amountSat": signed_sat,
            "feeSat": fee_sat,
            "balanceBtc": running_bal,
            "costBasisEur": running_basis,
            "conf": if i % 250 == 0 { 0 } else { 6 },
            "tag": if i % 5 == 0 { "dca" } else if i % 7 == 0 { "merchant" } else { "" },
            "note": if i % 13 == 0 { format!("batch settlement #{i}") } else { String::new() },
            "fiatCurrency": if i % 11 == 0 { "USD" } else { "EUR" }
        });
        if let Some(v) = eur {
            row["eur"] = json!(v);
            row["rate"] = json!(rate);
        }
        history.push(row);

        // Emit daily portfolio points with realistic gaps (every 17th day has no daily rate).
        if i % 6 == 5 && day_offset % 17 != 0 {
            portfolio_series.push(json!({
                "date": day.iso(),
                "balanceBtc": running_bal,
                "valueEur": running_bal * rate,
                "costBasisEur": running_basis,
                "priceEur": rate
            }));
            if portfolio_series.len() % 14 == 0 {
                balance_series.push(running_bal);
            }
        }
    }

    let groups = json!({
        "summary": { "backends": 2 },
        "groups": [
            {
                "key": "store-cafe",
                "backend": "btcpay-eu",
                "store_id": "store-cafe-01",
                "label": "Vienna Cafe",
                "wallets": [
                    {"wallet_id": "w-004", "role": "mapped", "store_count": 1, "payment_methods": [{"id": "BTC", "settlement": "btc_onchain"}]},
                    {"wallet_id": "w-010", "role": "wallet_source", "store_count": 2, "payment_methods": [{"id": "BTC-LN", "settlement": "lightning"}]}
                ],
                "records_only": [{"id": "BTC-LNURL", "settlement": "lnurl"}]
            },
            {
                "key": "store-online",
                "backend": "btcpay-us",
                "store_id": "store-web-02",
                "label": "Online Shop",
                "wallets": [
                    {"wallet_id": "w-010", "role": "mapped", "store_count": 2, "payment_methods": [{"id": "BTC-LN", "settlement": "lightning"}]},
                    {"wallet_id": "w-016", "role": "mapped", "store_count": 1, "payment_methods": [{"id": "BTC", "settlement": "btc_onchain"}]}
                ],
                "records_only": []
            }
        ]
    });

    let snapshot = json!({
        "priceEur": 88_500.0,
        "priceUsd": 96_000.0,
        "marketRate": {
            "fiatCurrency": "EUR",
            "pair": "BTC/EUR",
            "rate": 88_500.0,
            "source": "synthetic"
        },
        "fiat": {
            "fiatCurrency": "EUR",
            "eurBalance": running_bal * 88_500.0,
            "eurCostBasis": running_basis,
            "eurUnrealized": running_bal * 88_500.0 - running_basis,
            "eurRealizedYTD": 12_450.0,
            "completeness": {
                "state": "complete",
                "costBasisComplete": true,
                "quarantineCount": 0,
                "missingPriceCount": 0,
                "marketRateMissing": false
            }
        },
        "balanceSummary": {
            "totalBtc": running_bal,
            "source": "mixed",
            "needsJournals": false,
            "quarantines": 0
        },
        "taxFreeBalance": {
            "status": "current",
            "taxFreeQuantitySats": (running_bal * 0.65 * 1e8) as u64,
            "taxableQuantitySats": (running_bal * 0.35 * 1e8) as u64,
            "wallets": [
                {"walletId": "w-000", "hasTaxFreeBalance": true},
                {"walletId": "w-006", "hasTaxFreeBalance": true},
                {"walletId": "w-012", "hasTaxFreeBalance": true}
            ]
        },
        "connections": connections,
        "balanceSeries": balance_series,
        "portfolioSeries": portfolio_series,
        "txs": &history[..40],
        "activityTxs": history
    });

    (snapshot, groups, history)
}

#[test]
#[ignore = "manual CPU benchmark on synthetic history"]
fn large_book_interactions() {
    // A simulated display tick controls animation progress, not the measured CPU time.
    let hz = std::env::var("KASSIBER_BENCH_HZ").map_or(120, |s| s.parse::<u16>().unwrap());
    assert!(hz > 0);
    let dt = 1.0 / f64::from(hz);
    eprintln!("Headless frame step: {hz} Hz");
    let size = (1440.0, 900.0);
    let setup = Instant::now();
    let app = rune::App::new(rune::AppSpec::<App> {
        fonts: crate::FONTS,
        families: (crate::sans_stack(), crate::MONO),
        poll: Some(crate::poll),
        ..rune::AppSpec::new("Kassiber", size, quiet_app, crate::view)
    });
    let mut rt = app.headless_runtime(size, rune::Env::new(true, 1.0));
    eprintln!("[isolated-op] Headless setup {:?}", setup.elapsed());

    let (snapshot_data, groups_data, history) = build_synthetic_book();
    let kind = "ui.overview.snapshot";
    {
        let a = &mut rt.state;
        a.onboarding.identity = Some(crate::onboarding::model::Identity {
            name: "Test".into(),
            ..Default::default()
        });
        a.navigate("/overview");
        a.chart.set_period(crate::chart::Period::All);
        a.chart.set_inc_min(0.0);
        a.ov.now_override = Some(1_790_000_000.0);
        let id = inject(a, kind, "app.overview");
        answer(a, &id, kind, snapshot_data.clone());
        let start = Instant::now();
        let ui = deliver(a);
        eprintln!(
            "[async-delivery] Snapshot delivery (10k txs, 80 wallets, 1.6k daily pts)  ui-thread {ui:?}  total-wall {:?}",
            start.elapsed()
        );
        assert_eq!(a.snapshot().unwrap().activity_txs.len(), history.len());
    }

    // ---- Overview + Palette comparable & extended cases ----
    let frames = |rt: &mut rune::Runtime<App>, label, flows, queries: Option<[&str; 2]>| {
        rt.update(|a, _| {
            if flows {
                a.ov.layout.add(WidgetId::Flows, Size::Medium);
            }
            if queries.is_some() && a.shell.popup != Some(crate::shell::Popup::Search) {
                a.shell.toggle(crate::shell::Popup::Search);
            }
        });
        sample("frame", label, |i| {
            let start = Instant::now();
            rt.update(|a, _| {
                if let Some(queries) = queries {
                    a.shell.search = rune::TextEdit::new(queries[i % 2]);
                } else {
                    a.chart.hover[0] = Some(i % 30);
                }
            });
            rt.frame(dt);
            if i == 0 {
                eprintln!("[frame] {label} first frame {:?}", start.elapsed());
            }
        });
        assert!(crate::shell::crash::current().is_none());
        assert!(rt.find("chart-plot").is_some());
        if queries.is_some() {
            assert!(rt.find("sh-search-input").is_some());
        }
    };
    frames(&mut rt, "Overview hover", false, None);
    frames(&mut rt, "Overview hover with Flows", true, None);
    rt.update(|a, _| {
        a.ov.layout.add(WidgetId::Age, Size::Medium);
        a.ov.layout.add(WidgetId::Holdings, Size::Medium);
    });
    frames(
        &mut rt,
        "Overview hover (Chart+Flows+Age+Holdings)",
        false,
        None,
    );

    frames(
        &mut rt,
        "Search with Flows, common prefix",
        false,
        Some(["dep", "depo"]),
    );
    frames(
        &mut rt,
        "Search with Flows, full scan",
        false,
        Some(["savings", "absent"]),
    );
    frames(&mut rt, "Search, one character", false, Some(["a", "e"]));

    // Broad query with keyboard navigation (Down/Up) and hover moves on unchanged query.
    rt.update(|a, _| {
        a.shell.search = rune::TextEdit::new("e");
        a.shell.search_sel = 0;
    });
    rt.frame(dt);
    sample("frame", "Palette broad query hover + keyboard nav", |i| {
        rt.update(|a, tx| {
            if i % 2 == 0 {
                a.shell.search_sel = (i / 2) % 25;
            } else {
                let ev = rune::KeyEvent {
                    key: if i % 4 == 1 {
                        rune::Key::Down
                    } else {
                        rune::Key::Up
                    },
                    mods: Default::default(),
                };
                crate::shell::on_key(a, &ev, tx);
            }
        });
        rt.frame(dt);
    });
    // Non-best-case full-scan search (no early 8-prefix exit).
    frames(
        &mut rt,
        "Palette non-best-case full-scan miss",
        false,
        Some(["zznomatch1", "zznomatch2"]),
    );
    rt.update(|a, _| a.shell.close_popups());

    // ---- Chart range, pan and idle ----
    sample("frame", "Chart range switch", |i| {
        rt.update(|a, _| {
            a.chart
                .set_period([crate::chart::Period::Y1, crate::chart::Period::All][i % 2])
        });
        rt.frame(dt);
    });
    assert!(crate::shell::crash::current().is_none());
    sample("frame", "Chart 30D to all and back", |i| {
        let start = Instant::now();
        rt.update(|a, _| {
            a.chart
                .set_period([crate::chart::Period::D30, crate::chart::Period::All][i % 2])
        });
        rt.frame(dt);
        if i < 2 {
            eprintln!(
                "[frame] Switch to {:?} {:?}",
                rt.state.chart.period,
                start.elapsed()
            );
        }
    });
    assert!(crate::shell::crash::current().is_none());
    rt.update(|a, _| a.chart.set_period(crate::chart::Period::Y1));
    rt.frame(dt);
    sample("frame", "Chart pan", |i| {
        rt.update(|a, _| crate::chart::pan_sample(&mut a.chart, i));
        rt.frame(dt);
    });
    rt.update(|a, _| a.chart.set_period(crate::chart::Period::Y1));
    rt.frame(dt);
    assert!(crate::shell::crash::current().is_none());
    sample("frame", "Idle Overview", |_| {
        rt.frame(dt);
    });

    // ---- Transactions: sort, filter, expanded scroll and appends ----
    let shuffled: Vec<_> = (0..history.len())
        .map(|i| &history[i * 7919 % history.len()])
        .collect();
    rt.state.txs.queue.push_back((Some(String::new()), false));
    crate::transactions::on_reply(
        &mut rt.state,
        "txs.list",
        &page_reply(json!({"txs": shuffled})),
    );
    let txs = &mut rt.state.txs;
    assert_eq!(txs.rows.len(), history.len());
    txs.filters.sort = Some((SortKey::Date, Dir::Asc));
    sample("isolated-op", "Date sort (10k rows)", |_| {
        txs.refilter(false)
    });
    txs.filters.sort = None;
    txs.filters.txids = (0..100).map(|i| format!("tx{i}")).collect();
    sample("isolated-op", "Filter 100 IDs in memory", |_| {
        txs.refilter(false)
    });
    assert_eq!(txs.filtered.len(), 100);

    rt.update(|a, _| {
        a.navigate("/transactions");
        a.txs.filters = Default::default();
        a.txs.list = crate::transactions::ListState::Ready;
        a.txs.dash = Some(Default::default());
        a.txs.expanded = true;
        a.txs.refilter(false);
    });
    for _ in 0..3 {
        rt.frame(dt);
    }
    assert!(rt.find("txs-scroll").is_some());
    sample("frame", "Scroll 120px (expanded Transactions)", |i| {
        rt.update(|_, tx| tx.scroll_to_instant("txs-scroll", 0.0, (i + 1) as f32 * 120.0));
        rt.frame(dt);
    });
    assert!(rt.scroll_offset_f64("txs-scroll").unwrap().1 > 4000.);

    // In-order appends should reuse the visible prefix.
    rt.update(|a, _| {
        a.txs.filters.sort = Some((SortKey::Date, Dir::Asc));
        a.txs.refilter(false);
    });
    rt.frame(dt);
    rt.state.txs.queue.clear();
    let sorted_pages: Vec<_> = (0..45)
        .map(|p| {
            let mut page = history[..100].to_vec();
            for (i, row) in page.iter_mut().enumerate() {
                let day =
                    crate::format::Day::from_epoch_days(24_000 + (p as i64) * 2 + (i / 50) as i64);
                row["id"] = json!(format!("spage{p}-{i}"));
                row["date"] = json!(format!("{} 12:{:02}", day.iso(), i % 60));
                row["conf"] = json!(if i % 3 == 0 { 0 } else { 6 });
            }
            page_reply(json!({"txs": page}))
        })
        .collect();
    let v_before_sorted = rt.state.txs.order_version;
    sample(
        "frame",
        "Append 100 rows + frame (Date Asc, in-order)",
        |i| {
            rt.update(|a, _| {
                a.txs.queue.push_back((Some(a.txs.list_key.clone()), true));
                crate::transactions::on_reply(a, "txs.list", &sorted_pages[i]);
            });
            rt.frame(dt);
        },
    );
    assert_eq!(
        rt.state.txs.order_version, v_before_sorted,
        "in-order sorted appends preserve virtual prefix keys"
    );

    rt.update(|a, _| a.txs.expanded = false);
    assert!(crate::shell::crash::current().is_none());

    // ---- Wallets list, store groups, sort & scroll ----
    rt.update(|a, _| {
        *a.wallets.list.groups_mut() = Some(groups_data.clone());
        a.wallets.list.group_by_store = true;
        a.wallets.list.groups_generation = Some(a.book_generation);
        a.navigate("/connections");
    });
    for _ in 0..3 {
        rt.frame(dt);
    }
    assert!(rt.find("wallets-group-store-cafe").is_some());
    sample("frame", "Wallets list scroll (80 wallets)", |i| {
        rt.update(|_, tx| tx.scroll_to_instant("app-main", 0.0, (i + 1) as f32 * 48.0));
        rt.frame(dt);
    });
    sample(
        "frame",
        "Wallets list sort toggle (Label <-> Balance)",
        |i| {
            rt.update(|a, _| {
                a.wallets.list.sort = Some(if i % 2 == 0 {
                    (crate::wallets::list::SortKey::Label, true)
                } else {
                    (crate::wallets::list::SortKey::Balance, false)
                });
            });
            rt.frame(dt);
        },
    );
    // ---- Assistant: 50-turn thread + long active streaming Markdown with tables & code ----
    use crate::assistant::model::{Msg, MsgStatus, Role};
    rt.update(|a, _| {
        a.prefs.ai_features = true;
        a.navigate("/assistant");
        a.assistant.synthetic = true;
        for i in 0..50 {
            a.assistant.messages.push(Msg::new(
                format!("q{i}"),
                Role::User,
                format!("What changed in month {i}?"),
            ));
            a.assistant.messages.push(Msg::new(
                format!("a{i}"),
                Role::Assistant,
                format!(
                    "## Summary {i}\n\nHere is the **monthly** activity for your accounts.\n\n|Wallet|Entries|\n|---|---:|\n|Savings|12|\n|Daily|42|\n\n- Review deposits\n- Check the [transactions](/transactions)"
                ),
            ));
        }
        a.assistant.messages.last_mut().unwrap().status = MsgStatus::Streaming;
    });
    sample("frame", "Assistant updates, 50 turns", |_| {
        rt.update(|a, _| {
            a.assistant
                .messages
                .last_mut()
                .unwrap()
                .content
                .push_str(" next")
        });
        rt.frame(dt);
    });
    assert!(rt.find("asst-thread-page").is_some());
    assert!(rt.find("asst-msg-a49").is_some());

    // Long active streaming Markdown: 20 prior sections + 30-row table + growing tail.
    let mut long_md = String::new();
    for s in 0..12 {
        long_md.push_str(&format!(
            "## Section {s}\n\nParagraph {s} reviewing **taxable** events and [reports](/reports).\n\n```text\nlot-{s}: 0.12500000 BTC @ 82,400 EUR\n```\n\n"
        ));
    }
    long_md.push_str(
        "| Date | Wallet | Type | Amount | Value (EUR) |\n| --- | --- | --- | ---: | ---: |\n",
    );
    for r in 0..30 {
        long_md.push_str(&format!(
            "| 2025-{:02}-{:02} | Cold Vault | Receive | 0.05000000 BTC | 4,425.00 |\n",
            (r % 12) + 1,
            (r % 28) + 1
        ));
    }
    long_md.push_str("\n### Ongoing analysis\n\nStreaming tokens:");
    rt.update(|a, _| {
        let mut msg = Msg::new("a-long", Role::Assistant, long_md);
        msg.status = MsgStatus::Streaming;
        a.assistant.messages.push(msg);
    });
    rt.frame(dt);
    sample("frame", "Assistant long active Markdown stream", |i| {
        rt.update(|a, _| {
            let content = &mut a.assistant.messages.last_mut().unwrap().content;
            if i % 8 == 7 {
                content.push_str(&format!("\n\n- Checkpoint item {i} verified."));
            } else {
                content.push_str(" token");
            }
        });
        rt.frame(dt);
    });
    assert!(crate::shell::crash::current().is_none());

    // ---- Preference persistence with disposable tempdir ----
    let dir = tempfile::tempdir().unwrap();
    let prefs_path = dir.path().join("prefs.json");
    let mut p_app = quiet_app();
    p_app.persist = crate::persist::test_store(prefs_path.clone());
    let mut tx = rune::Tx::default();
    crate::persist::poll(&mut p_app, &mut tx);
    crate::persist::flush(&mut p_app);
    sample("isolated-op", "Persist poll (steady frames)", |_| {
        p_app.clock += dt;
        crate::persist::poll(&mut p_app, &mut tx);
    });
    sample(
        "isolated-op",
        "Persist poll (edit + debounce + save)",
        |i| {
            p_app.prefs.nav_collapsed = i % 2 == 0;
            crate::persist::poll(&mut p_app, &mut tx);
            p_app.clock += 0.5;
            crate::persist::poll(&mut p_app, &mut tx);
            crate::persist::flush(&mut p_app);
        },
    );
    assert!(prefs_path.exists());
}

fn page_reply(data: serde_json::Value) -> crate::app::Reply {
    crate::app::Reply {
        kind: "ui.transactions.list".into(),
        data,
        error: None,
        error_detail: Default::default(),
        elapsed: Default::default(),
    }
}
