//! Reconstruct the commitment from the cells that reached the PDF. Column
//! order, headings, sparse zeroes, missing prices and totals are significant.
use super::{amount, list, text, value, Json, Lang, Result, Value, BAD};
use crate::report_design::{full, pdf_block, Block, Column, Kind, Table};
use kassiber_envelope::{dict, py_str, s};
use kassiber_tax_core::ledger::figures::Figures;
use serde_json::json;
use sha2::{Digest, Sha256};

fn number(raw: &str, lang: Lang) -> Result<String> {
    if matches!(raw, "—" | "–") {
        return Ok(raw.into());
    }
    let (group, point) = lang.separators();
    let plain = raw.replace(group, "").replace(point, ".").replace('−', "-");
    let places = plain.split_once('.').map_or(0, |(_, part)| part.len());
    if places > 11 || lang.number(&amount(&plain)?, places as u32) != raw {
        return Err(BAD);
    }
    Ok(plain)
}

fn date(raw: &str, lang: Lang, month: bool) -> Result<String> {
    if month {
        let year = raw.chars().filter(char::is_ascii_digit).collect::<String>();
        let year = year.get(..4).ok_or(BAD)?;
        return (1..=12)
            .map(|m| format!("{year}-{m:02}"))
            .find(|iso| lang.month(iso) == raw)
            .ok_or(BAD);
    }
    if !raw.is_ascii() || raw.len() != 10 {
        return Err(BAD);
    }
    let iso = match lang {
        Lang::En => raw.into(),
        Lang::Ja => raw.replace('/', "-"),
        _ => format!("{}-{}-{}", &raw[6..], &raw[3..5], &raw[..2]),
    };
    (lang.date(&iso) == raw).then_some(iso).ok_or(BAD)
}

fn cell(table: &str, raw: &str, col: &Column, lang: Lang, private: bool) -> Result<String> {
    let translated = |prefix: &str, choices: &[&str]| {
        choices
            .iter()
            .find(|key| lang.get(&format!("{prefix}.{key}")) == Some(raw))
            .map(|k| k.to_string())
            .ok_or(BAD)
    };
    let kinds = &["sale", "swap", "spend", "gift", "network_fee"];
    match col.key {
        "section" if table == "gb_sa108" => translated("gb.section", &["crypto", "other"]),
        "proceeds_over_threshold" | "gains_over_aea" | "loss_to_claim" => {
            translated("gb", &["yes", "no", "unknown"])
        }
        "rule" => translated("gb.rule", &["same_day", "thirty_day", "s104"]),
        "acquired" if raw == "—" => Ok(raw.into()),
        "line" if table == "ie_rate_lines" => Ok(raw.into()),
        "period" if table == "ie_disposals" => translated("ie.period", &["initial", "later"]),
        "rate" if raw == "—" => Ok(raw.into()),
        "rate" if matches!(table, "ie_disposals" | "ie_rate_lines") => {
            let value = number(raw.strip_suffix('%').ok_or(BAD)?, lang)?;
            if lang.percent(&amount(&value)?) != raw {
                return Err(BAD);
            }
            Ok(value)
        }
        "kind" if table == "ie_disposals" => translated("ie.kind", kinds),
        "kind" if table == "es_transmisiones" => translated("es.kind", kinds),
        "contraprestacion" => translated(
            "es.consideration",
            &[
                "moneda_curso_legal",
                "otra_moneda_virtual",
                "otro_bien_o_servicio",
                "sin_contraprestacion",
            ],
        ),
        "computable" => Ok((translated("es", &["yes", "no"])? == "yes").to_string()),
        "casilla" | "base" if table == "es_rendimientos" && raw.is_empty() => Ok(String::new()),
        "casilla" => translated("es.casilla", &["0027", "0304", "rcm_art25_2"]),
        "base" if table == "es_rendimientos" => translated("es.base", &["ahorro", "general"]),
        "valuation" if raw.is_empty() => Ok(String::new()),
        "valuation" => translated("jp.valuation", &["seventy_percent"]),
        "category" if table == "ch_income" => translated(
            "ch.category",
            &[
                "movable_assets_income",
                "general_clause_income",
                "mining_income",
            ],
        ),
        "kind" if table == "ch_outside_income" => translated("ch.outside", &["wages", "gift_in"]),
        "treatment" => translated("ch.treatment", &["wages", "gift_in"]),
        "held_6_months" => Ok((translated("ch", &["yes", "no"])? == "yes").to_string()),
        "c1_holding" | "c2_volume" | "c3_income" | "c4_financing" | "c5_derivatives" => translated(
            "ch.criterion",
            &["met", "not_met", "not_assessable", "no_disposals"],
        ),
        "overall" => translated("ch.overall", &["met", "not_met", "inconclusive"]),
        "source" if raw == "—" => Ok(raw.into()),
        "source" if table == "wertschriften" => {
            translated("ch.source", &["estv_kursliste", "market_close"])
        }
        "tax_value" if table == "wertschriften_total" && raw == lang.t("ch.wealth.incomplete") => {
            Ok("incomplete".into())
        }
        "flags" if table == "wertschriften" && !raw.is_empty() => raw
            .split("; ")
            .map(|part| {
                [
                    "lbtc_valued_as_btc",
                    "not_estv_tax_value",
                    "missing_valuation",
                ]
                .into_iter()
                .find(|code| lang.t(&format!("ch.flag.{code}")) == part)
                .ok_or(BAD)
            })
            .collect::<Result<Vec<_>>>()
            .map(|v| v.join("; ")),
        "part" => translated("us.part", &["short", "long"]),
        "forms" => translated("us.status", &["supported", "unknown"]),
        "digital_asset_question" => Ok((translated("us", &["yes", "no"])? == "yes").to_string()),
        "box" | "short_box" | "long_box" => Ok(raw.into()),
        "description" => {
            let (quantity, asset) = raw.split_once(' ').ok_or(BAD)?;
            Ok(format!("{} {asset}", number(quantity, lang)?))
        }
        "date_acquired" if raw == "VARIOUS" => Ok(raw.into()),
        "p23_result" | "p22_3_result" if raw == "—" => Ok("unknown".into()),
        "p23_result" | "p22_3_result" => translated(
            "de.result",
            &["none", "taxable", "exempt_freigrenze", "loss"],
        ),
        "holding" => Ok((translated("de.holding", &["within", "beyond"])? == "within").to_string()),
        "taxable" => Ok((translated("de", &["yes", "no"])? == "yes").to_string()),
        "section" => translated("de.section", &["p22_3", "mining_classification_required"]),
        "acquired_at" if raw == "—" => Ok(raw.into()),
        "wallet" if private => {
            if raw == lang.t("privacy.platform") {
                return Ok("platform".into());
            }
            if raw == lang.t("privacy.self_custody") {
                return Ok("self".into());
            }
            Err(BAD)
        }
        "account" if private => (raw == lang.t("privacy.hidden"))
            .then(String::new)
            .ok_or(BAD),
        "direction" => ["inbound", "outbound"]
            .into_iter()
            .find(|side| lang.t(&format!("direction.{side}")) == raw)
            .map(String::from)
            .ok_or(BAD),
        _ => match col.kind {
            Kind::Btc | Kind::Fiat | Kind::Count => number(raw, lang),
            Kind::Date => date(raw, lang, col.key == "month"),
            Kind::Text | Kind::Code => Ok(raw.into()),
            _ => Err(BAD),
        },
    }
}

fn table_rows(
    out: &mut Figures,
    block: &Value,
    schema: &Table,
    lang: Lang,
    private: bool,
) -> Result<()> {
    let columns: Vec<_> = schema
        .shown()
        .into_iter()
        .map(|i| &schema.columns[i])
        .collect();
    let shown = list(block, "columns");
    if text(block, "t") != "table"
        || text(block, "title") != schema.title
        || shown.len() != columns.len()
        || shown.iter().zip(&columns).any(|(actual, col)| {
            text(actual, "key") != col.key || text(actual, "label") != col.label
        })
        || list(block, "rows").is_empty()
    {
        return Err(BAD);
    }
    let row = |raw: &Value, skip: usize| -> Result<Vec<String>> {
        let Value::List(cells) = raw else {
            return Err(BAD);
        };
        if cells.len() != columns.len() || cells.iter().any(|c| !matches!(c, Value::Str(_))) {
            return Err(BAD);
        }
        if skip > 0
            && (py_str(&cells[0]) != lang.t("doc.total")
                || cells[1..skip].iter().any(|c| !py_str(c).is_empty()))
        {
            return Err(BAD);
        }
        cells
            .iter()
            .zip(&columns)
            .skip(skip)
            .filter(|(_, col)| {
                if schema.id == "gb_computations" && col.key == "transactions" {
                    return false;
                }
                if schema.id == "form_8949" && col.key == "description" {
                    return true;
                }
                if col.key == "kind"
                    && matches!(
                        schema.id,
                        "ie_disposals" | "es_transmisiones" | "ch_outside_income"
                    )
                {
                    return true;
                }
                !matches!(
                    col.key,
                    "description"
                        | "transaction_id"
                        | "venues"
                        | "kubun"
                        | "kind"
                        | "p23_lines"
                        | "p22_3_lines"
                        | "loss_line"
                )
            })
            .map(|(c, col)| cell(schema.id, &py_str(c), col, lang, private))
            .collect()
    };
    for cells in list(block, "rows") {
        out.push(schema.id, row(cells, 0)?);
    }
    let skip = match schema.id {
        "holdings_by_account" => 3,
        "disposals_by_wallet" => 2,
        "income" => 4,
        _ => 0,
    };
    let total = value(block, "total");
    if skip > 0 {
        out.push(&format!("{}.total", schema.id), row(total, skip)?);
    } else if !matches!(total, Value::Null) {
        return Err(BAD);
    }
    Ok(())
}

/// Ask the shared report design for its headings, including translations and
/// redactions. The dummy rows only select which tables the design emits.
fn design(
    currency: &str,
    country: &str,
    private: bool,
    history: Value,
) -> crate::report_design::Document {
    let row = Value::List(vec![dict::<&str>([])]);
    let model = dict([
        (
            "profile",
            dict([
                ("tax_country", s(country)),
                ("fiat_currency", s(currency)),
                ("gains_algorithm", s("fifo")),
            ]),
        ),
        (
            "capital",
            Value::List(vec![
                dict([("entry_type", s("income"))]),
                dict([("entry_type", s("disposal"))]),
            ]),
        ),
        ("balances", row.clone()),
        ("portfolio", row.clone()),
        ("wallet_flow", row.clone()),
        ("asset_flow", row.clone()),
        (
            "country_layer",
            if lang_is_german_form(country) {
                dict([
                    ("years", row.clone()),
                    ("income", Value::List(vec![dict([("section", s("p22_3"))])])),
                    (
                        "disposals",
                        Value::List(vec![dict([("fragments", row.clone())])]),
                    ),
                    ("holdings", row.clone()),
                ])
            } else if matches!(country, "gb" | "es" | "jp" | "ch" | "ie") {
                let detail =
                    Value::List(vec![dict([("rule", s("same_day")), ("kind", s("sale"))])]);
                let year = dict([
                    ("year", Value::Int(2024.into())),
                    ("status", s("supported")),
                    ("rate_lines", row.clone()),
                    ("by_coin", row.clone()),
                    ("carry_forward", row.clone()),
                    ("wealth", row.clone()),
                    ("sheets", row.clone()),
                    ("pools", row.clone()),
                    ("split", row.clone()),
                ]);
                dict([
                    ("years", Value::List(vec![year])),
                    ("income", detail.clone()),
                    ("rows", detail.clone()),
                    ("outside", Value::List(vec![dict([("kind", s("wages"))])])),
                    (
                        "disposals",
                        Value::List(vec![dict([("fragments", row.clone())])]),
                    ),
                    (
                        "computations",
                        Value::List(vec![dict([("matches", detail)])]),
                    ),
                    ("flags", row.clone()),
                ])
            } else if country == "us" {
                dict([
                    ("years", row.clone()),
                    ("rows", row.clone()),
                    ("income", row.clone()),
                    ("fees", row.clone()),
                ])
            } else {
                Value::Null
            },
        ),
        ("transactions", row),
        ("history", history),
    ]);
    let mut doc = full(&model);
    if private {
        doc.apply_privacy_mode();
    }
    doc
}

fn lang_is_german_form(country: &str) -> bool {
    crate::report_design::countries::layer(country)
        .is_some_and(|layer| layer.generator == "de.anlage_so")
}

fn read(data: &Value, country: &str, lang: Lang, currency: &str) -> Result<Figures> {
    let sections = list(data, "sections");
    let facts = list(sections.first().ok_or(BAD)?, "blocks")
        .iter()
        .flat_map(|b| list(b, "rows"));
    for (label, expected) in [
        ("scope.fiat_currency", currency),
        ("scope.tax_country", lang.country_name(country)),
    ] {
        let mut scope = facts.clone().filter(|r| text(r, "label") == lang.t(label));
        if text(scope.next().ok_or(BAD)?, "value") != expected || scope.next().is_some() {
            return Err(BAD);
        }
    }
    let private = facts.clone().any(|f| {
        text(f, "label") == lang.t("privacy.disclosure")
            && text(f, "value") == lang.t("privacy.minimal_label")
    });
    let why = lang.t("proof.report.why");
    let check = value(data, "check");
    if value(check, "proof") != &Value::Bool(true)
        || text(check, "why") != why
        || text(check, "challenge") != lang.t("proof.challenge")
        || text(check, "claim") != lang.t("proof.claim")
        || text(check, "verify") != lang.t("proof.verify")
    {
        return Err(BAD);
    }
    let schema = design(
        currency,
        country,
        private,
        Value::List(vec![dict::<&str>([])]),
    );
    // The full design puts the country's sections between income and flows.
    let schedules = || {
        schema
            .sections
            .iter()
            .skip_while(|s| s.id != "income")
            .skip(1)
            .take_while(|s| s.id != "flows")
    };
    let mut expected_schedules = schedules();
    let mut in_schedule = false;
    let mut seen = std::collections::BTreeSet::new();
    for section in sections {
        let id = text(section, "id");
        if !seen.insert(id.clone()) {
            return Err(BAD);
        }
        let blocks = list(section, "blocks");
        match id.as_str() {
            "income" => in_schedule = true,
            "flows" if in_schedule && expected_schedules.next().is_none() => in_schedule = false,
            _ if in_schedule => {
                if expected_schedules.next().is_none_or(|s| s.id != id) {
                    return Err(BAD);
                }
            }
            "holdings" | "disposals" | "history" | "transactions" => {}
            // Metadata sections cannot carry extra financial tables or charts.
            "scope" | "summary" | "wallets" | "issues" | "method" => {
                let mut tables = std::collections::BTreeSet::new();
                for block in blocks {
                    match (id.as_str(), text(block, "t").as_str()) {
                        ("scope" | "summary" | "method", "facts")
                        | ("scope" | "summary" | "issues" | "wallets", "note")
                        | ("summary", "kpis") => {}
                        ("issues" | "wallets", "table") => {
                            let table = text(block, "id");
                            if !matches!(
                                (id.as_str(), table.as_str()),
                                ("wallets", "wallets")
                                    | ("issues", "quarantines" | "source_coverage")
                            ) || !tables.insert(table)
                            {
                                return Err(BAD);
                            }
                        }
                        _ => return Err(BAD),
                    }
                }
            }
            _ => return Err(BAD),
        }
    }
    let mut out = Figures::default();
    out.push(
        "scope",
        vec![country.into(), currency.into(), private.to_string()],
    );
    let [Value::Int(year), Value::Int(month), ..] = list(value(data, "meta"), "date") else {
        return Err(BAD);
    };
    out.push("history_end", vec![format!("{year:04}-{month:02}")]);
    let items = list(
        list(sections.get(1).ok_or(BAD)?, "blocks")
            .first()
            .ok_or(BAD)?,
        "items",
    );
    if items.len() != 6 {
        return Err(BAD);
    }
    for (item, label) in items.iter().zip([
        "kpi.holdings_cost_basis",
        "kpi.holdings_market_value",
        "kpi.holdings_unrealized",
    ]) {
        if text(item, "label") != lang.tf(label, &[("fiat", currency)])
            || !text(item, "detail").is_empty()
            || text(item, "tone") != "ink"
        {
            return Err(BAD);
        }
    }
    for (chunk, key) in items
        .as_chunks::<3>()
        .0
        .iter()
        .zip(["holdings", "realized"])
    {
        out.push(
            key,
            chunk
                .iter()
                .map(|item| number(&text(item, "value"), lang))
                .collect::<Result<_>>()?,
        );
    }
    let mut chart = None;
    for id in [
        "holdings",
        "disposals",
        "income",
        "flows",
        "history",
        "transactions",
    ] {
        let mut found = sections.iter().filter(|s| text(s, "id") == id);
        let section = found.next().ok_or(BAD)?;
        let expected = schema.sections.iter().find(|s| s.id == id).ok_or(BAD)?;
        if found.next().is_some() || text(section, "title") != expected.title {
            return Err(BAD);
        }
        let blocks = list(section, "blocks");
        if let [note] = blocks {
            if text(note, "t") == "note" && text(note, "text") == lang.t(&format!("{id}.none")) {
                continue;
            }
        }
        let mut tables = expected.blocks.iter().filter_map(|b| match b {
            Block::Table(t) => Some(t),
            _ => None,
        });
        for block in blocks {
            if id == "history" && text(block, "t") == "chart" && chart.is_none() {
                chart = Some(block);
                continue;
            }
            let table = tables.next().ok_or(BAD)?;
            if text(block, "id") != table.id
                || sections
                    .iter()
                    .flat_map(|s| list(s, "blocks"))
                    .filter(|b| text(b, "id") == table.id)
                    .count()
                    != 1
            {
                return Err(BAD);
            }
            table_rows(&mut out, block, table, lang, private)?;
        }
        if tables.next().is_some() {
            return Err(BAD);
        }
    }
    {
        for expected in schedules() {
            let mut matching = sections.iter().filter(|s| text(s, "id") == expected.id);
            let section = matching.next().ok_or(BAD)?;
            if matching.next().is_some() || text(section, "title") != expected.title {
                return Err(BAD);
            }
            for block in list(section, "blocks")
                .iter()
                .filter(|b| text(b, "t") != "note")
            {
                let id = text(block, "id");
                let table = expected
                    .blocks
                    .iter()
                    .find_map(|b| match b {
                        Block::Table(t) if t.id == id => Some(t),
                        _ => None,
                    })
                    .ok_or(BAD)?;
                if sections
                    .iter()
                    .flat_map(|s| list(s, "blocks"))
                    .filter(|b| text(b, "id") == id)
                    .count()
                    != 1
                {
                    return Err(BAD);
                }
                if matches!(table.id, "es_revision" | "jp_review" | "ie_review") {
                    // Reference codes and review messages contain no financial columns.
                    table_rows(&mut Figures::default(), block, table, lang, private)?;
                    continue;
                }
                table_rows(&mut out, block, table, lang, private)?;
            }
        }
    }
    // The chart connects consecutive months. Check chronological order
    // before comparing the otherwise order-independent multiset.
    if let Some(rows) = out.0.get("balance_history") {
        if !rows.windows(2).all(|pair| pair[0][..2] < pair[1][..2]) {
            return Err(BAD);
        }
    }
    let history = out
        .0
        .get("balance_history")
        .into_iter()
        .flatten()
        .map(|r| {
            let [month, asset, q, basis, market] = r.as_slice() else {
                return Err(BAD);
            };
            Ok(dict([
                ("period_start", s(month.as_str())),
                ("asset", s(asset.as_str())),
                ("quantity", s(q.as_str())),
                ("cumulative_cost_basis", s(basis.as_str())),
                (
                    "market_value",
                    if market == "—" {
                        Value::Null
                    } else {
                        s(market.as_str())
                    },
                ),
            ]))
        })
        .collect::<Result<_>>()?;
    let doc = design(currency, country, private, Value::List(history));
    let expected = doc
        .sections
        .iter()
        .filter(|s| s.id == "history")
        .flat_map(|s| &s.blocks)
        .find(|b| matches!(b, Block::Chart(_)))
        .map(|b| pdf_block(b, &doc));
    let canonical = |v: &Value| {
        kassiber_pyjson::dumps(v, &kassiber_pyjson::Options::default().sort_keys(true))
            .map_err(|_| BAD)
    };
    if expected.as_ref().map(canonical).transpose()? != chart.map(canonical).transpose()? {
        return Err(BAD);
    }
    Ok(out)
}

pub(super) fn check(
    data: &Value,
    country: &str,
    lang: Lang,
    currency: &str,
    digest: &Json,
) -> Result<Json> {
    let mut rows = read(data, country, lang, currency)?;
    let bytes = rows.encode().map_err(|_| BAD)?;
    let actual: [u8; 32] = Sha256::digest(bytes).into();
    if json!(actual) != *digest {
        return Err(BAD);
    }
    Ok(rows
        .0
        .iter()
        .map(|(name, rows)| (name.clone(), json!(rows.len())))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report_design::check_page;

    fn printed(country: &str, private: bool) -> Json {
        printed_with(country, private, |_| {})
    }

    fn printed_with(country: &str, private: bool, edit: impl FnOnce(&mut Json)) -> Json {
        let mut model = json!({
            "_proof":true,
            "profile":{"tax_country":country,"fiat_currency":"EUR","label":"Test","gains_algorithm":"fifo","tax_long_term_days":365},
            "generated_at":"2026-01-02T03:04:05Z","workspace":"Example",
            "rollups":{"realized":{"proceeds":33,"cost_basis":30,"gain_loss":3},
                "holdings":{"cost_basis":15,"market_value":20,"unrealized_pnl":5}},
            "capital":[
                {"occurred_at":"2024-01-01","wallet":"Secret","asset":"BTC","quantity":"0.1","entry_type":"disposal","proceeds":11,"cost_basis":10,"gain_loss":1},
                {"occurred_at":"2024-01-02","wallet":"Secret","asset":"BTC","quantity":"0.2","entry_type":"disposal","proceeds":22,"cost_basis":20,"gain_loss":2}
            ],
            "balances":[{"account":"Secret","asset":"BTC","quantity":"0.3","cost_basis":15,"market_value":20,"unrealized_pnl":5}],
            "portfolio":[{"wallet":"Secret","account":"Secret","asset":"BTC","quantity":"0.3","cost_basis":15,"avg_cost":50,"market_value":20,"unrealized_pnl":5}],
            "history":[{"period_start":"2024-01","asset":"BTC","quantity":"0.3","cumulative_cost_basis":15,"market_value":20},
                {"period_start":"2024-02","asset":"BTC","quantity":"0.3","cumulative_cost_basis":15,"market_value":21}]
        });
        edit(&mut model);
        let mut doc = full(&load(&model));
        if private {
            doc.apply_privacy_mode();
        }
        let data = check_page::final_document(&doc, &dict([("_proof", Value::Bool(true))]))
            .unwrap()
            .data;
        serde_json::from_str(&kassiber_pyjson::dumps(&data, &Default::default()).unwrap()).unwrap()
    }

    fn load(data: &Json) -> Value {
        kassiber_pytext::loads(&data.to_string()).unwrap()
    }

    #[test]
    fn proof_totals_round_the_decimal_sum_once() {
        for kind in ["income", "disposal"] {
            let data = printed_with("generic", false, |model| {
                for (i, amount) in [0.10, 0.105].into_iter().enumerate() {
                    let row = &mut model["capital"][i];
                    row["entry_type"] = json!(kind);
                    row["proceeds"] = json!(amount);
                    row["cost_basis"] = json!(0);
                    row["gain_loss"] = json!(amount);
                }
                model["rollups"]["realized"]["proceeds"] = json!(0.10 + 0.105);
            });
            let rows = read(&load(&data), "generic", Lang::En, "EUR").unwrap();
            assert_eq!(rows.0["realized"][0], ["0.20", "0.00", "0.20"]);
            if kind == "income" {
                assert_eq!(rows.0["income.total"][0], ["0.20"]);
            } else {
                assert_eq!(rows.0["disposals_by_wallet"][0][3], "0.20");
                assert_eq!(rows.0["disposals_by_wallet.total"][0][1], "0.20");
            }
        }
    }

    #[test]
    fn amounts_dates_and_private_labels_round_trip_in_every_locale() {
        for country in ["generic", "at", "de", "ch", "es", "jp", "us", "gb", "ie"] {
            for private in [false, true] {
                let lang = Lang::for_country(country);
                let mut rows =
                    read(&load(&printed(country, private)), country, lang, "EUR").unwrap();
                assert_eq!(rows.0["all_disposals"][0][0], "2024-01-01");
                assert_eq!(rows.0["balance_history"][0][0], "2024-01");
                assert_eq!(rows.0["history_end"][0], ["2026-01"]);
                assert_eq!(rows.0["holdings"][0], ["15.00", "20.00", "5.00"]);
                assert_eq!(
                    String::from_utf8(rows.encode().unwrap())
                        .unwrap()
                        .contains("Secret"),
                    !private
                );
            }
        }
    }

    #[test]
    fn printed_country_must_match_the_proof_exactly_once() {
        for edit in 0..3 {
            let mut data = printed("de", true);
            let rows = data["sections"][0]["blocks"][0]["rows"]
                .as_array_mut()
                .unwrap();
            let lang = Lang::for_country("de");
            let index = rows
                .iter()
                .position(|r| r["label"] == lang.t("scope.tax_country"))
                .unwrap();
            match edit {
                0 => rows[index]["value"] = json!(lang.country_name("at")),
                1 => {
                    rows.remove(index);
                }
                _ => rows.push(rows[index].clone()),
            }
            assert!(read(&load(&data), "de", lang, "EUR").is_err());
        }
    }

    #[test]
    fn schedules_cannot_be_removed_or_relabelled() {
        for country in ["gb", "ie", "es", "jp", "ch"] {
            let lang = Lang::for_country(country);
            let mut data = printed(country, true);
            let i = data["sections"]
                .as_array()
                .unwrap()
                .iter()
                .position(|v| v["id"] == "income")
                .unwrap()
                + 1;
            data["sections"][i]["title"] = json!("other");
            assert!(read(&load(&data), country, lang, "EUR").is_err());
            data["sections"].as_array_mut().unwrap().remove(i);
            assert!(read(&load(&data), country, lang, "EUR").is_err());
        }
    }

    #[test]
    fn a_redacted_custody_label_and_the_report_month_are_bound() {
        let data = printed("generic", true);
        let mut rows = read(&load(&data), "generic", Lang::En, "EUR").unwrap();
        let digest = json!(Sha256::digest(rows.encode().unwrap()).to_vec());
        let verify = |data: &Json| check(&load(data), "generic", Lang::En, "EUR", &digest);
        let mut changed = data.clone();
        changed["meta"]["date"][1] = json!(2);
        assert_eq!(verify(&changed), Err(BAD));
        let mut changed = data;
        let sales = changed["sections"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|section| section["id"] == "disposals")
            .unwrap();
        sales["blocks"][1]["rows"][0][1] = json!(Lang::En.t("privacy.platform"));
        assert_eq!(verify(&changed), Err(BAD));
    }

    #[test]
    fn unchanged_totals_cannot_hide_edited_rows_headers_or_charts() {
        let data = printed("generic", false);
        let mut rows = read(&load(&data), "generic", Lang::En, "EUR").unwrap();
        let digest = json!(Sha256::digest(rows.encode().unwrap()).to_vec());
        let verify = |data: &Json| check(&load(data), "generic", Lang::En, "EUR", &digest);
        assert!(verify(&data).is_ok());
        for mutation in 0..13 {
            let mut changed = data.clone();
            let block = |section: &str| {
                data["sections"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .position(|v| v["id"] == section)
                    .unwrap()
            };
            let table = &mut changed["sections"][block("disposals")]["blocks"][1];
            match mutation {
                0 => {
                    table["rows"][0][6] = json!("0.50");
                    table["rows"][1][6] = json!("2.50");
                }
                1 => {
                    table["rows"].as_array_mut().unwrap().pop();
                }
                2 => {
                    table["rows"][1] = table["rows"][0].clone();
                }
                3 => table["columns"][4]["label"] = table["columns"][5]["label"].clone(),
                4 => table["rows"][1][0] = json!("2024-01-03"),
                5 => {
                    changed["sections"][block("history")]["blocks"][0]["series"][0]["points"][0]
                        [1] = json!(0.1234)
                }
                6 => {
                    changed["sections"][block("holdings")]["blocks"][1]["rows"][0][4] =
                        json!("50.01")
                }
                7 => {
                    changed["sections"][block("summary")]["blocks"][0]["items"][1]["value"] =
                        json!("20.01")
                }
                8 => {
                    changed["sections"][block("disposals")]["blocks"][0]["total"][3] =
                        json!("33.01")
                }
                9 => changed["check"]["proof"] = json!(false),
                10 => changed["sections"][block("history")]["blocks"][1]["rows"]
                    .as_array_mut()
                    .unwrap()
                    .reverse(),
                11 => {
                    let mut extra = table.clone();
                    extra["id"] = json!("extra");
                    changed["sections"][block("method")]["blocks"]
                        .as_array_mut()
                        .unwrap()
                        .push(extra);
                }
                _ => changed["sections"]
                    .as_array_mut()
                    .unwrap()
                    .push(data["sections"][0].clone()),
            }
            assert_eq!(verify(&changed), Err(BAD), "mutation {mutation}");
        }
    }
}
