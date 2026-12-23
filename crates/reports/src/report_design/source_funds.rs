//! The source-of-funds report in the shared design, from a saved case
//! snapshot (`load_case_snapshot`), its hash and the export clock. Austrian
//! books read German headings. The local summary is composed from saved
//! fields. Authored explanations and findings retain their text.
use super::*;
pub(super) mod flow;
pub(super) mod journey;
pub(super) mod line;

/// Only these bundled images exist in the sealed PDF world. Never resolve
/// a wallet label, URL, attachment or a user's path as a filename.
pub(super) fn artwork() -> Vec<(String, Vec<u8>)> {
    macro_rules! images {
        ($($name:literal),*) => {vec![
            $(($name.into(),include_bytes!(concat!("../../../../assets/logos/integrations/",$name)).to_vec())),*
        ]};
    }
    images!(
        "bitcoin.svg",
        "kraken.svg",
        "coinbase.svg",
        "bitpanda.svg",
        "binance.svg",
        "wasabi.png",
        "samourai.png",
        "bitstamp.svg",
        "bitfinex.svg",
        "trezor.svg",
        "sparrow.png"
    )
}
use crate::report_design::{
    col, fact, list, Block, Cell, Column, Document, Fact, Kind, Lang, Section, Table,
};

fn label(raw: &str) -> String {
    raw.replace('_', " ")
}
fn present(v: &Value) -> bool {
    !matches!(v, Value::Null) && *v != s("")
}
fn table(id: &'static str, title: String, columns: Vec<Column>, rows: Vec<Vec<Cell>>) -> Table {
    Table {
        id,
        title,
        columns,
        rows,
        total: None,
        note: String::new(),
    }
}
fn note(text: impl Into<String>) -> Block {
    Block::Note {
        text: text.into(),
        accent: false,
    }
}
fn section(id: &'static str, title: &str, blocks: Vec<Block>) -> Section {
    Section {
        id,
        title: title.into(),
        lead: String::new(),
        page_break: false,
        landscape: false,
        blocks,
    }
}
/// An exact decimal from a snapshot amount (`Decimal(str(value))`).
fn exact(v: &Value) -> Option<Decimal> {
    present(v)
        .then(|| py_str(v).trim().parse::<Decimal>().ok())
        .flatten()
}

/// Assign references only within this saved report. Never print an internal
/// graph key as a fallback for a missing label.
fn references(report: &Value) -> std::collections::BTreeMap<String, String> {
    let mut ids = std::collections::BTreeMap::new();
    let (mut sources, mut transactions) = (0, 0);
    for node in list(value(report, "simplified_flow"), "levels")
        .iter()
        .flat_map(|level| list(level, "nodes"))
        .chain(list(value(report, "graph"), "nodes"))
        .filter(|node| truthy(value(node, "id")))
    {
        ids.entry(text(node, "id")).or_insert_with(|| {
            if text(node, "node_type") == "source" {
                sources += 1;
                format!("S-{sources:03}")
            } else {
                transactions += 1;
                format!("T-{transactions:03}")
            }
        });
    }
    ids
}

/// The source-of-funds document. `model` holds `report` (the saved case
/// snapshot), `snapshot_hash` and `generated_at`.
pub fn source_funds(model: &Value) -> Document {
    let report = value(model, "report");
    let context = value(report, "report_context");
    let country = text(context, "tax_country");
    let lang = Lang::for_country(&country);
    let t = |key: &str| lang.t(key);
    let options = value(report, "report_options");
    let limited = crate::source_funds_disclosure::summary_only(options);
    let graph = value(report, "graph");
    let refs = references(report);
    let reference = |id: &str| refs.get(id).cloned().unwrap_or_default();
    let named = |node: &Value| {
        format!("{}  {}", reference(&text(node, "id")), text(node, "label"))
            .trim()
            .to_owned()
    };
    let backing = |edge: &Value| {
        let key = text(edge, "source_backing");
        lang.get(&format!("sof.backing.{key}"))
            .map(str::to_owned)
            .unwrap_or_default()
    };
    let evidence = |edge: &Value| {
        let grade = text(edge, "evidence_grade");
        let support = backing(edge);
        if grade == "declared_source"
            && matches!(
                text(edge, "source_backing").as_str(),
                "exchange_record" | "btcpay_record"
            )
        {
            return support;
        }
        let name = lang.get(&format!("sof.grade.{grade}")).unwrap_or_default();
        if support.is_empty() {
            name.to_owned()
        } else {
            format!("{name} · {support}")
        }
    };
    // Only localize machine codes. Names, document titles and holder notes
    // are copied from the saved statement.
    let kind_label = |key: &str| match key {
        "fiat_purchase" => t("sof.claim.purchase").into(),
        "wallet" => t("col.wallet").into(),
        "swap" => t("sof.claim.swap").into(),
        "coinjoin" => "CoinJoin".into(),
        "payjoin" => "PayJoin".into(),
        _ => lang
            .get(&format!("sof.kind.{key}"))
            .or_else(|| lang.get(&format!("sof.origin.{key}")))
            .or_else(|| lang.get(&format!("direction.{key}")))
            .map(str::to_owned)
            .unwrap_or_else(|| label(key)),
    };
    let role_label = |key: &str| {
        lang.get(&format!("sof.role.{key}"))
            .map(str::to_owned)
            .unwrap_or_else(|| label(key))
    };
    let provenance = |key: &str, source: bool| match key {
        "btcpay_record" => t("sof.backing.btcpay_record").into(),
        "platform_export" if source => t("sof.backing.exchange_record").into(),
        "owner_confirmed" => t("sof.grade.owner_confirmed").into(),
        "" | "None" if source => t("sof.provenance.attested").into(),
        _ => lang
            .get(&format!("sof.provenance.{key}"))
            .map(str::to_owned)
            .unwrap_or_else(|| label(key)),
    };
    let target = value(report, "target");
    let asset = text(target, "asset");
    let mixed = list(graph, "nodes")
        .iter()
        .chain(list(
            value(report, "allocations"),
            "gross_source_requirement",
        ))
        .any(|n| present(value(n, "asset")) && text(n, "asset") != asset);
    let sats = text(options, "amount_precision") == "sats"
        && matches!(asset.as_str(), "BTC" | "LBTC" | "L-BTC")
        && !mixed;
    let unit = if sats { "sats" } else { &asset };
    let mask = truthy(value(options, "mask_recipient"));
    let omitted: Vec<String> = list(options, "omit_sections").iter().map(py_str).collect();
    let shown = |key: &str| !omitted.iter().any(|o| o == key);
    let purpose = value(report, "purpose");
    let recipient = value(report, "recipient");
    let overview = value(report, "overview");
    let allocations = value(report, "allocations");
    let currency = text(context, "fiat_currency");
    let planned = text(purpose, "type") == "planned_exchange_sale";
    let masked = || t("sof.masked").to_owned();
    // Prefer exact units where available. Older snapshots also carry decimal amounts.
    let amount_kind = if sats { Kind::Count } else { Kind::Btc };
    let amount_label = |key: &str| {
        if mixed {
            t(key).to_owned()
        } else {
            format!("{} ({unit})", t(key))
        }
    };
    let amt = |v: &Value| -> Cell {
        match exact(v) {
            None => Cell::Empty,
            Some(d) if sats => d
                .mul(&Decimal::from(100_000_000), &DECIMAL)
                .map(|d| quantity_cell(d, true))
                .unwrap_or(Cell::Empty),
            Some(d) => quantity_cell(d, false),
        }
    };
    let quantity = |row: &Value, key: &str| {
        let msat = value(row, &format!("{key}_msat"));
        if present(msat) {
            exact_quantity(msat, sats)
        } else {
            amt(value(row, key))
        }
    };
    let fiat_cell = |v: &Value| exact(v).map(Cell::Fiat).unwrap_or(Cell::Empty);
    let when = |v: &Value| {
        if truthy(v) {
            Cell::Text(lang.date_time(&py_str(v)))
        } else {
            Cell::Empty
        }
    };
    // Never use a saved report title or book label as a statement of authority.
    let title = t("sof.title");
    let book = format!(
        "{} / {}",
        text(report, "workspace"),
        text(report, "profile")
    );
    let mut sections = Vec::new();

    // 1. Scope: what is disclosed, to whom, from which snapshot
    let txids = list(value(report, "disclosure_preview"), "txids");
    let mut scope = vec![
        Fact {
            display: Some(lang.date_time(&text(model, "generated_at"))),
            ..fact(
                "generated_at",
                t("scope.generated_at"),
                Cell::Text(text(model, "generated_at")),
            )
        },
        fact("book", t("scope.book"), Cell::Text(book.clone())),
        fact(
            "jurisdiction",
            t("sof.jurisdiction"),
            Cell::Text(lang.country_name(&country).into()),
        ),
        fact(
            "fiat_currency",
            t("scope.fiat_currency"),
            Cell::Text(currency.clone()),
        ),
        fact(
            "purpose",
            t("sof.purpose"),
            Cell::Text(
                lang.get(&format!("sof.purpose.{}", text(purpose, "type")))
                    .map(str::to_owned)
                    .unwrap_or_else(|| text(purpose, "label")),
            ),
        ),
        fact(
            "reveal_mode",
            t("sof.reveal_mode"),
            Cell::Text(if truthy(value(options, "reveal_overrides")) {
                t("sof.reveal.custom").into()
            } else {
                lang.get(&format!("sof.reveal.{}", text(report, "reveal_mode")))
                    .map(str::to_owned)
                    .unwrap_or_else(|| text(report, "reveal_mode"))
            }),
        ),
    ];
    if truthy(recipient) {
        scope.push(fact(
            "recipient",
            t("sof.recipient"),
            Cell::Text(format!(
                "{} ({})",
                if mask {
                    masked()
                } else {
                    text(recipient, "label")
                },
                text(recipient, "kind")
            )),
        ));
    }
    scope.push(fact("target", t("sof.target_ref"), txt_or(target, "label")));
    scope.push(fact(
        "snapshot_hash",
        t("sof.snapshot_hash"),
        Cell::Text(text(model, "snapshot_hash")),
    ));
    let grades = value(report, "evidence_grades");
    let rounds = list(report, "shared_transactions");
    let range = value(overview, "time_range");
    let mut roots: Vec<_> = list(graph, "nodes")
        .iter()
        .filter(|n| text(n, "node_type") == "source")
        .collect();
    roots.sort_by_key(|n| text(n, "acquired_at"));
    let preview = value(report, "disclosure_preview");
    let statement = if limited && get(report, "holder_review").is_some() {
        value(preview, "statement")
    } else {
        &Value::Null
    };
    let attachments = list(preview, "attachments");
    let share = |row| {
        Cell::Text(crate::source_funds_grades::display_share(
            row,
            value(allocations, "target_amount_msat"),
            lang,
        ))
    };
    let gates = value(report, "explain_gates");
    let gaps = list(report, "gaps");
    let partial = value(target, "amount_msat") != value(target, "required_amount_msat");
    let inbound = text(target, "direction") == "inbound";
    let target_key = if planned {
        "sof.compact_sale"
    } else if partial {
        "sof.compact_partial"
    } else if inbound {
        "sof.compact_received"
    } else {
        "sof.compact_amount"
    };
    if !limited {
        scope.extend([
            fact(
                "target_date",
                t("col.date"),
                when(value(overview, "target_date")),
            ),
            fact(
                "transactions",
                t("col.transactions"),
                Cell::Count(int(overview, "transaction_count")),
            ),
            fact("shared", t("sof.shared"), Cell::Count(rounds.len() as i64)),
        ]);
    }
    let kpi = |key, title: &str, value, detail| Kpi {
        key,
        label: title.into(),
        value,
        detail,
        accent: false,
    };
    let mut headline_figures = vec![
        kpi(
            "amount",
            t(target_key),
            quantity(target, "required_amount"),
            unit.into(),
        ),
        kpi(
            "fiat_value",
            t(if inbound && !planned {
                "sof.compact_receipt_value"
            } else {
                "sof.compact_fiat"
            }),
            match fiat_cell(value(overview, "target_fiat_value")) {
                Cell::Empty => Cell::Text(t("sof.not_priced").into()),
                cell => cell,
            },
            txt_or(overview, "target_fiat_currency").display(lang),
        ),
        kpi(
            "date",
            t(if planned {
                "sof.compact_reference_date"
            } else if inbound {
                "sof.compact_receipt_date"
            } else {
                "col.date"
            }),
            Cell::Text(if present(value(overview, "target_date")) {
                lang.date(&text(overview, "target_date"))
            } else {
                t("sof.not_specified").into()
            }),
            String::new(),
        ),
    ];
    // The saved valuation covers the whole transaction, even if the holder
    // selected only a portion for this declaration.
    // A reference value alongside the target quantity gives a rate that
    // can expose a quantity the holder chose to omit from a purchase.
    let price_only = list(statement, "purchases")
        .iter()
        .any(|p| !present(value(p, "btc_msat")));
    if partial || price_only || !present(value(overview, "target_fiat_value")) {
        headline_figures.retain(|k| k.key != "fiat_value");
    }
    let mut blocks = vec![Block::Kpis(headline_figures)];
    // Older cases have only the combined owner-confirmed row. Never
    // infer a stronger description from labels or bank matches.
    let frozen = list(value(preview, "evidence_summary"), "breakdown");
    let breakdown = if limited && !frozen.is_empty() {
        frozen
    } else {
        list(grades, "breakdown")
    };
    let has_grade = |name: &str| {
        breakdown
            .iter()
            .any(|row| text(row, "grade") == name && truthy(value(row, "amount_msat")))
    };
    let untraced = has_grade("untraced");
    let declared_gap = has_grade("owner_declared_gap") && !untraced;
    let incomplete = declared_gap || untraced;
    let gross = list(allocations, "gross_source_requirement");
    // Quote the full purchase cost only for complete purchases in one
    // currency. A partial allocation has a different scope from its receipt.
    if !limited
        && !mixed
        && !roots.is_empty()
        && gross.len() == 1
        && text(&gross[0], "asset") == asset
        && roots.iter().all(|r| {
            text(r, "source_type") == "fiat_purchase"
                && truthy(value(r, "amount_msat"))
                && value(r, "amount_msat") == value(r, "required_amount_msat")
                && text(r, "data_provenance") == "platform_export"
                && truthy(value(r, "fiat_currency"))
                && text(r, "fiat_currency") == currency
        })
    {
        if let Some(total) = roots.iter().try_fold(Decimal::zero(), |sum, r| {
            let cost = exact(value(r, "fiat_value"))?;
            cost.is_positive()
                .then(|| sum.add(&cost, &DECIMAL).ok())
                .flatten()
        }) {
            blocks.push(note(lang.tf(
                "sof.purchased",
                &[
                    (
                        "cost",
                        &format!("{} {}", Cell::Fiat(total).display(lang), currency),
                    ),
                    (
                        "amount",
                        &format!("{} {unit}", quantity(&gross[0], "amount").display(lang)),
                    ),
                ],
            )));
        }
    }
    let path = crate::source_funds_disclosure::payment_path(options);
    let route = value(preview, "payment_path");
    let mut citations = Vec::new();
    if limited {
        let target_id = text(target, "external_id");
        let mut cite = |id: String, role: &str| {
            if id.len() != 64
                || !id.bytes().all(|c| c.is_ascii_hexdigit())
                || !txids.contains(&s(&id))
            {
                return;
            }
            let caption = match role {
                "target"
                    if !planned && text(report, "reveal_mode") == "minimal" && id == target_id =>
                {
                    if path {
                        t("sof.path.target")
                    } else {
                        t("sof.col.txid")
                    }
                }
                "before" if path => t("sof.path.before"),
                "after" if path => t("sof.path.after"),
                "transfer" if path => t("sof.path.transfer"),
                _ => return,
            };
            let mut matching = list(preview, "explorer_links")
                .iter()
                .filter(|e| text(e, "txid") == id);
            let link = match (matching.next(), matching.next()) {
                (Some(e), None) if !truthy(value(preview, "regtest")) => {
                    crate::source_funds_explorers::summary_url(e, &id)
                }
                _ => None,
            };
            let mut columns = vec![col("txid", caption, Kind::Code, 3.0)];
            let mut row = vec![Cell::Text(id)];
            if let Some(url) = link {
                columns.push(col("explorer", t("sof.col.explorer"), Kind::Code, 2.0));
                row.push(Cell::Text(url));
            }
            let mut refs = table("disclosed_txids", String::new(), columns, vec![row]);
            if refs.columns.len() > 1 {
                refs.note = t("sof.external").into();
            }
            citations.push(Block::Table(refs));
        };
        if path {
            for item in list(route, "references") {
                cite(text(item, "txid"), &text(item, "role"));
            }
        } else {
            cite(target_id.clone(), "target");
            blocks.append(&mut citations);
        }
    } else if !rounds.is_empty() {
        blocks.push(note(t("sof.shared_plain")));
    }
    let range_note = note(lang.tf(
        "sof.summary",
        &[
            ("start", &when(value(range, "start")).display(lang)),
            ("end", &when(value(range, "end")).display(lang)),
            ("links", &lang.integer(int(overview, "link_count").into())),
            (
                "sources",
                &lang.integer(int(overview, "data_source_count").into()),
            ),
        ],
    ));
    if incomplete {
        blocks.push(Block::Note {
            text: t(
                if limited
                    && declared_gap
                    && !mixed
                    && breakdown.iter().any(|row| {
                        text(row, "grade") == "owner_declared_gap"
                            && matches!(value(row, "amount_msat"), Value::Int(n) if n > &0.into())
                            && value(row, "amount_msat") == value(target, "required_amount_msat")
                    })
                {
                    "sof.summary_all_open"
                } else if limited && declared_gap {
                    "sof.summary_declared_gap"
                } else if limited {
                    "sof.summary_gap"
                } else {
                    "sof.incomplete"
                },
            )
            .into(),
            accent: true,
        });
    }
    // A documented gap appears in all three lists. Its dedicated notice
    // covers only that warning, never a blocker or an additional finding.
    let findings = [gaps, list(gates, "warnings"), list(report, "findings")];
    let blocked = !list(gates, "blockers").is_empty();
    let has_findings = blocked || findings.iter().any(|items| !items.is_empty());
    let gap_notice_suffices = limited
        && declared_gap
        && !blocked
        && findings.into_iter().flatten().all(|finding| {
            text(finding, "code") == "missing_history" && text(finding, "severity") == "warning"
        });
    if has_findings && !gap_notice_suffices {
        blocks.push(Block::Note {
            text: t(if limited {
                "sof.summary_warning"
            } else {
                "sof.attention"
            })
            .into(),
            accent: true,
        });
    }
    if planned && !limited {
        let or = |key: &str, fallback: &str| {
            if mask {
                masked()
            } else {
                match text(purpose, key) {
                    v if v.is_empty() => fallback.to_owned(),
                    v => v,
                }
            }
        };
        blocks.push(Block::Facts(vec![
            fact(
                "planned_destination",
                t("sof.planned_destination"),
                Cell::Text(or("planned_destination", t("sof.not_specified"))),
            ),
            fact(
                "planned_note",
                t("sof.planned_note"),
                Cell::Text(or("planned_note", t("doc.none"))),
            ),
            fact(
                "fiat_purchase_note",
                t("sof.fiat_purchase_note"),
                Cell::Text(text(purpose, "fiat_purchase_note").replace("None", "")),
            ),
        ]));
    }
    let headline = if !limited
        && !planned
        && truthy(value(target, "wallet"))
        && text(target, "direction") == "inbound"
    {
        lang.tf(
            "sof.received",
            &[("wallet", &compact_label(&text(target, "wallet"), 48))],
        )
    } else if limited && !planned && text(target, "direction") == "inbound" {
        t(if truthy(value(preview, "target_is_platform")) {
            "sof.platform_deposit"
        } else {
            "sof.receipt"
        })
        .into()
    } else if planned {
        t("sof.purpose.planned_exchange_sale").into()
    } else if limited {
        t("sof.compact_amount").into()
    } else {
        t("sof.overview").into()
    };
    let headline = if (limited && truthy(value(preview, "regtest")))
        || !limited
            && rounds
                .iter()
                .any(|r| truthy(value(r, "txid")) && text(r, "network") == "regtest")
    {
        format!("{} · {headline}", t("sof.regtest"))
    } else {
        headline
    };
    sections.push(section("overview", &headline, blocks));
    let attribution = list(grades, "attribution");
    if !limited && !roots.is_empty() && roots.len() <= 5 {
        let show_shares = attribution.len() > 1 || incomplete;
        let rows = roots
            .iter()
            .map(|root| {
                let cost = fiat_cell(value(root, "fiat_value"));
                let mut cells = vec![Cell::Text(named(root)), cost, txt_or(root, "fiat_currency")];
                if show_shares {
                    cells.push(
                        attribution
                            .iter()
                            .find(|r| value(r, "source") == value(root, "id"))
                            .map(share)
                            .unwrap_or(Cell::Empty),
                    );
                }
                cells
            })
            .collect();
        let mut cols = vec![
            col("source", t("sof.col.source"), Kind::Text, 1.8),
            col("cost", t("sof.col.original_fiat"), Kind::Fiat, 1.0),
            col("currency", t("sof.col.currency"), Kind::Text, 0.5),
        ];
        if show_shares {
            cols.push(col("share", t("sof.col.share"), Kind::Percent, 1.0));
        }
        let mut summary = table("origin_summary", String::new(), cols, rows);
        summary.note = t("sof.summary_cost").into();
        let mut origin_blocks = Vec::new();
        if let Some(bar) = share_strip(
            &roots,
            attribution,
            value(allocations, "target_amount_msat"),
        ) {
            origin_blocks.push(Block::Chart(bar));
        }
        origin_blocks.push(Block::Table(summary));
        let title = if incomplete || !gaps.is_empty() {
            "sof.reported_sources"
        } else {
            "sof.where"
        };
        sections.push(section("origin_summary", t(title), origin_blocks));
    }
    // Keep authored prose. The local rule summary is represented by the
    // localized financial statement, evidence breakdown and actual findings.
    let narrative = value(report, "narrative");
    if !limited
        && text(narrative, "generated_by") != "local_rule_summary"
        && !list(narrative, "paragraphs").is_empty()
    {
        sections.push(section(
            "narrative",
            t("sof.narrative"),
            list(narrative, "paragraphs")
                .iter()
                .map(|p| note(py_str(p)))
                .collect(),
        ));
    }

    let mix = list(report, "source_mix");
    let purchases: Vec<_> = roots
        .iter()
        .filter(|n| text(n, "source_type") == "fiat_purchase")
        .collect();
    if !limited && !roots.is_empty() {
        let mut origins = table(
            "root_sources",
            String::new(),
            vec![
                col("source", t("sof.col.source"), Kind::Text, 1.95),
                col("kind", t("col.kind"), Kind::Text, 0.95),
                col("date", t("col.date"), Kind::Text, 1.65),
                col("backing", t("sof.col.backing"), Kind::Text, 1.1),
                col(
                    "allocated",
                    amount_label("sof.col.allocated"),
                    amount_kind,
                    1.0,
                ),
                col("asset", t("col.asset"), Kind::Text, 0.55),
                col("original_fiat", t("sof.col.original_fiat"), Kind::Fiat, 1.0),
                col("currency", t("sof.col.currency"), Kind::Text, 0.5),
            ],
            roots
                .iter()
                .map(|node| {
                    let support = list(graph, "edges")
                        .iter()
                        .find(|e| value(e, "from") == value(node, "id"))
                        .map(backing)
                        .filter(|b| !b.is_empty())
                        .unwrap_or_else(|| provenance(&text(node, "data_provenance"), true));
                    let amount = quantity(
                        node,
                        if present(value(node, "required_amount")) {
                            "required_amount"
                        } else {
                            "amount"
                        },
                    );
                    vec![
                        Cell::Text(named(node)),
                        Cell::Text(kind_label(&text(node, "source_type"))),
                        when(value(node, "acquired_at")),
                        Cell::Text(support),
                        amount,
                        txt_or(node, "asset"),
                        fiat_cell(value(node, "fiat_value")),
                        txt_or(node, "fiat_currency"),
                    ]
                })
                .collect(),
        );
        origins.note = t("sof.roots_note").into();
        let mut blocks = vec![Block::Table(origins)];
        if !purchases.is_empty() {
            blocks.push(Block::Table(table(
                "purchase_checks",
                t("sof.matched").into(),
                vec![
                    col("source", t("sof.col.source"), Kind::Text, 1.0),
                    col("bank", t("sof.bank_evidence"), Kind::Text, 1.1),
                ],
                purchases
                    .iter()
                    .map(|n| {
                        vec![
                            Cell::Text(named(n)),
                            Cell::Text(
                                t(if list(n, "bank_evidence").is_empty() {
                                    "sof.missing_bank"
                                } else {
                                    "sof.linked_bank"
                                })
                                .into(),
                            ),
                        ]
                    })
                    .collect(),
            )));
        }
        sections.push(section("origins", t("sof.roots"), blocks));
    }
    let explanation = value(allocations, "route_difference_explanation");
    let origin_label = |r: &Value| {
        let key = format!("sof.origin.{}", text(r, "source_type"));
        lang.get(&key).unwrap_or(t("sof.origin.unknown"))
    };
    // Use the source categories as the opening rows only when they account
    // for the exact gross requirement in a single asset.
    let itemized = !mix.is_empty()
        && gross.len() == 1
        && text(&gross[0], "asset") == asset
        && mix
            .iter()
            .try_fold(kassiber_pyjson::BigInt::from(0), |sum, r| {
                match value(r, "amount_msat") {
                    Value::Int(n) if text(r, "asset") == asset => Some(sum + n),
                    _ => None,
                }
            })
            .is_some_and(|sum| value(&gross[0], "amount_msat") == &Value::Int(sum));
    let inline_sources = limited && itemized && !truthy(value(allocations, "gross_matches_target"));
    if gross.len() == 1 && text(&gross[0], "asset") == asset {
        let root = &gross[0];
        if !truthy(value(allocations, "gross_matches_target")) {
            let mut rows = if inline_sources {
                mix.iter()
                    .map(|r| vec![Cell::Text(origin_label(r).into()), quantity(r, "amount")])
                    .collect()
            } else {
                vec![vec![
                    Cell::Text(t("sof.gross_amount").into()),
                    quantity(root, "amount"),
                ]]
            };
            let explained = matches!(
                text(explanation, "kind").as_str(),
                "booked_custody" | "network_fees"
            );
            if explained {
                for (key, caption) in [
                    ("fee", "sof.mining"),
                    ("disposal", "sof.disposal"),
                    ("own_wallet", "sof.other_wallets"),
                    ("not_continued", "sof.remainder"),
                ] {
                    if exact(value(explanation, key)).is_some_and(|d| !d.is_zero()) {
                        rows.push(vec![
                            Cell::Text(
                                t(match (limited, key) {
                                    (true, "fee") => "sof.compact_fees",
                                    (true, "disposal") => "sof.compact_outflows",
                                    _ => caption,
                                })
                                .into(),
                            ),
                            match quantity(explanation, key) {
                                Cell::Btc(v) => Cell::Btc(v.copy_negate()),
                                Cell::Count(v) => Cell::Count(-v),
                                Cell::Fraction { amount, sats } => Cell::Fraction {
                                    amount: amount.copy_negate(),
                                    sats,
                                },
                                _ => Cell::Empty,
                            },
                        ]);
                    }
                }
            }
            let mut reconciliation = table(
                "reconciliation",
                String::new(),
                vec![
                    col("movement", t("col.kind"), Kind::Text, 2.0),
                    col(
                        "amount",
                        format!("{} ({unit})", t("col.amount")),
                        amount_kind,
                        1.0,
                    ),
                ],
                rows,
            );
            reconciliation.total = Some(vec![
                Cell::Text(t(target_key).into()),
                quantity(target, "required_amount"),
            ]);
            if limited
                && explained
                && exact(value(explanation, "disposal")).is_some_and(|d| !d.is_zero())
            {
                let amount = quantity(explanation, "disposal").display(lang);
                reconciliation.note = lang.tf(
                    "sof.compact_outflow_note",
                    &[("amount", &amount), ("unit", unit)],
                );
            } else if !explained {
                reconciliation.note = lang.tf(
                    "sof.route_difference",
                    &[
                        (
                            "difference",
                            &quantity(allocations, "route_difference").display(lang),
                        ),
                        ("asset", unit),
                    ],
                );
            }
            sections.push(section(
                "reconciliation",
                t(if inline_sources && inbound && !planned && !partial {
                    "sof.compact_deposit_balance"
                } else if inline_sources {
                    "sof.compact_balance"
                } else {
                    "sof.reconciliation"
                }),
                vec![Block::Table(reconciliation)],
            ));
        }
    } else if !gross.is_empty() {
        sections.push(section(
            "reconciliation",
            t("sof.gross_amount"),
            vec![note(
                gross
                    .iter()
                    .map(|r| {
                        format!(
                            "{} {}",
                            quantity(r, "amount").display(lang),
                            text(r, "asset")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            )],
        ));
    }

    // Source categories flowing into the amount, where they add up.
    let transfers = flow::own_transfers(graph);
    let flow_picture = itemized
        .then(|| {
            let origins = mix
                .iter()
                .map(|r| {
                    let mut detail = format!("{} {unit}", quantity(r, "amount").display(lang));
                    // How many purchases or payments it took is for the detailed editions.
                    let count = int(r, "count");
                    if !limited && count > 1 {
                        detail.push_str(&format!(
                            " · {}",
                            lang.tf("sof.origin_count", &[("count", &count.to_string())])
                        ));
                    }
                    flow::Origin {
                        name: origin_label(r).into(),
                        detail,
                        known: origin_label(r) != t("sof.origin.unknown"),
                        share: 0.0,
                    }
                })
                .collect();
            flow::draw(
                flow::Flow {
                    origins,
                    wallets: transfers.map(|n| {
                        let detail = if n > 0 && (!limited || path) {
                            lang.tf("sof.own_transfers", &[("count", &n.to_string())])
                        } else {
                            String::new()
                        };
                        (t("sof.own_wallets").to_owned(), detail)
                    }),
                    amount: format!(
                        "{} {unit}",
                        quantity(target, "required_amount").display(lang)
                    ),
                    caption: t(target_key).into(),
                    date: if present(value(overview, "target_date")) {
                        lang.date(&text(overview, "target_date"))
                    } else {
                        String::new()
                    },
                    deducted: None,
                },
                &mix.iter()
                    .map(|r| value(r, "amount_msat"))
                    .collect::<Vec<_>>(),
                value(target, "required_amount_msat"),
                |msat| {
                    format!(
                        "{} {} {unit}",
                        t(if text(explanation, "kind") == "network_fees" {
                            "sof.compact_fees"
                        } else {
                            "sof.compact_difference"
                        }),
                        exact_quantity(&Value::Int(msat.into()), sats).display(lang)
                    )
                },
            )
        })
        .flatten();
    // The short PDF uses a positive list of aggregate fields. No raw text,
    // graph records, supplied titles, references or attachment metadata.
    if limited {
        sections.retain(|s| matches!(s.id, "overview" | "reconciliation"));
        // The picture names the holder's wallets. A way through nothing else
        // needs no second one.
        let told = path
            && transfers.is_some()
            && flow_picture.is_some()
            && text(route, "route") == "ordinary";
        if let Some(flow) = flow_picture {
            // The picture already shows a plain fee with exact figures.
            if text(explanation, "kind") == "network_fees" {
                sections.retain(|s| s.id != "reconciliation");
            }
            sections.insert(
                1,
                section(
                    "source_mix",
                    t("sof.reported_sources"),
                    vec![Block::Flow(flow)],
                ),
            );
        } else if !inline_sources {
            let sources = mix
                .iter()
                .map(|r| {
                    vec![
                        Cell::Text(origin_label(r).into()),
                        quantity(r, "amount"),
                        Cell::Text(if sats {
                            "sats".into()
                        } else {
                            text(r, "asset")
                        }),
                    ]
                })
                .collect::<Vec<_>>();
            let origins = if sources.is_empty() {
                note(t("sof.no_sources"))
            } else {
                Block::Table(table(
                    "source_mix",
                    String::new(),
                    vec![
                        col("kind", t("sof.col.source"), Kind::Text, 2.0),
                        col("amount", t("col.amount"), amount_kind, 1.2),
                        col("asset", t("col.asset"), Kind::Text, 0.6),
                    ],
                    sources,
                ))
            };
            sections.insert(
                1,
                section("source_mix", t("sof.reported_sources"), vec![origins]),
            );
        }
        let term = |v: &Value, k: &str| {
            lang.get(&format!("sof.claim.{}", text(v, k)))
                .unwrap_or("—")
        };
        let money = |row: &Value, key: &str| {
            exact(value(row, key))
                .map(|d| format!("{} EUR", lang.number(&d, 2)))
                .unwrap_or_else(|| "—".into())
        };
        // Number only the purchases the recipient can see. A lone purchase
        // needs no number, even if it is the tenth one in the private case.
        let mut references = Vec::new();
        for item in list(statement, "purchases")
            .iter()
            .chain(list(statement, "documents"))
        {
            let id = value(item, "reference");
            if truthy(id) && !references.contains(&id) {
                references.push(id);
            }
        }
        let claim_label = |name: &str, item: &Value| {
            if references.len() > 1 {
                if let Some(i) = references
                    .iter()
                    .position(|id| *id == value(item, "reference"))
                {
                    return format!("{name} {}", i + 1);
                }
            }
            name.to_owned()
        };
        let mut blocks = Vec::new();
        let purchases = list(statement, "purchases");
        let grouped = purchases.len() > 1
            && purchases.iter().all(|p| {
                list(p, "origins").is_empty()
                    && text(p, "availability") == text(&purchases[0], "availability")
                    && matches!(text(p, "availability").as_str(), "unknown" | "unavailable")
            });
        for p in purchases {
            let mut title = if purchases.len() == 1 && references.len() <= 1 {
                t("sof.claim.single_purchase").to_owned()
            } else {
                claim_label(t("sof.claim.purchase"), p)
            };
            if present(value(p, "date")) {
                title.push_str(&format!(" · {}", lang.date(&text(p, "date"))));
            }
            let btc = value(p, "btc_msat");
            if present(btc) {
                let amount = exact_quantity(btc, sats).display(lang);
                title.push_str(&format!(
                    " · {amount} {}",
                    if sats { "sats" } else { "BTC" }
                ));
            }
            blocks.push(Block::Facts(vec![fact(
                "purchase",
                &title,
                Cell::Text(money(p, "eur")),
            )]));
            // Explain the scope identically regardless of any private purchases.
            if purchases.len() == 1 {
                blocks.push(note(t(if present(btc) {
                    "sof.claim.quantity_scope"
                } else {
                    "sof.claim.purchase_scope"
                })));
            }
            for origin in list(p, "origins") {
                let mut name = term(origin, "kind").to_owned();
                if present(value(origin, "from")) {
                    name.push_str(&format!(" · {}", term(origin, "from")));
                }
                blocks.push(Block::Facts(vec![fact(
                    "funding",
                    &name,
                    Cell::Text(money(origin, "eur")),
                )]));
            }
            if !grouped && text(p, "availability") != "declared" {
                blocks.push(note(format!(
                    "{} · {}",
                    t("sof.claim.funding"),
                    term(p, "availability")
                )));
            }
        }
        if purchases.len() > 1 {
            // Sum only voluntarily shared amounts, even in a larger case.
            if let Some(sum) = purchases.iter().try_fold(Decimal::zero(), |sum, p| {
                sum.add(&exact(value(p, "eur"))?, &DECIMAL).ok()
            }) {
                blocks.push(Block::Facts(vec![fact(
                    "purchase_total",
                    t("sof.claim.total"),
                    Cell::Text(format!("{} EUR", lang.number(&sum, 2))),
                )]));
            }
        }
        if grouped {
            blocks.push(note(format!(
                "{} · {}",
                t("sof.claim.funding"),
                term(&purchases[0], "availability")
            )));
        }
        let sale = value(statement, "sale");
        if truthy(sale) {
            blocks.push(Block::Facts(vec![fact(
                "sale",
                &format!(
                    "{} · {}",
                    t("sof.claim.sale"),
                    lang.date(&text(sale, "date"))
                ),
                Cell::Text(money(sale, "net_eur")),
            )]));
        }
        for doc in list(statement, "documents") {
            let label = claim_label(term(doc, "role"), doc);
            let mut desc = term(doc, "kind").to_owned();
            if truthy(value(doc, "number")) {
                desc.push_str(&format!(
                    " · {} {}",
                    t("sof.claim.original"),
                    text(doc, "number")
                ));
            }
            blocks.push(Block::Facts(vec![fact(
                "document",
                &label,
                Cell::Text(desc),
            )]));
        }
        if !blocks.is_empty() {
            sections.push(section("statement", t("sof.claim.title"), blocks));
        }
        if path {
            let from_exchange = !mixed
                && gross.len() == 1
                && !roots.is_empty()
                && roots.iter().all(|r| {
                    text(r, "source_type") == "fiat_purchase"
                        && text(r, "data_provenance") == "platform_export"
                });
            let step = |label: &str, detail: String| {
                Block::Facts(vec![fact("step", label, Cell::Text(detail))])
            };
            let mut steps = vec![if from_exchange {
                let amount = format!("{} {unit}", quantity(&gross[0], "amount").display(lang));
                step(
                    t("sof.origin.fiat_purchase"),
                    lang.tf("sof.path.purchases", &[("amount", &amount)]),
                )
            } else {
                step(t("sof.reported_sources"), t("sof.path.origin").into())
            }];
            if list(graph, "edges")
                .iter()
                .any(|e| text(e, "link_type") == "self_transfer")
            {
                steps.push(step(t("sof.path.transfer"), t("sof.path.custody").into()));
            }
            if truthy(value(route, "shared")) {
                steps.push(step(t("sof.shared"), t("sof.path.shared").into()));
            }
            steps.push(if planned || partial || !inbound {
                step(t(target_key), t("sof.path.amount").into())
            } else {
                let amount = format!(
                    "{} {unit}",
                    quantity(target, "required_amount").display(lang)
                );
                step(
                    t(target_key),
                    lang.tf("sof.path.received", &[("amount", &amount)]),
                )
            });
            if !mixed && !incomplete && gaps.is_empty() && gross.len() == 1 && asset == "BTC" {
                let origin = if let [only] = mix {
                    origin_label(only)
                } else {
                    t("sof.col.sources")
                };
                if let Some(mut map) = journey::compact(
                    route,
                    (
                        origin,
                        format!("{} {unit}", quantity(&gross[0], "amount").display(lang)),
                        value(&gross[0], "amount_msat"),
                    ),
                    (
                        t(target_key),
                        format!(
                            "{} {unit}",
                            quantity(target, "required_amount").display(lang)
                        ),
                    ),
                    lang,
                    sats,
                    text(options, "diagram_detail") == "detailed",
                ) {
                    if truthy(value(route, "shared"))
                        || matches!(text(route, "route").as_str(), "parallel" | "shared")
                    {
                        map.push(note(t("sof.path.shared")));
                    }
                    steps = map;
                }
            }
            // A short diagram and its explanation can share the amount page.
            // Keep a dedicated page for longer statements and ID lists.
            let standalone = !citations.is_empty()
                || sections.iter().any(|s| s.id == "statement")
                || !matches!(steps.first(), Some(Block::Sankey(_)));
            if !told {
                sections.push(Section {
                    page_break: standalone,
                    ..section("payment_path", t("sof.path.title"), steps)
                });
            }
            if !citations.is_empty() {
                sections.push(section("path_references", t("sof.path.refs"), citations));
            }
        }
        let mut scope = vec![t(if has_grade("owner_confirmed") {
            "sof.compact_owner"
        } else if has_grade("owner_at_source") {
            "sof.compact_owner_source"
        } else {
            "sof.compact_origin"
        })];
        scope.push(t(if path {
            "sof.compact_route_scope"
        } else {
            "sof.compact_summary_scope"
        }));
        if truthy(statement) && truthy(value(preview, "attachments")) {
            scope.push(t("sof.claim.enclosed"));
        }
        let scope = section("scope", t("sof.compact_scope"), vec![note(scope.join(" "))]);
        // The figures come first. The basis closes the opening page, which
        // may circulate without a later path or statement.
        let end = sections
            .iter()
            .position(|s| s.page_break)
            .unwrap_or(sections.len());
        sections.insert(end, scope);
        return Document {
            kind: "source_funds",
            title: title.into(),
            kicker: String::new(),
            book: String::new(),
            // Repeat the same recipient-safe subject on continuation pages.
            period: headline,
            period_start: String::new(),
            period_end: String::new(),
            generated_at: text(model, "generated_at"),
            input_version: None,
            fiat: currency,
            country,
            lang,
            watermark: None,
            privacy_mode: true,
            sections,
        };
    }

    // 3a. Evidence grades, when the case was saved with them
    if truthy(grades) {
        let grade_name = |raw: &str| {
            lang.get(&format!("sof.grade.{raw}"))
                .map(str::to_owned)
                .unwrap_or_else(|| label(raw))
        };
        let mut blocks = vec![Block::Table(table(
            "evidence_grades",
            String::new(),
            vec![
                col("grade", t("sof.col.grade"), Kind::Text, 1.8),
                col(
                    "amount",
                    format!("{} ({unit})", t("col.amount")),
                    amount_kind,
                    1.1,
                ),
            ],
            list(grades, "breakdown")
                .iter()
                .filter(|row| truthy(value(row, "amount_msat")))
                .map(|row| {
                    vec![
                        Cell::Text(grade_name(&text(row, "grade"))),
                        quantity(row, "amount"),
                    ]
                })
                .collect(),
        ))];
        if attribution.len() > 1 {
            let mut title = t("sof.attribution").to_owned();
            if let Some(mut chart) = attribution_chart(attribution, &reference) {
                chart.title = std::mem::take(&mut title);
                blocks.push(Block::Chart(chart));
            }
            blocks.push(Block::Table(table(
                "attribution",
                title,
                vec![
                    col("source", t("sof.col.source"), Kind::Text, 1.8),
                    col(
                        "amount",
                        format!("{} ({unit})", t("col.amount")),
                        amount_kind,
                        1.1,
                    ),
                    col("share", t("sof.col.share"), Kind::Percent, 0.7),
                ],
                attribution
                    .iter()
                    .map(|row| {
                        vec![
                            Cell::Text(format!(
                                "{}  {}",
                                reference(&text(row, "source")),
                                text(row, "label")
                            )),
                            quantity(row, "amount"),
                            share(row),
                        ]
                    })
                    .collect(),
            )));
        }
        if attribution.len() > 1 || !rounds.is_empty() {
            blocks.push(note(t("sof.pool")));
        }
        sections.push(Section {
            lead: t("sof.grades_lead").into(),
            ..section("evidence_grades", t("sof.grades"), blocks)
        });
    }

    // State the amount associated with each evidence type, without a score.
    let mut checks = Vec::new();
    for row in breakdown.iter().filter(|r| truthy(value(r, "amount_msat"))) {
        let grade = text(row, "grade");
        checks.push(Fact {
            accent: matches!(grade.as_str(), "owner_declared_gap" | "untraced"),
            ..fact(
                "coverage",
                lang.get(&format!("sof.grade.{grade}"))
                    .unwrap_or(t("sof.col.grade")),
                Cell::Text(format!("{} {unit}", quantity(row, "amount").display(lang))),
            )
        });
    }
    let (purchase_count, matched) =
        crate::source_funds_grades::purchase_counts(list(graph, "nodes"));
    let needs_bank = matched < purchase_count;
    if !purchases.is_empty() {
        checks.push(Fact {
            accent: needs_bank,
            ..fact(
                "bank",
                t("sof.matched"),
                Cell::Text(format!("{matched} / {purchase_count}")),
            )
        });
    }
    checks.push(fact(
        "files",
        t("sof.evidence_files"),
        Cell::Count(attachments.len() as i64),
    ));
    let mut proof = vec![Block::Facts(checks)];
    if needs_bank {
        proof.push(Block::Note {
            text: t("sof.fiat_limit").into(),
            accent: true,
        });
    }
    sections.push(section("coverage", t("sof.support"), proof));
    // Several wallet entries may describe the same transaction. Match
    // only explicitly disclosed identifiers, never names or timestamps.
    let mut by_id = std::collections::BTreeMap::<String, Vec<String>>::new();
    for row in list(graph, "nodes") {
        if text(row, "node_type") == "transaction" && truthy(value(row, "external_id")) {
            by_id
                .entry(text(row, "external_id"))
                .or_default()
                .push(reference(&text(row, "id")));
        }
    }
    for entries in by_id.values_mut() {
        entries.sort();
        entries.dedup();
    }
    // A wallet-neutral remix can have no transaction row of its own.
    for (i, round) in rounds.iter().enumerate() {
        if truthy(value(round, "txid")) {
            by_id
                .entry(text(round, "txid"))
                .or_insert_with(|| vec![lang.tf("sof.round_ref", &[("n", &(i + 1).to_string())])]);
        }
    }
    let entries_for = |id: &str| {
        by_id
            .get(id)
            .map(|refs| refs.join(", "))
            .unwrap_or_default()
    };
    let guide = t(if txids.is_empty() {
        "sof.hidden_ids"
    } else {
        "sof.ref_guide"
    });
    if let Some(picture) = flow_picture {
        let picture = Block::Flow(picture);
        match sections.iter_mut().find(|s| s.id == "origin_summary") {
            Some(origins) => {
                // The strip says the same with less.
                origins.blocks.retain(|b| !matches!(b, Block::Chart(_)));
                origins.blocks.insert(0, picture);
            }
            None => sections.push(section(
                "origin_summary",
                t("sof.reported_sources"),
                vec![picture],
            )),
        }
    }
    if !mixed {
        if let Some(mut view) = journey::overview(
            report,
            &refs,
            lang,
            sats,
            shown("flow_links"),
            t(target_key),
        ) {
            view.lead = format!("{} {guide}", view.lead).trim().to_owned();
            sections.push(view);
        }
    }
    if !rounds.is_empty() {
        let round_time = |r: &Value| {
            let time = text(r, "occurred_at");
            if let Some(seconds) = time
                .get(16..19)
                .filter(|v| v.starts_with(':') && v[1..].bytes().all(|c| c.is_ascii_digit()))
            {
                Cell::Text(
                    lang.date_time(&time)
                        .replace(" UTC", &format!("{seconds} UTC")),
                )
            } else {
                when(value(r, "occurred_at"))
            }
        };
        let mut blocks = Vec::new();
        let data = rounds
            .iter()
            .map(|row| {
                let kind = text(row, "classification");
                let explanation = lang
                    .get(&format!("sof.round.{kind}"))
                    .map(str::to_owned)
                    .unwrap_or_else(|| label(&kind));
                vec![
                    round_time(row),
                    quantity(row, "own_in"),
                    quantity(row, "own_out"),
                    quantity(row, "network_fee"),
                    quantity(
                        row,
                        if matches!(kind.as_str(), "income" | "acquisition") {
                            "acquisition"
                        } else {
                            "disposal"
                        },
                    ),
                    Cell::Text(explanation),
                ]
            })
            .collect();
        blocks.push(Block::Table(table(
            "shared_transactions",
            String::new(),
            vec![
                col("date", t("col.date"), Kind::Text, 1.75),
                col("own_in", amount_label("sof.own_in"), amount_kind, 1.1),
                col("own_out", amount_label("sof.own_out"), amount_kind, 1.1),
                col("network_fee", amount_label("sof.mining"), amount_kind, 1.1),
                col("other", amount_label("sof.other"), amount_kind, 1.1),
                col("classification", t("sof.classification"), Kind::Text, 1.4),
            ],
            data,
        )));
        // Counts describe the entire observed transaction. The amounts above
        // cover only the holder. Older snapshots have no dimensions.
        let visible: Vec<_> = rounds.iter().filter(|r| truthy(value(r, "txid"))).collect();
        if !visible.is_empty() {
            let shape = |r: &Value| match (int(r, "input_count"), int(r, "output_count")) {
                (i, o) if i > 0 && o > 0 => Cell::Text(format!("{i} × {o}")),
                _ => Cell::Empty,
            };
            let dimensions = visible.iter().any(|r| shape(r) != Cell::Empty);
            let mut columns = vec![
                col("date", t("col.date"), Kind::Text, 1.7),
                col("entries", t("sof.entries"), Kind::Text, 1.4),
            ];
            if dimensions {
                columns.push(col("shape", t("sof.dimensions"), Kind::Text, 1.6));
            }
            columns.push(col("txid", t("sof.col.txid"), Kind::Code, 2.0));
            let rows = visible
                .iter()
                .map(|r| {
                    let mut row = vec![round_time(r), Cell::Text(entries_for(&text(r, "txid")))];
                    if dimensions {
                        row.push(shape(r));
                    }
                    row.push(txt_or(r, "txid"));
                    row
                })
                .collect();
            blocks.push(Block::Table(table(
                "shared_txids",
                t("sof.whole_tx").into(),
                columns,
                rows,
            )));
        }
        sections.push(Section {
            lead: t("sof.shared_lead").into(),
            ..section("shared_transactions", t("sof.shared"), blocks)
        });
    }

    // A dense or unresolved graph cannot be simplified without inventing
    // connections. Preserve the reviewed endpoints in a table in that case.
    let flow = value(report, "simplified_flow");
    let detailed = text(options, "diagram_detail") == "detailed";
    let levels = list(flow, "levels");
    if !sections.iter().any(|s| s.id == "journey") {
        let links = list(flow, "edges");
        let mut blocks = Vec::new();
        let show_table = shown("flow_links") && !links.is_empty();
        if links.is_empty() {
            blocks.push(note(t("sof.no_flow")));
        } else if show_table {
            let names: std::collections::BTreeMap<_, _> = levels
                .iter()
                .flat_map(|l| list(l, "nodes"))
                .map(|node| {
                    let id = text(node, "id");
                    let name = if truthy(value(node, "wallet")) {
                        text(node, "wallet")
                    } else {
                        text(node, "label")
                    };
                    let label = format!(
                        "{}  {}",
                        reference(&id),
                        compact_label(&name, if detailed { 42 } else { 28 })
                    );
                    (id, label)
                })
                .collect();
            let endpoint = |e: &Value, key: &str| {
                let id = text(e, key);
                Cell::Text(names.get(&id).cloned().unwrap_or_else(|| reference(&id)))
            };
            let rows = links
                .iter()
                .map(|edge| {
                    let detail = if truthy(value(edge, "deferred_privacy_hop")) {
                        t("sof.privacy_deferred").into()
                    } else if truthy(value(edge, "evidence_grade")) {
                        evidence(edge)
                    } else {
                        kind_label(&text(edge, "link_type"))
                    };
                    vec![
                        endpoint(edge, "from"),
                        endpoint(edge, "to"),
                        quantity(edge, "amount"),
                        Cell::Text(if sats {
                            "sats".into()
                        } else {
                            text(edge, "asset")
                        }),
                        Cell::Text(detail),
                    ]
                })
                .collect();
            blocks.push(Block::Table(table(
                "route_records",
                String::new(),
                vec![
                    col("from", t("sof.col.from"), Kind::Text, 1.35),
                    col("to", t("sof.col.to"), Kind::Text, 1.35),
                    col("amount", t("col.amount"), amount_kind, 1.1),
                    col("asset", t("col.asset"), Kind::Text, 0.65),
                    col("details", t("sof.col.details"), Kind::Text, 1.25),
                ],
                rows,
            )));
        }
        let deferred = list(flow, "deferred_privacy_hops").len();
        if deferred > 0 {
            blocks.push(note(lang.tf(
                "sof.deferred_hops",
                &[("count", &lang.integer(deferred as i128))],
            )));
        }
        if !blocks.is_empty() {
            sections.push(Section {
                lead: if show_table {
                    guide.into()
                } else {
                    String::new()
                },
                page_break: show_table,
                ..section("route_records", t("sof.path.title"), blocks)
            });
        }
    }

    // 5. Data sources
    let sources = table(
        "data_sources",
        String::new(),
        vec![
            col("name", t("sof.col.name"), Kind::Text, 1.4),
            col("kind", t("col.kind"), Kind::Text, 0.9),
            col("provenance", t("sof.col.provenance"), Kind::Text, 0.8),
            col("transactions", t("col.transactions"), Kind::Count, 0.8),
            col("sources", t("sof.col.sources"), Kind::Count, 0.6),
            col("assets", t("col.assets"), Kind::Text, 0.7),
            col("period", t("at.period"), Kind::Text, 1.7),
        ],
        list(report, "data_sources")
            .iter()
            .map(|item| {
                let key = text(item, "provenance");
                let period = if value(item, "first_seen") == value(item, "last_seen") {
                    when(value(item, "first_seen")).display(lang)
                } else if truthy(value(item, "first_seen")) || truthy(value(item, "last_seen")) {
                    format!(
                        "{} – {}",
                        when(value(item, "first_seen")).display(lang),
                        when(value(item, "last_seen")).display(lang)
                    )
                } else {
                    String::new()
                };
                vec![
                    txt_or(item, "label"),
                    Cell::Text(kind_label(&text(item, "kind"))),
                    Cell::Text(provenance(&key, int(item, "source_count") > 0)),
                    Cell::Count(int(item, "transaction_count")),
                    Cell::Count(int(item, "source_count")),
                    Cell::Text(
                        list(item, "assets")
                            .iter()
                            .map(py_str)
                            .collect::<Vec<_>>()
                            .join(", "),
                    ),
                    Cell::Text(period),
                ]
            })
            .collect(),
    );
    sections.push(Section {
        page_break: levels.len() >= 10 && !detailed,
        ..section(
            "data_sources",
            t("sof.data_sources"),
            vec![
                range_note,
                if sources.rows.is_empty() {
                    note(t("sof.no_data_sources"))
                } else {
                    Block::Table(sources)
                },
            ],
        )
    });

    // 6. Open findings. Reminders to check the case belong in the app.
    let mut blocks = Vec::new();
    // Export eligibility is an internal guard, not a verdict for recipients.
    if !list(gates, "warnings").is_empty() || !list(gates, "blockers").is_empty() {
        blocks.push(Block::Facts(vec![
            Fact {
                accent: !list(gates, "blockers").is_empty(),
                ..fact(
                    "blockers",
                    t("sof.blockers"),
                    Cell::Count(list(gates, "blockers").len() as i64),
                )
            },
            fact(
                "warnings",
                t("sof.warnings"),
                Cell::Count(list(gates, "warnings").len() as i64),
            ),
        ]));
    }
    let findings = list(report, "findings");
    if !findings.is_empty() {
        blocks.push(Block::Table(table(
            "findings",
            t("sof.findings").into(),
            vec![
                col("severity", t("sof.col.severity"), Kind::Text, 0.7),
                col("code", t("at.col.code"), Kind::Code, 1.1),
                col("message", t("at.col.message"), Kind::Text, 3.0),
                col("reference", t("at.col.reference"), Kind::Code, 1.2),
            ],
            findings
                .iter()
                .map(|finding| {
                    let mut message = text(finding, "message");
                    let next = value(finding, "next_step");
                    if truthy(value(next, "headline")) {
                        message = format!(
                            "{message} {}: {}",
                            t("sof.next_step"),
                            text(next, "headline")
                        );
                    }
                    vec![
                        txt_or(finding, "severity"),
                        txt_or(finding, "code"),
                        Cell::Text(message),
                        txt_or(finding, "ref"),
                    ]
                })
                .collect(),
        )));
    }
    if !blocks.is_empty() {
        sections.push(section("review_gates", t("sof.review_gates"), blocks));
    }

    // 7. Missing history and gaps, when there are any
    if !gaps.is_empty() {
        sections.push(Section {
            lead: t("sof.gaps_lead").into(),
            ..section(
                "gaps",
                t("sof.gaps"),
                vec![Block::Table(table(
                    "gaps",
                    String::new(),
                    vec![
                        col("severity", t("sof.col.severity"), Kind::Text, 0.7),
                        col("gap", t("sof.col.gap"), Kind::Text, 3.0),
                        col("amount", amount_label("col.amount"), amount_kind, 1.1),
                        col("asset", t("col.asset"), Kind::Text, 0.5),
                        col("reference", t("at.col.reference"), Kind::Code, 1.3),
                    ],
                    gaps.iter()
                        .map(|gap| {
                            vec![
                                txt_or(gap, "severity"),
                                txt_or(gap, "message"),
                                quantity(gap, "amount"),
                                txt_or(gap, "asset"),
                                txt_or(gap, "ref"),
                            ]
                        })
                        .collect(),
                ))],
            )
        });
    }

    // 8. Source mix
    let mut blocks = Vec::new();
    let legacy = mix
        .iter()
        .any(|row| matches!(value(row, "asset"), Value::Null));
    if legacy {
        blocks.push(note(t("sof.legacy")));
    }
    if mix.is_empty() {
        blocks.push(note(t("sof.no_sources")));
    } else {
        blocks.push(Block::Table(table(
            "source_mix",
            String::new(),
            vec![
                col("source", t("sof.col.source"), Kind::Text, 1.8),
                col("amount", amount_label("col.amount"), amount_kind, 1.1),
                col("asset", t("col.asset"), Kind::Text, 0.6),
                col("share", t("sof.col.share"), Kind::Percent, 0.7),
                col("count", t("sof.col.count"), Kind::Count, 0.6),
            ],
            mix.iter()
                .map(|row| {
                    let asset = value(row, "asset");
                    vec![
                        Cell::Text(kind_label(&text(row, "source_type"))),
                        quantity(row, "amount"),
                        if present(asset) {
                            Cell::Text(py_str(asset))
                        } else {
                            Cell::Text(text(allocations, "asset"))
                        },
                        if present(asset) {
                            exact(value(row, "percent_of_target"))
                                .map(Cell::Percent)
                                .unwrap_or(Cell::Empty)
                        } else {
                            Cell::Empty
                        },
                        Cell::Count(int(row, "count")),
                    ]
                })
                .collect(),
        )));
    }
    sections.push(section("source_mix", t("sof.source_mix"), blocks));

    let mut appendices = Vec::new();
    // 9. The wide detail tables, on landscape pages, unless omitted
    let levels_data = list(report, "flow_levels");
    let nodes_by_id: Vec<(String, &Value)> = list(graph, "nodes")
        .iter()
        .filter(|n| truthy(value(n, "id")))
        .map(|n| (text(n, "id"), n))
        .collect();
    let graph_node = |id: &str| nodes_by_id.iter().find(|(k, _)| k == id).map(|(_, n)| *n);
    if shown("flow_levels") && !shown("transaction_details") {
        let rows: Vec<Vec<Cell>> = levels_data
            .iter()
            .flat_map(|level| {
                list(level, "nodes").iter().map(move |node| {
                    let kind = ["source_type", "direction", "node_type"]
                        .iter()
                        .map(|k| text(node, k))
                        .find(|v| !v.is_empty() && v != "None")
                        .unwrap_or_default();
                    let required = value(node, "required_amount");
                    let time = if truthy(value(node, "occurred_at")) {
                        value(node, "occurred_at")
                    } else {
                        value(node, "acquired_at")
                    };
                    vec![
                        txt_or(level, "level"),
                        Cell::Text(role_label(&text(level, "role"))),
                        Cell::Text(named(node)),
                        Cell::Text(kind_label(&kind)),
                        when(time),
                        quantity(
                            node,
                            if matches!(required, Value::Null) {
                                "amount"
                            } else {
                                "required_amount"
                            },
                        ),
                        txt_or(node, "asset"),
                    ]
                })
            })
            .collect();
        appendices.push(Section {
            landscape: true,
            ..section(
                "flow_levels",
                t("sof.flow_levels"),
                vec![if rows.is_empty() {
                    note(t("sof.no_flow_levels"))
                } else {
                    Block::Table(table(
                        "flow_levels",
                        String::new(),
                        vec![
                            col("level", t("sof.col.level"), Kind::Text, 0.4),
                            col("role", t("sof.col.role"), Kind::Text, 0.9),
                            col("node", t("sof.col.node"), Kind::Text, 2.0),
                            col("kind", t("col.kind"), Kind::Text, 1.1),
                            col("date", t("col.date"), Kind::Text, 1.1),
                            col("amount", amount_label("col.amount"), amount_kind, 1.1),
                            col("asset", t("col.asset"), Kind::Text, 0.5),
                        ],
                        rows,
                    ))
                }],
            )
        });
    }
    if shown("transaction_details") {
        // The same funds can occur on several branches, even within a
        // single level. Keep the valuation on its row and never sum levels.
        let mut rows = Vec::new();
        for level in levels_data {
            let nodes = list(level, "nodes");
            for node in nodes {
                let full = graph_node(&text(node, "id"));
                let pick = |key: &str| {
                    let own = value(node, key);
                    if present(own) {
                        own.clone()
                    } else {
                        full.map(|f| value(f, key).clone()).unwrap_or(Value::Null)
                    }
                };
                let is_source = text(node, "node_type") == "source";
                let direction = py_str(&pick("direction")).replace("None", "");
                let inbound = is_source || direction == "inbound";
                let required = value(node, "required_amount");
                let amount = quantity(
                    node,
                    if matches!(required, Value::Null) {
                        "amount"
                    } else {
                        "required_amount"
                    },
                );
                let fee = pick("fee");
                let fee = match exact(&fee) {
                    Some(d) if d.is_positive() => {
                        if present(value(node, "fee_msat")) {
                            quantity(node, "fee")
                        } else {
                            amt(&fee)
                        }
                    }
                    _ => Cell::Empty,
                };
                let origin = provenance(
                    &py_str(&pick("data_provenance")).replace("None", ""),
                    is_source,
                );
                let fiat_value = match get(node, "fiat_value_allocated") {
                    Some(v) => v,
                    None => value(node, "fiat_value"),
                };
                let time = if truthy(value(node, "occurred_at")) {
                    value(node, "occurred_at")
                } else {
                    value(node, "acquired_at")
                };
                rows.push(vec![
                    txt_or(level, "level"),
                    Cell::Text(reference(&text(node, "id"))),
                    when(time),
                    if is_source {
                        txt_or(node, "label")
                    } else {
                        txt_or(node, "wallet")
                    },
                    Cell::Text(if is_source {
                        kind_label(&text(node, "source_type"))
                    } else {
                        lang.get(&format!("direction.{direction}"))
                            .map(str::to_owned)
                            .unwrap_or_else(|| label(&direction))
                    }),
                    if inbound { amount.clone() } else { Cell::Empty },
                    if inbound { Cell::Empty } else { amount },
                    fee,
                    txt_or(node, "asset"),
                    fiat_cell(fiat_value),
                    txt_or(node, "fiat_currency"),
                    txt_or(node, "external_id"),
                    Cell::Text(origin),
                ]);
            }
        }
        let blocks = if rows.is_empty() {
            vec![note(t("sof.no_transactions"))]
        } else {
            vec![
                note(t("sof.details_lead")),
                Block::Table(table(
                    "transaction_details",
                    String::new(),
                    vec![
                        col("level", t("sof.col.level"), Kind::Text, 0.4),
                        col("id", "#", Kind::Text, 0.6),
                        col("date", t("col.date"), Kind::Text, 1.75),
                        col("source", t("sof.col.source"), Kind::Text, 1.1),
                        col("kind", t("col.kind"), Kind::Text, 0.8),
                        col(
                            "inbound",
                            amount_label("direction.inbound"),
                            amount_kind,
                            1.0,
                        ),
                        col(
                            "outbound",
                            amount_label("direction.outbound"),
                            amount_kind,
                            1.0,
                        ),
                        col("fee", amount_label("col.fee"), amount_kind, 0.9),
                        col("asset", t("col.asset"), Kind::Text, 0.5),
                        col("fiat", t("sof.fiat_value"), Kind::Fiat, 0.9),
                        col("currency", t("sof.col.currency"), Kind::Text, 0.5),
                        col("reference", t("sof.id_or_ref"), Kind::Code, 1.6),
                        col("data_source", t("sof.col.provenance"), Kind::Text, 0.7),
                    ],
                    rows,
                )),
            ]
        };
        appendices.push(Section {
            landscape: true,
            ..section("transaction_details", t("sof.transaction_details"), blocks)
        });
    }
    let endpoint = |id: &Value| {
        let id = py_str(id);
        let name = graph_node(&id)
            .map(|n| {
                if truthy(value(n, "wallet")) {
                    text(n, "wallet")
                } else {
                    text(n, "label")
                }
            })
            .unwrap_or_default();
        format!("{}  {name}", reference(&id))
    };
    if shown("flow_links") {
        let edges = list(graph, "edges");
        appendices.push(Section {
            landscape: true,
            ..section(
                "flow_links",
                t("sof.flow_links"),
                if edges.is_empty() {
                    vec![note(t("sof.no_links"))]
                } else {
                    vec![
                        note(t("sof.links_reviewed")),
                        Block::Table(table(
                            "flow_links",
                            String::new(),
                            vec![
                                col("kind", t("col.kind"), Kind::Text, 0.9),
                                col("from", t("sof.col.from"), Kind::Text, 1.15),
                                col("to", t("sof.col.to"), Kind::Text, 1.05),
                                col("amount", amount_label("col.amount"), amount_kind, 1.0),
                                col("asset", t("col.asset"), Kind::Text, 0.5),
                                col("method", t("sof.col.method"), Kind::Text, 1.35),
                                col("grade", t("sof.col.grade"), Kind::Text, 1.6),
                                col("explanation", t("sof.col.explanation"), Kind::Text, 1.3),
                            ],
                            edges
                                .iter()
                                .map(|edge| {
                                    let kind = text(edge, "link_type");
                                    let explanation = match text(edge, "explanation") {
                                        e if !e.is_empty() && e != "None" => e,
                                        _ if truthy(value(edge, "shared_transaction")) => {
                                            t("sof.shared").into()
                                        }
                                        _ if text(edge, "source_backing") == "exchange_record"
                                            || matches!(
                                                kind.as_str(),
                                                "self_transfer" | "exchange_transfer"
                                            ) =>
                                        {
                                            String::new()
                                        }
                                        _ => lang
                                            .get(&format!("sof.link.{kind}"))
                                            .unwrap_or("")
                                            .to_owned(),
                                    };
                                    vec![
                                        Cell::Text(kind_label(&kind)),
                                        Cell::Text(endpoint(value(edge, "from"))),
                                        Cell::Text(endpoint(value(edge, "to"))),
                                        quantity(edge, "allocation_amount"),
                                        txt_or(edge, "asset"),
                                        Cell::Text(kind_label(&text(edge, "method"))),
                                        Cell::Text(evidence(edge)),
                                        Cell::Text(explanation),
                                    ]
                                })
                                .collect(),
                        )),
                    ]
                },
            )
        });
    }
    if shown("graph_nodes") {
        let nodes = list(graph, "nodes");
        appendices.push(Section {
            landscape: true,
            ..section(
                "graph_nodes",
                t("sof.graph_nodes"),
                vec![if nodes.is_empty() {
                    note(t("sof.no_nodes"))
                } else {
                    Block::Table(table(
                        "graph_nodes",
                        String::new(),
                        vec![
                            col("kind", t("col.kind"), Kind::Text, 0.9),
                            col("label", t("sof.col.node"), Kind::Text, 1.5),
                            col("date", t("col.date"), Kind::Text, 1.0),
                            col("asset", t("col.asset"), Kind::Text, 0.5),
                            col("amount", amount_label("col.amount"), amount_kind, 1.0),
                            col("details", t("sof.col.details"), Kind::Text, 2.4),
                        ],
                        nodes
                            .iter()
                            .map(|node| {
                                let source = text(node, "node_type") == "source";
                                let mut details = Vec::new();
                                if source {
                                    if present(value(node, "review_state")) {
                                        details.push(kind_label(&text(node, "review_state")));
                                    }
                                    if present(value(node, "fiat_value")) {
                                        details.push(lang.tf(
                                            "sof.original_fiat",
                                            &[(
                                                "value",
                                                &format!(
                                                        "{} {}",
                                                        fiat_cell(value(node, "fiat_value"))
                                                            .display(lang),
                                                        text(node, "fiat_currency")
                                                    ),
                                            )],
                                        ));
                                    }
                                } else {
                                    if truthy(value(node, "wallet")) {
                                        details.push(lang.tf(
                                            "sof.wallet",
                                            &[("wallet", &text(node, "wallet"))],
                                        ));
                                    }
                                    if truthy(value(node, "direction")) {
                                        let d = text(node, "direction");
                                        details.push(
                                            lang.get(&format!("direction.{d}"))
                                                .map(str::to_owned)
                                                .unwrap_or_else(|| label(&d)),
                                        );
                                    }
                                }
                                if source {
                                    let payment = value(node, "btcpay_reference");
                                    for (key, caption) in [
                                        ("order_id", "sof.btcpay.order"),
                                        ("invoice_id", "sof.btcpay.invoice"),
                                    ] {
                                        if truthy(value(payment, key)) {
                                            details.push(format!(
                                                "{} {}",
                                                t(caption),
                                                text(payment, key)
                                            ));
                                        }
                                    }
                                }
                                if truthy(value(node, "description")) {
                                    details.push(text(node, "description"));
                                }
                                vec![
                                    Cell::Text(if source {
                                        match text(node, "source_type") {
                                            st if !st.is_empty() && st != "None" => kind_label(&st),
                                            _ => t("sof.source").into(),
                                        }
                                    } else {
                                        t("sof.transaction").into()
                                    }),
                                    Cell::Text(named(node)),
                                    when(if source {
                                        value(node, "acquired_at")
                                    } else {
                                        value(node, "occurred_at")
                                    }),
                                    txt_or(node, "asset"),
                                    quantity(node, "required_amount"),
                                    Cell::Text(details.join(" | ")),
                                ]
                            })
                            .collect(),
                    ))
                }],
            )
        });
    }

    // 10. What sharing this report discloses
    let mut explorer = std::collections::BTreeMap::new();
    for link in list(preview, "explorer_links") {
        let id = text(link, "txid");
        let url = crate::source_funds_explorers::pdf_url(link, &id);
        explorer
            .entry(id)
            .and_modify(|previous| *previous = None)
            .or_insert(url);
    }
    // The footprint below already reports zero counts for excluded items.
    let mut blocks = Vec::new();
    if !txids.is_empty() {
        if txids
            .iter()
            .any(|id| explorer.get(&py_str(id)).is_some_and(Option::is_some))
        {
            blocks.push(note(t("sof.external")));
        }
        let mut sorted = txids.iter().map(py_str).collect::<Vec<_>>();
        sorted.sort_by_cached_key(|id| {
            let refs = entries_for(id);
            (!refs.starts_with("T-"), refs)
        });
        blocks.push(Block::Table(table(
            "disclosed_txids",
            t("sof.register").into(),
            vec![
                col("txid", t("sof.id_or_ref"), Kind::Code, 3.0),
                col("explorer", t("sof.col.explorer"), Kind::Code, 2.0),
                col("entries", t("sof.entries"), Kind::Text, 1.0),
            ],
            sorted
                .into_iter()
                .map(|id| {
                    let link = explorer.get(&id).cloned().flatten();
                    let entries = entries_for(&id);
                    vec![
                        Cell::Text(id),
                        Cell::Text(link.unwrap_or_else(|| t("sof.not_public").into())),
                        Cell::Text(entries),
                    ]
                })
                .collect(),
        )));
    }
    let points = list(preview, "own_outpoints");
    if !points.is_empty() {
        blocks.push(Block::Table(table(
            "own_outpoints",
            String::new(),
            vec![col("outpoint", t("sof.own_outpoints"), Kind::Code, 1.0)],
            points.iter().map(|v| vec![Cell::Text(py_str(v))]).collect(),
        )));
    }
    if !attachments.is_empty() {
        let mut links = Vec::new();
        for edge in list(graph, "edges") {
            for item in list(edge, "attachments") {
                if let Some(i) = attachments
                    .iter()
                    .position(|a| truthy(value(a, "id")) && value(a, "id") == value(item, "id"))
                {
                    links.push(vec![
                        Cell::Text(endpoint(value(edge, "from"))),
                        Cell::Text(endpoint(value(edge, "to"))),
                        Cell::Text(format!("E-{:03}", i + 1)),
                    ]);
                }
            }
        }
        if !links.is_empty() && shown("flow_links") {
            blocks.push(Block::Table(table(
                "evidence_links",
                t("sof.attachments").into(),
                vec![
                    col("from", t("sof.col.from"), Kind::Text, 1.3),
                    col("to", t("sof.col.to"), Kind::Text, 1.3),
                    col("file", t("at.col.reference"), Kind::Text, 0.6),
                ],
                links,
            )));
        }
        blocks.push(Block::Table(table(
            "disclosed_attachments",
            t("sof.attachments").into(),
            vec![
                col("label", t("sof.col.name"), Kind::Text, 1.4),
                col("type", t("col.kind"), Kind::Text, 0.8),
                col("media", t("sof.col.media"), Kind::Text, 0.8),
                col("sha256", "SHA-256", Kind::Code, 2.2),
                col("location", t("sof.col.location"), Kind::Text, 1.4),
            ],
            attachments
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    vec![
                        Cell::Text(format!(
                            "E-{:03}  {}",
                            i + 1,
                            txt_or(item, "label").display(lang)
                        )),
                        txt_or(item, "attachment_type"),
                        txt_or(item, "media_type"),
                        txt_or(item, "sha256"),
                        Cell::Text(match text(item, "source_url") {
                            u if !u.is_empty() && u != "None" => u,
                            _ => text(item, "stored_relpath").replace("None", ""),
                        }),
                    ]
                })
                .collect(),
        )));
    }
    // Accepted bank-statement lines on root sources (absent when none).
    let bank_rows: Vec<Vec<Cell>> = list(value(report, "graph"), "nodes")
        .iter()
        .filter(|n| text(n, "node_type") == "source")
        .flat_map(|n| list(n, "bank_evidence").iter().map(move |line| (n, line)))
        .map(|(source, line)| {
            let opt = |key: &str| match value(line, key) {
                Value::Null => Cell::Empty,
                v => Cell::Text(py_str(v)),
            };
            vec![
                Cell::Text(reference(&text(source, "id"))),
                Cell::Date(text(line, "booking_date")),
                exact(value(line, "amount")).map_or(Cell::Empty, Cell::Fiat),
                txt_or(line, "currency"),
                opt("bank_name"),
                opt("counterparty_name"),
                opt("counterparty_iban_masked"),
                opt("bank_reference"),
            ]
        })
        .collect();
    if !bank_rows.is_empty() {
        blocks.push(Block::Table(table(
            "bank_evidence",
            t("sof.bank_evidence").into(),
            vec![
                col("source", t("sof.col.source"), Kind::Text, 0.7),
                col("date", t("sof.col.booking_date"), Kind::Date, 0.8),
                col("amount", t("sof.col.amount"), Kind::Fiat, 0.9),
                col("currency", t("sof.col.currency"), Kind::Text, 0.5),
                col("bank", t("sof.col.bank"), Kind::Text, 1.0),
                col("counterparty", t("sof.col.counterparty"), Kind::Text, 1.2),
                col("iban", "IBAN", Kind::Code, 1.4),
                col("reference", t("sof.col.reference"), Kind::Code, 1.2),
            ],
            bank_rows,
        )));
    }
    let wallets_named: Vec<String> = list(preview, "wallets_named").iter().map(py_str).collect();
    let mut footprint = vec![
        fact(
            "txids_disclosed",
            t("sof.txids_disclosed"),
            Cell::Count(txids.len() as i64),
        ),
        fact(
            "evidence_files",
            t("sof.evidence_files"),
            Cell::Count(attachments.len() as i64),
        ),
    ];
    if !wallets_named.is_empty() {
        footprint.push(fact(
            "wallets_named",
            t("sof.wallets_named"),
            Cell::Text(wallets_named.join(", ")),
        ));
    }
    blocks.push(Block::Facts(footprint));
    sections.push(section(
        "disclosure",
        t(if txids.is_empty() {
            "sof.disclosure"
        } else {
            "sof.register_title"
        }),
        blocks,
    ));

    let mut blocks = vec![Block::Facts(scope), note(t("sof.summary_scope"))];
    if !list(flow, "deferred_privacy_hops").is_empty() {
        blocks.push(note(t("sof.limit.privacy")));
    }
    sections.push(section("scope", t("scope.title"), blocks));

    // Exactly one route section precedes the evidence and transaction register.
    let order = [
        "overview",
        "origin_summary",
        "journey",
        "route_records",
        "reconciliation",
        "coverage",
        "narrative",
        "origins",
        "evidence_grades",
        "shared_transactions",
        "gaps",
        "review_gates",
        "source_mix",
        "data_sources",
        "disclosure",
        "scope",
    ];
    sections.sort_by_key(|s| {
        order
            .iter()
            .position(|&id| id == s.id)
            .unwrap_or(order.len())
    });
    sections.extend(appendices);
    Document {
        kind: "source_funds",
        title: title.into(),
        kicker: String::new(),
        book,
        period: format!(
            "{}  {}",
            reference(&text(target, "id")),
            compact_label(&txt_or(target, "wallet").display(lang), 36)
        )
        .trim()
        .into(),
        period_start: String::new(),
        period_end: String::new(),
        generated_at: text(model, "generated_at"),
        input_version: None,
        fiat: currency,
        country,
        lang,
        watermark: None,
        privacy_mode: false,
        sections,
    }
}

/// Draw a single strip only if the represented sources cover the entire
/// target exactly. Never rescale a missing share into the known sources.
fn share_strip(roots: &[&Value], attribution: &[Value], target: &Value) -> Option<Chart> {
    if roots.len() < 2 || roots.len() != attribution.len() {
        return None;
    }
    let total = py_str(target).parse::<i128>().ok()?;
    if total <= 0 {
        return None;
    }
    let mut bars = Vec::new();
    let mut sum = 0_i128;
    for root in roots {
        let row = attribution
            .iter()
            .find(|r| value(r, "source") == value(root, "id"))?;
        let amount = py_str(value(row, "amount_msat")).parse::<i128>().ok()?;
        if amount <= 0 {
            return None;
        }
        let next = sum.checked_add(amount)?;
        bars.push((
            sum as f64 / total as f64,
            next as f64 / total as f64,
            0.,
            1.,
        ));
        sum = next;
    }
    (sum == total).then(|| Chart {
        height: 8.,
        series: vec![Series::Bars {
            bars,
            hollow: false,
            tone: "ink",
        }],
        ..Chart::default()
    })
}

/// The chart uses only the saved target shares. Keep the table authoritative
/// for small amounts and omit the graphic when it would be crowded.
fn attribution_chart(rows: &[Value], reference: &impl Fn(&str) -> String) -> Option<Chart> {
    if rows.len() > 5 {
        return None;
    }
    let mut chart = Chart {
        title: String::new(),
        height: rows.len() as f64 * 12.0,
        ..Chart::default()
    };
    let mut bars = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let id = reference(&text(row, "source"));
        let share = number(&exact(value(row, "percent_of_target"))?) / 100.0;
        if id.is_empty() || !(0.0..=1.0).contains(&share) {
            return None;
        }
        let h = 1.0 / rows.len() as f64;
        let y = 1.0 - (i as f64 + 0.5) * h;
        chart.y_labels.push((y, id));
        bars.push((0.0, share, y - 0.24 * h, y + 0.24 * h));
    }
    chart.series.push(Series::Bars {
        bars,
        hollow: false,
        tone: "ink",
    });
    Some(chart)
}

/// Proportional shares can carry fractions of a satoshi. Read the
/// stored integer directly to avoid rounding two shares away from the target.
fn exact_quantity(raw: &Value, sats: bool) -> Cell {
    let Some(msat) = exact(raw) else {
        return Cell::Empty;
    };
    let divisor = if sats { 1000 } else { 100_000_000_000i64 };
    let Ok(d) = msat.div(&Decimal::from(divisor), &DECIMAL) else {
        return Cell::Empty;
    };
    quantity_cell(d, sats)
}
fn quantity_cell(d: Decimal, sats: bool) -> Cell {
    let places = plain(&d)
        .split_once('.')
        .map_or(0, |(_, f)| f.trim_end_matches('0').len());
    if places > if sats { 0 } else { 8 } {
        Cell::Fraction { amount: d, sats }
    } else if sats {
        d.to_fixed_places(0, Rounding::HalfEven)
            .ok()
            .and_then(|n| n.parse().ok())
            .map_or(Cell::Empty, Cell::Count)
    } else {
        Cell::Btc(d)
    }
}

fn compact_label(raw: &str, limit: usize) -> String {
    let clean = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= limit {
        clean
    } else {
        format!("{}…", clean.chars().take(limit - 1).collect::<String>())
    }
}

/// A text cell, empty for a missing value.
fn txt_or(row: &Value, key: &str) -> Cell {
    match value(row, key) {
        Value::Null => Cell::Text(String::new()),
        v => Cell::Text(py_str(v)),
    }
}
