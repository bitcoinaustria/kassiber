//! Headless scenes for the detail panel's network and data-source states (`txd-*`). Each opens a
//! demo row and, where the demo book cannot produce the state without network, sets it
//! synthetically: nothing here presses a network control or sends a lookup. Scenes marked
//! SYNTHETIC replace a read's reply or put a fabricated lookup reply into the graph cache.

use std::rc::Rc;

use serde_json::{Value, json};

use super::graph::{self, Entry, Payload};
use crate::app::{App, Reply};

use crate::app::Scene;

/// A demo-book row by fixture name (`parity/fixtures.json`: `partial`, `full`, `graphless`,
/// `liquid`, `multi`, `fanout`, `swap`, …; each entry says what the row exercises).
fn fx(name: &str) -> &'static str {
    crate::fixtures::id(name)
}

fn shell_reads_ready(a: &App) -> bool {
    a.read("ui.network.offline").is_some() && a.read("ui.backends.settings.list").is_some()
}

/// Opens `id` with the technical details unfolded, the shell's local reads in.
fn open(a: &mut App, id: &str) {
    super::pump_until(a, shell_reads_ready);
    super::open(a, id, "details");
    super::settle(a);
    a.graph.details_open = true;
}

fn set_read(a: &mut App, kind: &str, data: Value) {
    a.reads.insert(
        kind.into(),
        Reply {
            kind: kind.into(),
            data,
            error: None,
            error_detail: Value::Null,
            elapsed: std::time::Duration::ZERO,
        },
    );
}

/// The Tax tab with a disposal's cost unfolded (a local read).
fn explain(a: &mut App) {
    super::pump_until(a, shell_reads_ready);
    super::open(a, fx("full"), "tax");
    super::settle(a);
    super::actions::toggle_explanation(a, "cost");
    super::pump_until(a, |a| {
        a.detail.open.as_ref().is_some_and(|o| {
            o.explain
                .iter()
                .all(|(_, l)| !matches!(l, crate::app::Load::Loading))
        })
    });
}

/// SYNTHETIC: the same disposal drawn from 230 acquisitions over eight months.
fn explain_many(a: &mut App) {
    explain(a);
    let Some(o) = a.detail.open.as_mut() else {
        return;
    };
    for (_, load) in &mut o.explain {
        if let crate::app::Load::Ready(d) = load {
            let one = d["calculation"]["fragments"][0].clone();
            let each = 749_000;
            let many: Vec<Value> = (0..230)
                .map(|i| {
                    let mut f = one.clone();
                    f["quantity_msat_exact"] = json!(each.to_string());
                    f["lot"]["occurred_at"] = json!(format!(
                        "2024-{:02}-{:02}T12:00:00Z",
                        1 + i / 30,
                        1 + i % 28
                    ));
                    f["lot"]["spot_price_exact"] = json!((40_000 + i * 97).to_string());
                    f["lot"]["inherited_basis"] = Value::Null;
                    f
                })
                .collect();
            d["calculation"]["fragments"] = json!(many);
        }
    }
    o.explain_open.push("2024-03".into());
}

/// SYNTHETIC: offline mode off (the preview's isolated preference keeps it on).
fn online(a: &mut App) {
    set_read(
        a,
        "ui.network.offline",
        json!({"offline": false, "environment_blocked": false}),
    );
}

fn local(a: &App, id: &str) -> Option<Rc<Payload>> {
    match a.graph.entry(id, false) {
        Some(Entry::Ready(p)) => Some(p.clone()),
        _ => None,
    }
}

/// SYNTHETIC: the user approved the lookup for `id` and its reply is `entry`.
fn lookup_reply(a: &mut App, id: &str, entry: Entry) {
    graph::scene_lookup(a, id, entry);
}

/// The partial graph with every input amount filled in, as a successful lookup returns it.
fn completed(p: &Payload) -> Payload {
    let mut q = p.clone();
    // Outputs plus a 1 470 sat fee, spread over the inputs.
    let out: f64 = p.outputs.iter().filter_map(|n| n.value_sats).sum();
    let each = ((out + 1_470.0) / p.inputs.len().max(1) as f64).round();
    for n in &mut q.inputs {
        n.value_state = Some("known".into());
        n.value_sats = Some(each);
        n.value_btc = Some(each / 1e8);
    }
    q.support_level = "full".into();
    q.unsupported_reason = None;
    q.warnings.clear();
    q
}

fn with_warning(p: &Payload, code: &str, message: &str) -> Payload {
    let mut q = p.clone();
    q.warnings.push(graph::Warning {
        code: code.into(),
        level: Some("warning".into()),
        message: message.into(),
    });
    q
}

/// SYNTHETIC: one side of a refund as the core names it.
fn party(id: &str, name: &str, at: &str, worth: f64, counted: bool) -> serde_json::Value {
    json!({"id": id, "description": name, "counterparty": "", "wallet": "Shop · BTCPay",
        "occurred_at": at, "fiat_currency": "EUR", "fiat_value": worth, "counted": counted})
}

/// SYNTHETIC: a sent payment recorded as a refund of `sales`, with the payment list if asked.
fn refund(a: &mut App, sales: serde_json::Value, options: Option<serde_json::Value>) {
    super::scene_open(a, "tax", |t| t.amount_sat < 0.0 && !t.internal);
    let Some(o) = a.detail.open.as_mut() else {
        return;
    };
    if let Some(r) = o.record.as_mut() {
        r["type"] = json!("Refund");
        r["kindOverride"] = json!(super::refund::REFUND);
        r["pair"] = serde_json::Value::Null;
        r["internal"] = json!(false);
        r["asset"] = json!("BTC");
        r["amountSat"] = json!(-61_538);
        r["eur"] = json!(-48.0);
    }
    o.base.kind = Some(super::refund::REFUND.into());
    o.draft.kind = o.base.kind.clone();
    o.commercial = Some(json!({"refund": {"source": "btcpay", "sales": sales, "refunds": []}}));
    if let Some(options) = options {
        o.refund = super::refund::scene(options);
    }
}

/// SYNTHETIC: the explorer settings of a mainnet book on the built-in servers.
fn mainnet(a: &mut App) {
    if let Some(r) = a.detail.open.as_mut().and_then(|o| o.record.as_mut()) {
        r["network"] = json!("main");
    }
    set_read(
        a,
        "ui.backends.settings.list",
        json!({"summary": {"bootstrap_mode": "public"}, "backends": [
            {"name": "mempool", "display_name": "Bitcoin Austria Explorer API", "kind": "esplora", "chain": "bitcoin", "network": "main", "url": "https://mempool.bitcoin-austria.at/api", "source": "built-in default", "is_default": true, "wallet_refs": []},
            {"name": "fulcrum", "kind": "electrum", "chain": "bitcoin", "network": "main", "url": "ssl://index.bitcoin-austria.at:50002", "source": "built-in default", "is_default": false, "wallet_refs": []}
        ]}),
    );
}

#[test]
fn commercial_quote_requires_verified_evidence_and_respects_language_and_privacy() {
    use crate::{app::Privacy, i18n::Lang};
    let size = (460., 640.);
    let spec = rune::AppSpec::new("commercial", size, crate::app::tests::quiet_app, |a, _| {
        crate::i18n::set_lang(a.prefs.lang);
        super::rail::commercial(a, &a.tk(), a.detail.open.as_ref().unwrap()).unwrap()
    });
    let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
    let mut o = super::Open::new("row", super::Tab::Details, vec![]);
    o.base.pricing_source_kind = Some("fmv_provider".into());
    o.commercial = Some(json!({"btcpay":[{
        "link":{"id":"a","state":"suggested"},
        "payment":{"record_type":"payment","asset":"BTC","fiat_currency":"EUR",
                   "fiat_rate_exact":"150000"}
    }]}));
    rt.state.detail.open = Some(Box::new(o));
    rt.state.prefs.lang = Lang::En;
    rt.state.prefs.privacy = Privacy::Normal;
    rt.frame(1. / 60.);
    let tree = rt.accessibility_json().to_string();
    assert!(!tree.contains("150000") && !tree.contains("150,000"));
    assert!(tree.contains(&super::draft::source_kind_label("fmv_provider")));
    rt.update(|a, _| {
        let open = a.detail.open.as_mut().unwrap();
        open.commercial.as_mut().unwrap()["btcpay"][0]["payment"]["quoted_rate_exact"] =
            json!("50000.251234567890");
    });
    rt.frame(1. / 60.);
    assert!(
        rt.accessibility_json()
            .to_string()
            .contains("50,000.251234567890")
    );
    rt.update(|a, _| a.prefs.lang = Lang::De);
    rt.frame(1. / 60.);
    assert!(
        rt.accessibility_json()
            .to_string()
            .contains("50.000,251234567890")
    );
    rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
    rt.frame(1. / 60.);
    assert!(!rt.accessibility_json().to_string().contains("251234567890"));
}

#[test]
fn explorer_link_aligns_with_the_source_and_only_opens_confirmation() {
    use crate::app::Privacy;
    for width in [340., 460.] {
        let size = (width, 800.);
        let spec = rune::AppSpec::new("facts", size, crate::app::tests::quiet_app, |a, cx| {
            let width = cx.layout_size("txd-details-grid").map_or(0., |[w, _]| w);
            let o = a.detail.open.as_ref().unwrap();
            super::tabs::details(a, &a.tk(), o, o.record.as_ref().unwrap(), width)
        });
        let mut rt = rune::App::new(spec).headless_runtime(size, rune::Env::new(true, 1.));
        let mut o = super::Open::new("row", super::Tab::Details, vec![]);
        o.record = Some(
            json!({"id":"row","chain":"bitcoin","explorerId":"ab".repeat(32),
            "externalId":"import-reference", "account":"Firmenkasse", "type":"withdrawal"}),
        );
        rt.state.detail.open = Some(Box::new(o));
        rt.state.prefs.privacy = Privacy::Normal;
        mainnet(&mut rt.state);
        rt.state.sent.clear();
        rt.frame(1. / 60.);
        rt.invalidate();
        rt.frame(1. / 60.);
        let elements = rt.elements();
        let source = elements
            .iter()
            .find(|e| {
                e.text
                    .as_deref()
                    .is_some_and(|s| s.starts_with("Firmenkasse"))
            })
            .unwrap();
        let link = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("txd-details-explorer"))
            .unwrap();
        assert_eq!(link.help.as_deref(), Some("mempool.bitcoin-austria.at"));
        assert!(link.rect[0] + link.rect[2] <= width);
        if width < 400. {
            assert_eq!(source.rect[0], link.rect[0]);
            assert!(source.rect[1] < link.rect[1]);
        } else {
            assert_eq!(source.rect[1], link.rect[1]);
            assert!(source.rect[0] + source.rect[2] <= link.rect[0]);
        }
        rt.update(|a, _| a.prefs.privacy = Privacy::HideAmounts);
        rt.frame(1. / 60.);
        let tree = rt.accessibility_json().to_string();
        assert!(!tree.contains("abababab") && !tree.contains("import-ref"));
        rt.click("txd-details-explorer");
        assert!(rt.state.detail.open.as_ref().unwrap().explorer_open);
        assert!(rt.state.sent.is_empty());
    }
}

/// `--scene txd-open --tx <id> [--tab <tab>] [--width <px>] [--max]`: the parity harness's
/// panel at a given width or maximized (the web's `sidePanelWidth` / Maximize).
fn open_args(a: &mut App) {
    let args = rune::extra_args();
    let id = crate::app::flag(args, "--tx")
        .map(|id| crate::fixtures::expand(&id))
        .unwrap_or_else(|| fx("partial").into());
    let tab = crate::app::flag(args, "--tab").unwrap_or_else(|| "details".into());
    if let Some(w) = crate::app::flag(args, "--width").and_then(|w| w.parse::<f32>().ok()) {
        a.detail.width = w.clamp(super::MIN_WIDTH, super::MAX_WIDTH);
    }
    super::open(a, &id, &tab);
    super::settle(a);
    if args.iter().any(|x| x == "--light") {
        a.prefs.theme = crate::app::ThemeMode::Light;
    }
    if args.iter().any(|x| x == "--max") {
        a.detail.maximized = true;
    }
}

pub const SCENES: &[Scene] = &[
    ("tx-classify", |a| {
        a.navigate("/transactions");
        crate::transactions::prime(a, false);
        if let Some(id) = crate::app::flag(rune::extra_args(), "--tx") {
            super::open(a, &id, "classify");
            super::settle(a);
        } else {
            super::scene_open(a, "classify", |r| r.amount_sat < 0.0 && !r.internal);
        }
        super::collateral::start(a);
        super::pump_until(a, |app| {
            app.detail
                .open
                .as_ref()
                .is_none_or(|o| o.collateral.ticket.is_none())
        });
    }),
    ("txd-open", open_args),
    ("txd-original-collapsed", |a| {
        open_args(a);
        if let Some(o) = a.detail.open.as_mut() {
            super::originals::scene(o);
            o.originals.close();
        }
    }),
    // SYNTHETIC: two rows of one spot trade, with adjacent funding rows.
    ("txd-original", |a| {
        open_args(a);
        if let Some(o) = a.detail.open.as_mut() {
            super::originals::scene(o);
        }
    }),
    // Keep an ordinary send available for exclusion alongside a reviewed swap.
    ("txd-swap-exclusion", |a| {
        super::open(a, fx("full"), "details");
        super::settle(a);
        super::pin(a);
        super::open(a, fx("liquid"), "details");
        super::settle(a);
    }),
    // SYNTHETIC: a 2-of-3 payment checked once, signed in two versions, and not yet checked.
    ("txd-signatures", |a| {
        open(a, fx("full"));
        super::signatures::scene(a, false, false);
    }),
    ("txd-signatures-versions-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open(a, fx("full"));
        super::signatures::scene(a, true, false);
    }),
    ("txd-signatures-none", |a| {
        open(a, fx("full"));
        super::signatures::scene(a, false, true);
    }),
    // SYNTHETIC: the raw bytes with an amount selected, and an input with its witness.
    ("txd-raw", |a| {
        open(a, fx("full"));
        super::raw::scene(a, 14);
    }),
    ("txd-raw-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open(a, fx("full"));
        super::raw::scene(a, 23);
    }),
    // Full local graph: lookup not needed, no explorer for regtest.
    ("txd-src-local", |a| open(a, fx("full"))),
    // Partial graph, online: the lookup is offered, with what it adds and whom it asks.
    ("txd-src-offer", |a| {
        open(a, fx("partial"));
        online(a);
    }),
    ("txd-src-offer-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open(a, fx("partial"));
        online(a);
    }),
    ("txd-src-offer-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        open(a, fx("partial"));
        online(a);
    }),
    // The same row with offline mode on (the preview's isolated preference): button disabled.
    ("txd-src-offline", |a| open(a, fx("partial"))),
    ("txd-src-offline-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open(a, fx("partial"));
    }),
    // SYNTHETIC: the approved lookup is in flight; the stored graph stays on screen.
    ("txd-src-running", |a| {
        open(a, fx("partial"));
        online(a);
        lookup_reply(a, fx("partial"), Entry::Loading);
    }),
    // SYNTHETIC: the lookup returned the missing input amount.
    ("txd-src-done", |a| {
        open(a, fx("partial"));
        online(a);
        if let Some(p) = local(a, fx("partial")) {
            lookup_reply(a, fx("partial"), Entry::Ready(Rc::new(completed(&p))));
        }
    }),
    // SYNTHETIC: every configured backend failed (the daemon's warning code and copy).
    ("txd-src-failed", |a| {
        open(a, fx("partial"));
        online(a);
        if let Some(p) = local(a, fx("partial")) {
            let q = with_warning(
                &p,
                "bitcoin_reference_lookup_failed_electrum",
                "Could not fetch public Bitcoin transaction references from a configured Electrum backend.",
            );
            lookup_reply(a, fx("partial"), Entry::Ready(Rc::new(q)));
        }
    }),
    // SYNTHETIC: the daemon refused the request (offline switched on after the click).
    ("txd-src-refused", |a| {
        open(a, fx("partial"));
        online(a);
        lookup_reply(
            a,
            fx("partial"),
            Entry::Failed(
                "network_egress_disabled: Network egress is disabled by offline mode".into(),
            ),
        );
    }),
    // SYNTHETIC: the automatic lookup from the wallet's own backend (`graph::auto`): running,
    // filled in, refused while offline, and its backend unreachable. No notice and no button.
    ("txd-auto-loading", |a| {
        open(a, fx("partial"));
        online(a);
        graph::scene_auto(a, fx("partial"), Entry::Loading);
    }),
    ("txd-auto-filled", |a| {
        open(a, fx("partial"));
        online(a);
        if let Some(p) = local(a, fx("partial")) {
            graph::scene_auto(a, fx("partial"), Entry::Ready(Rc::new(completed(&p))));
        }
    }),
    ("txd-auto-offline", |a| {
        open(a, fx("partial"));
        if let Some(p) = local(a, fx("partial")) {
            let q = with_warning(
                &p,
                "wallet_backend_lookup_offline",
                "Offline mode is on; input amounts were not looked up.",
            );
            graph::scene_auto(a, fx("partial"), Entry::Ready(Rc::new(q)));
        }
    }),
    ("txd-auto-offline-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open(a, fx("partial"));
        if let Some(p) = local(a, fx("partial")) {
            let q = with_warning(
                &p,
                "wallet_backend_lookup_offline",
                "Offline mode is on; input amounts were not looked up.",
            );
            graph::scene_auto(a, fx("partial"), Entry::Ready(Rc::new(q)));
        }
    }),
    ("txd-auto-failed", |a| {
        open(a, fx("partial"));
        online(a);
        if let Some(p) = local(a, fx("partial")) {
            let q = with_warning(
                &p,
                "bitcoin_reference_lookup_failed_explorer",
                "Could not fetch public Bitcoin transaction references from a configured explorer backend.",
            );
            graph::scene_auto(a, fx("partial"), Entry::Ready(Rc::new(q)));
        }
    }),
    // Graphless deposit with a txid: the lookup could build the whole graph.
    ("txd-src-graphless", |a| {
        open(a, fx("graphless"));
        online(a);
    }),
    ("txd-src-graphless-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        open(a, fx("graphless"));
        online(a);
    }),
    // SYNTHETIC: a graphless mainnet row whose first server is a public one.
    ("txd-src-graphless-mainnet", |a| {
        open(a, fx("graphless"));
        online(a);
        mainnet(a);
        a.graph.details_open = false;
    }),
    // SYNTHETIC: a BTCPay send whose transaction no chosen server can load: no confirmation.
    ("txd-confirmation-needs-graph", |a| {
        open(a, fx("graphless"));
        online(a);
        mainnet(a);
        super::confirmation::scene_needs_graph(a);
    }),
    // Liquid: a local graph is never replaced; confidential amounts.
    ("txd-src-liquid", |a| open(a, fx("liquid"))),
    // SYNTHETIC: a Lightning debit with a sub-sat fee. The list supplies a
    // default Bitcoin chain even for records without a chain transaction.
    ("txd-src-lightning", |a| {
        let id = fx("graphless");
        open(a, id);
        if let Some(r) = a.detail.open.as_mut().and_then(|o| o.record.as_mut()) {
            r["paymentMethod"] = json!("Lightning");
            r["externalId"] = Value::Null;
            r["explorerId"] = Value::Null;
            r["account"] = json!("Mobile · Phoenix");
            r["counter"] = Value::Null;
            r["kind"] = json!("expense");
            r["type"] = json!("Expense");
            r["amountSat"] = json!(-12500);
            r["feeSat"] = json!(0.725);
            r["eur"] = Value::Null;
            r["rate"] = Value::Null;
        }
        let p = Payload::parse(&json!({"supportLevel":"graphless","transaction":{
            "id":id,"asset":"BTC","direction":"outbound","amountMsat":12_500_000,
            "feeMsat":725,"wallet":{"label":"Mobile · Phoenix","kind":"phoenix"}
        }}))
        .unwrap();
        graph::scene_local(a, id, Entry::Ready(Rc::new(p)));
    }),
    // A refund without its payment, the list to pick it from, and BTCPay's answer.
    ("txd-refund-ask", |a| refund(a, json!([]), None)),
    ("txd-refund-pick", |a| {
        let options = json!([
            party(
                "a",
                "BTCPay · Café · Order 1041 · Invoice 8Hq2",
                "2026-10-02T09:12:00Z",
                48.0,
                false
            ),
            party("b", "Espresso beans", "2026-09-28T16:40:00Z", 47.6, false),
            party("c", "", "2026-09-27T11:05:00Z", 120.0, false),
        ]);
        refund(a, json!([]), Some(options));
    }),
    ("txd-refund-linked", |a| {
        let sale = party(
            "a",
            "BTCPay · Café · Order 1041 · Invoice 8Hq2",
            "2026-10-02T09:12:00Z",
            48.0,
            true,
        );
        refund(a, json!([sale]), None);
    }),
    ("txd-refund-unbooked", |a| {
        let sale = party("a", "Espresso beans", "2026-10-02T09:12:00Z", 48.0, false);
        refund(a, json!([sale]), None);
    }),
    // The sale's side: one refund that counts and one BTCPay only proposes.
    ("txd-refund-received", |a| {
        super::scene_open(a, "details", |t| t.amount_sat > 0.0 && !t.internal);
        let Some(o) = a.detail.open.as_mut() else {
            return;
        };
        if let Some(r) = o.record.as_mut() {
            r["type"] = json!("Customer payment");
            r["kindOverride"] = json!(super::refund::CUSTOMER_PAYMENT);
            r["eur"] = json!(48.0);
        }
        o.commercial = Some(
            json!({"refund": {"source": "btcpay", "sales": [], "refunds": [
                party("a", "Order 1041 returned", "2026-10-05T09:12:00Z", 18.5, true),
                party("b", "BTCPay · Café · Payout 77", "2026-10-06T10:00:00Z", 5.0, false),
            ]}}),
        );
    }),
    // SYNTHETIC: an Ark receipt. Its reference is a VTXO, not a transaction.
    ("txd-ark", |a| {
        let id = fx("graphless");
        open(a, id);
        if let Some(r) = a.detail.open.as_mut().and_then(|o| o.record.as_mut()) {
            r["paymentMethod"] = json!("Ark");
            r["externalId"] = Value::Null;
            r["explorerId"] = Value::Null;
            r["account"] = json!("Café · Bark");
            r["counter"] = Value::Null;
            r["kind"] = json!("income");
            r["type"] = json!("Income");
            r["amountSat"] = json!(18400);
            r["feeSat"] = json!(0);
            r["eur"] = Value::Null;
            r["rate"] = Value::Null;
        }
        let p = Payload::parse(&json!({"supportLevel":"graphless","transaction":{
            "id":id,"asset":"BTC","direction":"inbound","amountMsat":18_400_000,
            "feeMsat":0,"wallet":{"label":"Café · Bark","kind":"custom"}
        }}))
        .unwrap();
        graph::scene_local(a, id, Entry::Ready(Rc::new(p)));
    }),
    // Privacy mode: explorer links hidden.
    ("txd-src-hidden", |a| {
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        open(a, fx("partial"));
    }),
    // SYNTHETIC: previously fetched public references from the cache.
    ("txd-src-cache", |a| {
        open(a, fx("full"));
        if let Some(p) = local(a, fx("full")) {
            let mut q = (*p).clone();
            q.warnings.push(graph::Warning {
                code: "cached_reference_graph".into(),
                level: Some("info".into()),
                message: String::new(),
            });
            graph::scene_local(a, fx("full"), Entry::Ready(Rc::new(q)));
        }
    }),
    // SYNTHETIC: a mainnet row on the built-in servers: public explorer fallback and targets.
    ("txd-src-mainnet", |a| {
        open(a, fx("partial"));
        online(a);
        mainnet(a);
    }),
    // SYNTHETIC: a mainnet book with only an Electrum backend: the public explorer fallback.
    ("txd-src-fallback", |a| {
        open(a, fx("partial"));
        online(a);
        mainnet(a);
        if let Some(r) = a.reads.get_mut("ui.backends.settings.list")
            && let Some(list) = r.data["backends"].as_array_mut()
        {
            list.retain(|b| b["kind"] != "esplora");
            list[0]["is_default"] = json!(true);
        }
    }),
    // SYNTHETIC: the same with public explorer links turned off in Settings → Privacy.
    ("txd-src-mainnet-off", |a| {
        open(a, fx("partial"));
        online(a);
        mainnet(a);
        // Without an Explorer API backend, so the public fallback is what the switch governs.
        if let Some(r) = a.reads.get_mut("ui.backends.settings.list")
            && let Some(list) = r.data["backends"].as_array_mut()
        {
            list.retain(|b| b["kind"] != "esplora");
        }
        a.settings.prefs.explorer_fallbacks_allowed = false;
    }),
    ("txd-explain", explain),
    ("txd-explain-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        explain(a);
    }),
    ("txd-explain-many-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        explain_many(a);
    }),
    // Transfer and swap rows (xfer): the demo book's paired rows next to its longest wallet name.
    ("xfer-table", |a| xfer_table(a, false)),
    ("xfer-table-de", |a| xfer_table(a, true)),
    // Case 1: an own-wallet transfer inside one transaction (same txid on both legs).
    ("xfer-transfer", |a| {
        xfer_open(a, fx("same_tx_transfer"), false)
    }),
    ("xfer-transfer-de", |a| {
        xfer_open(a, fx("same_tx_transfer"), true)
    }),
    // Case 2: a linked swap across two transactions (Liquid peg-out to Bitcoin).
    ("xfer-swap", |a| xfer_open(a, fx("swap"), false)),
    ("xfer-swap-de", |a| xfer_open(a, fx("swap"), true)),
    // Case 3, SYNTHETIC: a same-asset transfer you linked across two transactions, with a
    // wallet in between that the book doesn't track (the demo book has no such link).
    ("xfer-linked", |a| xfer_linked(a, false)),
    ("xfer-linked-de", |a| xfer_linked(a, true)),
    // An exchange trade without a chain transaction: the Sale / Purchase receipt (Strike rows).
    ("xfer-trade-sell", |a| {
        xfer_trade(a, fx("strike_sell"), false)
    }),
    ("xfer-trade-buy", |a| xfer_trade(a, fx("strike_buy"), false)),
    ("xfer-trade-sell-de", |a| {
        xfer_trade(a, fx("strike_sell"), true)
    }),
    ("xfer-trade-hidden", |a| {
        xfer_trade(a, fx("strike_sell"), false);
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
    }),
    // SYNTHETIC: an exchange withdrawal nothing is linked to, and one linked to the wallet that
    // received it, whose chain graph stays below the link.
    ("xfer-exchange", |a| {
        let id = fx("strike_sell");
        xfer_trade(a, id, false);
        if let Some(r) = a.detail.open.as_mut().and_then(|o| o.record.as_mut()) {
            r["kind"] = json!("withdrawal");
            r["type"] = json!("Withdrawal");
        }
    }),
    ("xfer-exchange-linked", |a| {
        xfer_linked(a, false);
        let id = fx("linked_in");
        if let Some(p) = local(a, id) {
            let mut q = (*p).clone();
            if let Some(route) = &mut q.swap_route {
                route.out_leg.wallet.label = Some("Kraken".into());
                route.out_leg.wallet.kind = Some("kraken".into());
            }
            super::graph::scene_local(a, id, Entry::Ready(Rc::new(q)));
        }
    }),
    // The route card's ⋯ menu (Unlink) on the owner's swap link.
    ("xfer-swap-menu", |a| {
        xfer_open(a, fx("swap"), false);
        super::graph::scene_route_menu(a);
    }),
    // Scroll test: the panel at 1440 × 900 with the 3D graph, scrolled by scripts/txd-scroll.json.
    ("txd-scroll", |a| open(a, fx("full"))),
    // A toast over the 3D graph (overlays draw above it).
    ("txd-graph-toast", |a| {
        open(a, fx("full"));
        a.graph.details_open = false;
        a.toast(
            crate::app::ToastTone::Success,
            &crate::i18n::t("chrome:notifications.feedback.btcPriceRefreshed"),
            None,
            Some("market-rate-refresh"),
        );
    }),
    // Graph focus (Expand on the panel's graph): the panel maximized with the graph as its body.
    // `--size 980x700` shows it in the sheet.
    ("txd-graph-focus", |a| focus(a, fx("multi"))),
    ("txd-graph-focus-light", |a| {
        a.prefs.theme = crate::app::ThemeMode::Light;
        focus(a, fx("multi"));
    }),
    ("txd-graph-focus-de", |a| {
        a.prefs.lang = crate::i18n::Lang::De;
        focus(a, fx("swap"));
    }),
    ("txd-graph-focus-fanout", |a| focus(a, fx("fanout"))),
    // A leg under the pointer: its card over the drawing.
    ("txd-graph-focus-hover", |a| {
        focus(a, fx("full"));
        a.graph.views[1].hover = Some("output:out-0".into());
        a.graph.active = Some("output:out-0".into());
    }),
    ("txd-graph-focus-hidden", |a| {
        a.prefs.privacy = crate::app::Privacy::HideAmounts;
        focus(a, fx("full"));
    }),
    // A graphless import: the empty state in focus (Expand isn't offered there; set directly).
    ("txd-graph-focus-graphless", |a| focus(a, fx("graphless"))),
];

/// Opens `id` in the docked panel and enters graph focus, as the Expand button does.
fn focus(a: &mut App, id: &str) {
    super::pump_until(a, shell_reads_ready);
    super::open(a, id, "details");
    super::settle(a);
    graph::scene_expand(a);
}

fn xfer_table(a: &mut App, de: bool) {
    if de {
        a.prefs.lang = crate::i18n::Lang::De;
    }
    // The rows the table scenes filter to: swaps, transfers and sends of several wallets.
    let rows = [
        "swap",
        "same_tx_transfer",
        "liquid",
        "cold_send",
        "merchant_send",
        "multi",
    ]
    .map(fx)
    .join(",");
    a.navigate(&format!("/transactions?period=all&txids={rows}"));
    crate::transactions::prime(a, true);
    a.txs.expanded = true;
}

fn xfer_open(a: &mut App, id: &str, de: bool) {
    if de {
        a.prefs.lang = crate::i18n::Lang::De;
    }
    // On the Transactions page, which wires Unlink as it wires the Linked tab's Unpair.
    a.navigate("/transactions?period=all");
    crate::transactions::prime(a, true);
    open(a, id);
    a.graph.details_open = false;
    // `--panel-w <pt>` docks the panel that wide; `--panel-max` maximizes it.
    let args = rune::extra_args();
    if let Some(w) = crate::app::flag(args, "--panel-w").and_then(|w| w.parse::<f32>().ok()) {
        a.detail.width = w;
    }
    if args.iter().any(|x| x == "--panel-max") {
        a.detail.maximized = true;
    }
}

/// SYNTHETIC: a Spending receipt the owner linked to a send from Merchant 2022 ten months
/// earlier, through a wallet the book doesn't track. Both rows are real
/// demo rows; only the graph read's `swapRoute` is replaced, by exactly what the daemon returned
/// after `kassiber transfers pair --kind manual --policy carrying-value` on a copy of the book:
/// the link carries what arrived and leaves the rest of the send unlinked.
fn xfer_linked(a: &mut App, de: bool) {
    xfer_open(a, fx("linked_in"), de);
    let Some(p) = local(a, fx("linked_in")) else {
        return;
    };
    let mut q = (*p).clone();
    let route = json!({
        "id": "synthetic-linked-pair", "kind": "manual", "routeKind": "transfer", "policy": "carrying-value",
        "pairSource": "manual", "createdAt": "2026-11-14T09:12:00Z", "currentLeg": "in",
        "outAmountBtc": 0.00838657, "outFullAmountBtc": 0.00935891,
        "out": {"id": fx("linked_out"), "externalId": crate::fixtures::field("linked_out", "txid"),
                "txid": crate::fixtures::field("linked_out", "txid"), "asset": "BTC", "network": "Bitcoin",
                "amountBtc": 0.00838657, "feeBtc": 0.00000516, "occurredAt": "2022-09-11T12:51:00Z", "kind": "withdrawal", "role": "spend",
                "wallet": {"label": "Merchant 2022", "kind": "address"}},
        "in": {"id": fx("linked_in"), "externalId": crate::fixtures::field("linked_in", "txid"),
               "txid": crate::fixtures::field("linked_in", "txid"), "asset": "BTC", "network": "Bitcoin",
               "amountBtc": 0.00838657, "feeBtc": 0.0, "occurredAt": "2023-07-05T17:29:00Z", "kind": "deposit", "role": "receive",
               "wallet": {"label": "Spending", "kind": "address"}}
    });
    q.swap_route = serde_json::from_value(route).ok();
    super::graph::scene_local(a, fx("linked_in"), Entry::Ready(Rc::new(q)));
}

/// The Strike rows as `ui.transactions.resolve` returns them in the demo book's "Exchange
/// Reconciliation" book (id and times come from the fixtures), and the sell's graph read there
/// (graphless, no chain transaction).
const XFER_SELL_ROW: &str = r#"{"id": null, "externalId": "strike:demo-sell", "explorerId": null, "date": "2025-11-09 15:59", "type": "Sell", "kind": "sell", "kindOverride": null, "asset": "BTC", "chain": "bitcoin", "network": "regtest", "paymentMethod": "Exchange", "account": "Strike", "counter": "Strike", "amountSat": -100000, "feeSat": 0, "eur": -149.0, "rate": 149000.0, "fiatCurrency": "EUR", "pricingSourceKind": "exchange_execution", "pricingQuality": "exact", "pricingExternalRef": "demo-sell", "pricingProvider": "Strike", "pricingPair": "BTC-EUR", "pricingTimestamp": "2025-11-09T15:59:00Z", "pricingMethod": "strike_csv", "queueStatus": "pending", "tag": "Sell", "note": "", "excluded": false, "conf": 0, "internal": false, "tags": [], "occurredAt": "2025-11-09T15:59:00Z"}"#;
const XFER_BUY_ROW: &str = r#"{"id": null, "externalId": "strike:demo-buy", "explorerId": null, "date": "2025-11-09 15:38", "type": "Buy", "kind": "buy", "kindOverride": null, "asset": "BTC", "chain": "bitcoin", "network": "regtest", "paymentMethod": "Exchange", "account": "Strike", "counter": "Strike", "amountSat": 1000000, "feeSat": 0, "eur": 1001.0, "rate": 100100.0, "fiatCurrency": "EUR", "pricingSourceKind": "exchange_execution", "pricingQuality": "exact", "pricingProvider": "Strike", "pricingPair": "BTC-EUR", "pricingMethod": "strike_csv", "queueStatus": "pending", "tag": "Buy", "note": "", "excluded": false, "conf": 0, "internal": false, "tags": [], "occurredAt": "2025-11-09T15:38:00Z"}"#;

/// A Strike row with the fixture's id and time (the stored replies keep everything else).
fn strike_row(id: &str) -> Value {
    let name = if id == fx("strike_sell") {
        "strike_sell"
    } else {
        "strike_buy"
    };
    let mut row: Value = serde_json::from_str(if name == "strike_sell" {
        XFER_SELL_ROW
    } else {
        XFER_BUY_ROW
    })
    .unwrap_or(Value::Null);
    let at = crate::fixtures::field(name, "occurred_at");
    row["id"] = json!(id);
    row["occurredAt"] = json!(at);
    row["date"] = json!(at.get(..16).unwrap_or(at).replace('T', " "));
    if row.get("pricingTimestamp").is_some() {
        row["pricingTimestamp"] = json!(at);
    }
    row
}

/// Opens a Strike trade. With the "Exchange Reconciliation" book active (run with a data root
/// where it is) the row and its graph read are real. Otherwise, SYNTHETIC: the row and the
/// graphless read are loaded from the replies above, as switching books would write the
/// disposable book's active profile.
fn xfer_trade(a: &mut App, id: &str, de: bool) {
    xfer_open(a, id, de);
    if a.detail.open.as_ref().is_some_and(|o| o.record.is_some()) {
        return;
    }
    let row = strike_row(id);
    let panel = a.detail.open.as_ref().map_or(0, |o| o.serial);
    super::load_record(a, panel, row.clone(), false);
    super::settle(a);
    let graph = json!({
        "transaction": {"id": id, "chain": "bitcoin", "network": "regtest", "externalId": row["externalId"], "txid": row["externalId"],
                        "direction": if id == fx("strike_sell") { "outbound" } else { "inbound" }, "asset": "BTC",
                        "wallet": {"label": "Strike", "kind": "strike"}},
        "supportLevel": "graphless", "unsupportedReason": "graphless_import",
        "warnings": [{"code": "graphless_import", "level": "info", "message": "This source record does not contain Bitcoin input/output references for a flow diagram."}],
        "inputs": [], "outputs": [], "annotations": [], "swapRoute": null,
        "context": {"workspace": "Regtest Demo", "profile": "Exchange Reconciliation"}
    });
    if let Ok(p) = Payload::parse(&graph) {
        super::graph::scene_local(a, id, Entry::Ready(Rc::new(p)));
    }
}
