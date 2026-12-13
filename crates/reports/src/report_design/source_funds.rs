//! The source-of-funds report in the shared design, from a saved case
//! snapshot (`load_case_snapshot`), its hash and the export clock. Austrian
//! books read German headings. The local summary is composed from saved
//! fields. Authored explanations, findings and privacy notes retain their text.
use super::*;
pub(super) mod journey;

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
    col, fact, list, Block, Cell, Column, Document, Fact, Flow, FlowColumn, FlowLink, FlowNode,
    Kind, Lang, Legend, Section, Table,
};

/// Match saved English text, including older checklists, to its translation.
const TEXTS: [&str; 11] = [
    "sof.verify.origin",
    "sof.verify.coverage",
    "sof.verify.destination",
    "sof.verify.snapshot",
    "sof.verify.eur",
    "sof.check.root",
    "sof.check.hops",
    "sof.check.target",
    "sof.check.snapshot",
    "sof.check.at_eur",
    "sof.subtitle.at_eur",
];

fn translated(lang: Lang, raw: &str) -> String {
    TEXTS
        .iter()
        .find(|key| Lang::En.get(key) == Some(raw))
        .and_then(|key| lang.get(key))
        .unwrap_or(raw)
        .to_owned()
}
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

/// Shortest distance to the target is useful in a lookup table, but can
/// draw a backwards arrow when a split rejoins after a longer branch.
/// Place each node after *all* its parents. Only the diagram order changes.
fn diagram_columns(columns: Vec<FlowColumn>, links: &[FlowLink], lang: Lang) -> Vec<FlowColumn> {
    use std::collections::{BTreeMap, VecDeque};
    let nodes: Vec<_> = columns.iter().flat_map(|c| &c.nodes).collect();
    let index: BTreeMap<_, _> = nodes.iter().enumerate().map(|(i, n)| (&n.id, i)).collect();
    let mut incoming = vec![0; nodes.len()];
    let mut children = vec![vec![]; nodes.len()];
    for l in links {
        if let (Some(&a), Some(&b)) = (index.get(&l.from), index.get(&l.to)) {
            children[a].push(b);
            incoming[b] += 1;
        }
    }
    let mut ready: VecDeque<_> = (0..nodes.len()).filter(|&i| incoming[i] == 0).collect();
    let mut ranks = vec![0; nodes.len()];
    while let Some(i) = ready.pop_front() {
        for &j in &children[i] {
            ranks[j] = ranks[j].max(ranks[i] + 1);
            incoming[j] -= 1;
            if incoming[j] == 0 {
                ready.push_back(j);
            }
        }
    }
    if incoming.iter().any(|&v| v > 0) || links.is_empty() {
        return columns;
    }
    let mut ordered = vec![
        FlowColumn {
            title: String::new(),
            nodes: Vec::new()
        };
        1 + ranks.iter().max().copied().unwrap_or(0)
    ];
    for (node, rank) in columns.into_iter().flat_map(|c| c.nodes).zip(ranks) {
        ordered[rank].nodes.push(node);
    }
    for col in &mut ordered {
        col.title = lang
            .t(if col.nodes.iter().any(|n| n.style == "target") {
                "sof.role.target"
            } else if col.nodes.iter().any(|n| n.style == "privacy") {
                "sof.role.privacy_boundary"
            } else if col
                .nodes
                .iter()
                .all(|n| matches!(n.style, "source" | "attested"))
            {
                "sof.role.source"
            } else {
                "sof.role.upstream"
            })
            .into();
    }
    ordered
}

/// Repeat boundary columns so each adjacent arrow fits in one panel.
/// Very wide levels wrap vertically. Cross-panel and non-adjacent links
/// are given explicit endpoints below the diagram instead of crossing boxes.
fn panels(
    columns: Vec<FlowColumn>,
    links: Vec<FlowLink>,
    detailed: bool,
) -> (Vec<Flow>, Vec<FlowLink>) {
    let width = if detailed { 3 } else { 4 };
    let mut panels = Vec::new();
    let nodes: std::collections::BTreeMap<_, _> = columns
        .iter()
        .flat_map(|c| &c.nodes)
        .map(|n| (&n.id, n))
        .collect();
    let mut remaining = links;
    let mut start = 0;
    while start < columns.len() {
        let end = (start + width).min(columns.len());
        let band = &columns[start..end];
        let height = band.iter().map(|c| c.nodes.len()).max().unwrap_or(0);
        for offset in (0..height).step_by(5) {
            let mut columns: Vec<_> = band
                .iter()
                .map(|c| FlowColumn {
                    title: c.title.clone(),
                    nodes: c.nodes.iter().skip(offset).take(5).cloned().collect(),
                })
                .collect();
            // A shorter branch may reach the second column directly from
            // an earlier panel. Repeat its actual endpoint at the join.
            if start > 0 && columns.len() > 1 {
                for link in &remaining {
                    if columns[0].nodes.len() == 5 {
                        break;
                    }
                    if columns[1].nodes.iter().any(|n| n.id == link.to)
                        && !columns
                            .iter()
                            .flat_map(|c| &c.nodes)
                            .any(|n| n.id == link.from)
                    {
                        if let Some(node) = nodes.get(&link.from) {
                            columns[0].nodes.push((*node).clone());
                        }
                    }
                }
            }
            let positions: std::collections::BTreeMap<_, _> = columns
                .iter()
                .enumerate()
                .flat_map(|(i, c)| c.nodes.iter().map(move |n| (&n.id, i)))
                .collect();
            let (links, other) = remaining.into_iter().partition(|l| {
                matches!((positions.get(&l.from), positions.get(&l.to)),
                    (Some(a), Some(b)) if a.abs_diff(*b) == 1)
            });
            remaining = other;
            panels.push(Flow {
                columns,
                links,
                legend: Vec::new(),
            });
        }
        if end == columns.len() {
            break;
        }
        start = end - 1;
    }
    (panels, remaining)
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
        if grade == "declared_source" && text(edge, "source_backing") == "exchange_record" {
            return support;
        }
        let name = lang.get(&format!("sof.grade.{grade}")).unwrap_or_default();
        if support.is_empty() {
            name.to_owned()
        } else {
            format!("{name} · {support}")
        }
    };
    let provenance = |key: &str, source: bool| match key {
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
    let sats = text(options, "amount_precision") == "sats" && asset == "BTC" && !mixed;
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
                .ok()
                .and_then(|d| d.to_fixed_places(0, Rounding::HalfEven).ok())
                .and_then(|t| t.parse::<i64>().ok())
                .map(Cell::Count)
                .unwrap_or(Cell::Empty),
            Some(d) => Cell::Btc(d),
        }
    };
    let quantity = |row: &Value, key: &str| {
        let msat = value(row, &format!("{key}_msat"));
        if present(msat) {
            exact_quantity(msat, sats, lang)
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
    let title = if text(context, "template_key") == "at_eur_basic" {
        t("sof.title.at_eur")
    } else {
        t("sof.title")
    };
    let book = format!(
        "{} / {}",
        text(report, "workspace"),
        text(report, "profile")
    );
    let mut sections = Vec::new();

    // 1. Scope: what is disclosed, to whom, from which snapshot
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
            Cell::Text(
                lang.get(&format!("sof.reveal.{}", text(report, "reveal_mode")))
                    .map(str::to_owned)
                    .unwrap_or_else(|| text(report, "reveal_mode")),
            ),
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
    let target_key = if limited && planned {
        "sof.compact_sale"
    } else if limited && partial {
        "sof.compact_partial"
    } else if limited && inbound {
        "sof.compact_received"
    } else if limited {
        "sof.compact_amount"
    } else if planned {
        "sof.target.sale"
    } else {
        "sof.target"
    };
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
            if limited {
                unit.into()
            } else {
                format!(
                    "{} · {}",
                    unit,
                    when(value(overview, "target_date")).display(lang)
                )
            },
        ),
        kpi(
            "fiat_value",
            t(if limited && inbound && !planned {
                "sof.compact_receipt_value"
            } else if limited {
                "sof.compact_fiat"
            } else {
                "sof.fiat_value"
            }),
            match fiat_cell(value(overview, "target_fiat_value")) {
                Cell::Empty => Cell::Text(t("sof.not_priced").into()),
                cell => cell,
            },
            txt_or(overview, "target_fiat_currency").display(lang),
        ),
        if limited {
            kpi(
                "date",
                t(if planned {
                    "sof.compact_reference_date"
                } else if inbound {
                    "sof.compact_receipt_date"
                } else {
                    "col.date"
                }),
                Cell::Text(lang.date(&text(overview, "target_date"))),
                String::new(),
            )
        } else {
            kpi(
                "transactions",
                t("col.transactions"),
                Cell::Count(int(overview, "transaction_count")),
                format!("{} · {}", t("sof.shared"), rounds.len()),
            )
        },
    ];
    // The frozen fiat value belongs to the whole transaction. Avoid
    // presenting it as the valuation of a smaller, selected part.
    if limited && (partial || !present(value(overview, "target_fiat_value"))) {
        headline_figures.retain(|k| k.key != "fiat_value");
    }
    let mut blocks = vec![Block::Kpis(headline_figures)];
    let incomplete = list(grades, "breakdown").iter().any(|row| {
        matches!(
            text(row, "grade").as_str(),
            "owner_declared_gap" | "untraced"
        ) && truthy(value(row, "amount_msat"))
    });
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
    if limited {
        let id = text(target, "external_id");
        if !planned
            && text(report, "reveal_mode") == "minimal"
            && id.len() == 64
            && id.bytes().all(|c| c.is_ascii_hexdigit())
            && list(preview, "txids").contains(&s(&id))
        {
            let link = match list(preview, "explorer_links") {
                [entry] => crate::source_funds_explorers::summary_url(entry, &id),
                _ => None,
            };
            let mut columns = vec![col("txid", t("sof.col.txid"), Kind::Code, 3.0)];
            let mut row = vec![Cell::Text(id)];
            if let Some(url) = link {
                columns.push(col("explorer", t("sof.col.explorer"), Kind::Code, 2.0));
                row.push(Cell::Text(url));
            }
            let mut refs = table("disclosed_txids", String::new(), columns, vec![row]);
            if refs.columns.len() > 1 {
                refs.note = t("sof.external").into();
            }
            blocks.push(Block::Table(refs));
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
            text: t(if limited {
                "sof.summary_gap"
            } else {
                "sof.incomplete"
            })
            .into(),
            accent: true,
        });
    }
    let has_findings = !gaps.is_empty()
        || !list(gates, "warnings").is_empty()
        || !list(gates, "blockers").is_empty()
        || !list(report, "findings").is_empty();
    if has_findings {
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
    sections.push(section("overview", &headline, blocks));
    let attribution = list(grades, "attribution");
    if !limited && !roots.is_empty() && roots.len() <= 5 {
        let rows = roots
            .iter()
            .map(|root| {
                let cost = match fiat_cell(value(root, "fiat_value")) {
                    Cell::Empty => Cell::Empty,
                    v => Cell::Text(format!(
                        "{} {}",
                        v.display(lang),
                        txt_or(root, "fiat_currency").display(lang)
                    )),
                };
                let mut cells = vec![Cell::Text(named(root)), cost];
                if !attribution.is_empty() {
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
        ];
        if !attribution.is_empty() {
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
    let mut checks = Vec::new();
    // Older cases have only the combined owner-confirmed row. Never
    // infer a stronger description for it from labels or bank matches.
    let evidence_summary = value(preview, "evidence_summary");
    let coverage = if limited && !list(evidence_summary, "breakdown").is_empty() {
        evidence_summary
    } else {
        grades
    };
    for row in list(coverage, "breakdown")
        .iter()
        .filter(|r| truthy(value(r, "amount_msat")))
    {
        let grade = text(row, "grade");
        checks.push(Fact {
            accent: matches!(grade.as_str(), "owner_declared_gap" | "untraced"),
            ..fact(
                "coverage",
                match (limited, grade.as_str()) {
                    (true, "owner_at_source") => t("sof.compact_owner_source"),
                    (true, "owner_confirmed") => t("sof.compact_owner"),
                    _ => lang
                        .get(&format!("sof.grade.{grade}"))
                        .unwrap_or(t("sof.col.grade")),
                },
                share(row),
            )
        });
    }
    let purchases: Vec<_> = roots
        .iter()
        .filter(|n| text(n, "source_type") == "fiat_purchase")
        .collect();
    let (purchase_count, matched) =
        crate::source_funds_grades::purchase_counts(list(graph, "nodes"));
    let needs_bank = matched < purchase_count;
    let bank_check = || Fact {
        accent: needs_bank,
        ..fact(
            "bank",
            t(if limited {
                "sof.compact_linked"
            } else {
                "sof.matched"
            }),
            Cell::Text(if limited {
                lang.tf(
                    "sof.compact_matches",
                    &[
                        ("matched", &matched.to_string()),
                        ("total", &purchase_count.to_string()),
                    ],
                )
            } else {
                format!("{matched} / {purchase_count}")
            }),
        )
    };
    if !limited && !purchases.is_empty() {
        checks.push(bank_check());
    }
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
                col("original_fiat", t("sof.col.original_fiat"), Kind::Fiat, 1.0),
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
                        Cell::Text(label(&text(node, "source_type"))),
                        when(value(node, "acquired_at")),
                        Cell::Text(support),
                        if mixed {
                            Cell::Text(format!("{} {}", amount.display(lang), text(node, "asset")))
                        } else {
                            amount
                        },
                        match fiat_cell(value(node, "fiat_value")) {
                            Cell::Empty => Cell::Empty,
                            cell => Cell::Text(format!(
                                "{} {}",
                                cell.display(lang),
                                txt_or(node, "fiat_currency").display(lang)
                            )),
                        },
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
    let inline_sources = limited
        && !mix.is_empty()
        && gross.len() == 1
        && text(&gross[0], "asset") == asset
        && !truthy(value(allocations, "gross_matches_target"))
        && mix
            .iter()
            .try_fold(kassiber_pyjson::BigInt::from(0), |sum, r| {
                match value(r, "amount_msat") {
                    Value::Int(n) if text(r, "asset") == asset => Some(sum + n),
                    _ => None,
                }
            })
            .is_some_and(|sum| value(&gross[0], "amount_msat") == &Value::Int(sum));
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
                            Cell::Text(format!("− {}", quantity(explanation, key).display(lang))),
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
            if !explained {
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

    // The short PDF uses a positive list of aggregate fields. No raw text,
    // graph records, supplied titles, references or attachment metadata.
    if limited {
        sections.retain(|s| matches!(s.id, "overview" | "reconciliation"));
        if !inline_sources {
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
        if !checks.is_empty() {
            let mut basis = t("sof.compact_basis").to_owned();
            if !incomplete
                && !has_findings
                && value(gates, "exportable") == &Value::Bool(true)
                && value(evidence_summary, "allocated_in_full") == &Value::Bool(true)
            {
                basis = format!("{} {basis}", t("sof.compact_allocated"));
            }
            sections.push(section(
                "coverage",
                t("sof.compact_coverage"),
                vec![Block::Facts(checks), note(basis)],
            ));
        }
        if !purchases.is_empty() {
            sections.push(section(
                "payment",
                t("sof.compact_payment"),
                vec![
                    Block::Facts(vec![bank_check()]),
                    Block::Note {
                        text: t(if matched == 0 {
                            "sof.compact_bank_none"
                        } else if needs_bank {
                            "sof.compact_bank"
                        } else {
                            "sof.compact_paid"
                        })
                        .into(),
                        accent: needs_bank,
                    },
                ],
            ));
        }
        sections.push(section(
            "scope",
            t("sof.compact_scope"),
            vec![note(format!(
                "{} {}",
                t("sof.compact_origin"),
                t("sof.summary_scope")
            ))],
        ));
        return Document {
            kind: "source_funds",
            title: t("sof.compact_title").into(),
            // Disclosure mode belongs to the export controls. Never fall
            // back to a private book label in the statement or running head.
            kicker: String::new(),
            book: String::new(),
            period: t(if planned {
                "sof.purpose.planned_exchange_sale"
            } else {
                "sof.purpose.existing_transaction"
            })
            .into(),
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
                col("share", t("sof.col.share"), Kind::Percent, 0.7),
            ],
            list(grades, "breakdown")
                .iter()
                .filter(|row| truthy(value(row, "amount_msat")))
                .map(|row| {
                    vec![
                        Cell::Text(grade_name(&text(row, "grade"))),
                        quantity(row, "amount"),
                        share(row),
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
    if !mixed {
        if let Some(view) = journey::overview(report, &refs, lang, sats, shown("flow_links")) {
            sections.push(view);
        }
    }
    if !rounds.is_empty() {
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
                    when(value(row, "occurred_at")),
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
        sections.push(Section {
            lead: t("sof.shared_lead").into(),
            ..section("shared_transactions", t("sof.shared"), blocks)
        });
    }

    // 4. The simplified flow as a diagram
    let flow = value(report, "simplified_flow");
    let detailed = text(options, "diagram_detail") == "detailed";
    let levels = list(flow, "levels");
    let shared: std::collections::BTreeSet<_> = list(graph, "nodes")
        .iter()
        .filter(|n| truthy(value(n, "shared_transaction")))
        .map(|n| text(n, "id"))
        .collect();
    let mut blocks = Vec::new();
    if levels.is_empty() {
        blocks.push(note(t("sof.no_flow")));
    } else {
        blocks.push(note(t("sof.map_guide")));
        let mut styles = std::collections::BTreeSet::new();
        let columns = levels
            .iter()
            .enumerate()
            .map(|(col, level)| {
                let role = match text(level, "role") {
                    r if r.is_empty() => "flow".to_owned(),
                    r => r,
                };
                FlowColumn {
                    title: lang
                        .get(&format!("sof.role.{role}"))
                        .map(str::to_owned)
                        .unwrap_or_else(|| label(&role)),
                    nodes: list(level, "nodes")
                        .iter()
                        .enumerate()
                        .map(|(row, node)| {
                            let deferred = truthy(value(node, "deferred_privacy_hop"));
                            let style = if role == "target" {
                                "target"
                            } else if deferred {
                                "privacy"
                            } else if text(node, "node_type") == "omitted" {
                                "omitted"
                            } else if text(node, "node_type") == "source" {
                                if ["missing_history", "opening_balance_attestation"]
                                    .contains(&text(node, "kind").as_str())
                                {
                                    "attested"
                                } else {
                                    "source"
                                }
                            } else if shared.contains(&text(node, "id")) {
                                "shared"
                            } else {
                                "hop"
                            };
                            styles.insert(style);
                            let id = match text(node, "id") {
                                id if id.is_empty() || id == "None" => {
                                    format!("synthetic:{col}:{row}")
                                }
                                id => id,
                            };
                            let kind = text(node, "kind");
                            let name = if truthy(value(node, "wallet")) {
                                text(node, "wallet")
                            } else {
                                text(node, "label")
                            };
                            let direction = lang
                                .get(&format!("direction.{kind}"))
                                .map(str::to_owned)
                                .unwrap_or_else(|| label(&kind));
                            FlowNode {
                                label: format!(
                                    "{}  {}",
                                    reference(&id),
                                    compact_label(&name, if detailed { 42 } else { 28 })
                                ),
                                id,
                                detail: if deferred {
                                    t("sof.privacy_deferred").into()
                                } else if style == "shared" {
                                    format!("{} · {direction}", t("sof.joint"))
                                } else {
                                    compact_label(&direction, 24)
                                },
                                amount: match quantity(node, "amount") {
                                    Cell::Empty => String::new(),
                                    cell => format!(
                                        "{} {}",
                                        cell.display(lang),
                                        if sats {
                                            "sats".into()
                                        } else {
                                            text(node, "asset")
                                        }
                                    )
                                    .trim()
                                    .to_owned(),
                                },
                                style,
                            }
                        })
                        .collect(),
                }
            })
            .collect();
        let links = list(flow, "edges")
            .iter()
            .map(|edge| {
                let kind = text(edge, "link_type");
                let privacy = truthy(value(edge, "deferred_privacy_hop"))
                    || ["coinjoin", "payjoin"].contains(&kind.as_str());
                let swap = ["swap", "peg_in", "peg_out", "lightning_swap"].contains(&kind.as_str());
                let share = exact(value(edge, "share_of_target"));
                let fraction = share
                    .as_ref()
                    .map(|d| d.to_canonical().parse::<f64>().unwrap_or(0.0) / 100.0)
                    .unwrap_or(0.0);
                FlowLink {
                    from: text(edge, "from"),
                    to: text(edge, "to"),
                    label: if detailed {
                        share.map(|d| lang.percent(&d)).unwrap_or_default()
                    } else {
                        String::new()
                    },
                    style: if text(edge, "evidence_grade") == "owner_declared_gap"
                        || kind == "missing_history"
                    {
                        "gap"
                    } else if privacy {
                        "privacy"
                    } else if swap {
                        "swap"
                    } else {
                        "plain"
                    },
                    weight: (0.6 + fraction * 2.4).clamp(0.6, 3.0),
                }
            })
            .collect::<Vec<_>>();
        let legend = [
            ("target", "box-strong", "sof.legend.target"),
            ("source", "box-strong", "sof.legend.source"),
            ("attested", "box-dashed", "sof.legend.attested"),
            ("hop", "box", "sof.legend.hop"),
            ("shared", "box-strong", "sof.shared"),
            ("privacy", "box-dashed", "sof.legend.privacy"),
        ]
        .into_iter()
        .filter(|(style, _, _)| styles.contains(style))
        .map(|(style, mark, key)| Legend {
            label: t(key).into(),
            mark,
            tone: style,
        })
        .collect();
        let columns = diagram_columns(columns, &links, lang);
        let (mut panels, other) = panels(columns, links, detailed);
        if let Some(last) = panels.last_mut() {
            last.legend = legend;
        }
        for panel in panels {
            let bridges: Vec<_> = panel
                .links
                .iter()
                .filter(|l| l.style == "gap")
                .map(|l| format!("{} → {}", reference(&l.from), reference(&l.to)))
                .collect();
            blocks.push(Block::Flow(panel));
            if !bridges.is_empty() {
                blocks.push(note(format!(
                    "{} · {}",
                    t("sof.grade.owner_declared_gap"),
                    bridges.join(", ")
                )));
            }
        }
        if !other.is_empty() {
            blocks.push(Block::Table(table(
                "continuations",
                t("sof.continuations").into(),
                vec![
                    col("from", t("sof.col.from"), Kind::Text, 1.0),
                    col("to", t("sof.col.to"), Kind::Text, 1.0),
                    col("details", t("sof.col.details"), Kind::Text, 1.5),
                ],
                other
                    .iter()
                    .map(|l| {
                        vec![
                            Cell::Text(reference(&l.from)),
                            Cell::Text(reference(&l.to)),
                            match l.style {
                                "gap" => Cell::Text(t("sof.grade.owner_declared_gap").into()),
                                "privacy" => Cell::Text(t("sof.privacy_deferred").into()),
                                _ => Cell::Empty,
                            },
                        ]
                    })
                    .collect(),
            )));
        }
        let deferred = list(flow, "deferred_privacy_hops").len();
        if deferred > 0 {
            blocks.push(note(lang.tf(
                "sof.deferred_hops",
                &[("count", &lang.integer(deferred as i128))],
            )));
        }
    }
    sections.push(section("flow", t("sof.flow"), blocks));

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
                    Cell::Text(label(&text(item, "kind"))),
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

    // 6. Evidence checklist and review gates
    let checklist = list(context, "evidence_checklist");
    let mut blocks = vec![if checklist.is_empty() {
        note(t("sof.no_checklist"))
    } else {
        Block::Table(table(
            "evidence_checklist",
            t("sof.checklist").into(),
            vec![
                col("item", "#", Kind::Count, 0.15),
                col("requirement", t("sof.col.requirement"), Kind::Text, 3.0),
            ],
            checklist
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    vec![
                        Cell::Count(i as i64 + 1),
                        Cell::Text(translated(lang, &py_str(item))),
                    ]
                })
                .collect(),
        ))
    }];
    let exportable = truthy(value(gates, "exportable"));
    if !exportable || !list(gates, "warnings").is_empty() || !list(gates, "blockers").is_empty() {
        blocks.push(Block::Facts(vec![
            Fact {
                accent: !exportable,
                ..fact(
                    "gate_status",
                    t("sof.gate_status"),
                    Cell::Text(
                        t(if exportable {
                            "sof.exportable"
                        } else {
                            "sof.blocked"
                        })
                        .into(),
                    ),
                )
            },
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
    sections.push(section("review_gates", t("sof.review_gates"), blocks));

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
                        Cell::Text(label(&text(row, "source_type"))),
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
                        Cell::Text(label(&text(level, "role"))),
                        Cell::Text(named(node)),
                        Cell::Text(label(&kind)),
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
                        label(&text(node, "source_type"))
                    } else {
                        lang.get(&format!("direction.{direction}"))
                            .map(str::to_owned)
                            .unwrap_or_else(|| label(&direction))
                    }),
                    if inbound { amount.clone() } else { Cell::Empty },
                    if inbound { Cell::Empty } else { amount },
                    fee,
                    txt_or(node, "asset"),
                    match fiat_cell(fiat_value) {
                        Cell::Empty => Cell::Empty,
                        cell => Cell::Text(
                            format!(
                                "{} {}",
                                cell.display(lang),
                                txt_or(node, "fiat_currency").display(lang)
                            )
                            .trim()
                            .to_owned(),
                        ),
                    },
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
                        col("reference", t("at.col.reference"), Kind::Code, 1.6),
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
                                        Cell::Text(label(&kind)),
                                        Cell::Text(endpoint(value(edge, "from"))),
                                        Cell::Text(endpoint(value(edge, "to"))),
                                        quantity(edge, "allocation_amount"),
                                        txt_or(edge, "asset"),
                                        Cell::Text(label(&text(edge, "method"))),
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
                                        details.push(label(&text(node, "review_state")));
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
                                if truthy(value(node, "description")) {
                                    details.push(text(node, "description"));
                                }
                                vec![
                                    Cell::Text(if source {
                                        match text(node, "source_type") {
                                            st if !st.is_empty() && st != "None" => label(&st),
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
    let txids = list(preview, "txids");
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
        blocks.push(Block::Table(table(
            "disclosed_txids",
            String::new(),
            vec![
                col("txid", t("sof.col.txid"), Kind::Code, 3.0),
                col("explorer", t("sof.col.explorer"), Kind::Code, 2.0),
            ],
            txids
                .iter()
                .map(|txid| {
                    let id = py_str(txid);
                    let link = explorer.get(&id).cloned().flatten();
                    vec![
                        Cell::Text(id),
                        Cell::Text(link.unwrap_or_else(|| t("sof.not_public").into())),
                    ]
                })
                .collect(),
        )));
    }
    let disclosed: Vec<_> = rounds
        .iter()
        .filter(|row| truthy(value(row, "txid")))
        .map(|row| vec![when(value(row, "occurred_at")), txt_or(row, "txid")])
        .collect();
    if !disclosed.is_empty() {
        blocks.push(Block::Table(table(
            "shared_txids",
            t("sof.shared").into(),
            vec![
                col("date", t("col.date"), Kind::Text, 1.3),
                col("txid", t("sof.col.txid"), Kind::Code, 4.0),
            ],
            disclosed,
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
    let excluded: Vec<String> = list(preview, "excluded").iter().map(py_str).collect();
    if !excluded.is_empty() {
        footprint.push(fact(
            "excluded",
            t("sof.excluded"),
            Cell::Text(excluded.join(", ")),
        ));
    }
    blocks.push(Block::Facts(footprint));
    if truthy(value(preview, "ownership_note")) {
        blocks.push(note(text(preview, "ownership_note")));
    }
    if truthy(value(preview, "privacy_note")) {
        blocks.push(note(text(preview, "privacy_note")));
    }
    sections.push(section("disclosure", t("sof.disclosure"), blocks));

    sections.push(section(
        "scope",
        t("scope.title"),
        vec![Block::Facts(scope)],
    ));
    // 11. Limitations
    let mut blocks = vec![
        note(t("sof.limit.evidence")),
        note(t("sof.limit.opening")),
        note(t("sof.limit.suggested")),
    ];
    if !list(flow, "deferred_privacy_hops").is_empty() {
        blocks.push(note(t("sof.limit.privacy")));
    }
    sections.push(section("limitations", t("sof.limitations"), blocks));

    // Keep the printable statement short. Detailed records and repeated
    // transaction panels remain available after the wallet overview.
    let has_journey = sections.iter().any(|s| s.id == "journey");
    let order = [
        "overview",
        "origin_summary",
        "reconciliation",
        "coverage",
        "journey",
        "narrative",
        "origins",
        "evidence_grades",
        "shared_transactions",
        "gaps",
        "review_gates",
        "source_mix",
        "flow",
        "data_sources",
        "disclosure",
        "scope",
        "limitations",
    ];
    sections.sort_by_key(|s| {
        order
            .iter()
            .position(|&id| id == s.id)
            .unwrap_or(order.len())
    });
    if let Some(first) = sections.iter_mut().find(|s| {
        matches!(
            s.id,
            "narrative"
                | "origins"
                | "evidence_grades"
                | "shared_transactions"
                | "gaps"
                | "review_gates"
        )
    }) {
        first.page_break = true;
    }
    if let Some(flow) = sections.iter_mut().find(|s| s.id == "flow") {
        flow.page_break = has_journey || levels.len() > 4;
    }
    sections.extend(appendices);
    Document {
        kind: "source_funds",
        title: title.into(),
        kicker: lang.kicker(&country),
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
fn exact_quantity(raw: &Value, sats: bool, lang: Lang) -> Cell {
    let Some(msat) = exact(raw) else {
        return Cell::Empty;
    };
    let divisor = if sats { 1000 } else { 100_000_000_000i64 };
    let Ok(d) = msat.div(&Decimal::from(divisor), &DECIMAL) else {
        return Cell::Empty;
    };
    let places = plain(&d)
        .split_once('.')
        .map_or(0, |(_, f)| f.trim_end_matches('0').len() as u32);
    Cell::Text(lang.number(&d, places.max(if sats { 0 } else { 8 })))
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
