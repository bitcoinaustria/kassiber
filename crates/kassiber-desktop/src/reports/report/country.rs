//! Compact annual figures above the optional journal breakdown.
//! The core supplies the country's rounded values and dated form metadata.
use super::{
    model::{Group, Region, Report},
    widgets::tnum,
};
use crate::format::form_amount;
use crate::i18n::{t, tr};
use crate::icons as I;
use crate::theme::Tk;
use crate::ui::{ic, sensitive, table::EDGE};
use rune::{El, col, row, text};
use serde_json::Value;

fn has_e1(r: &Report) -> bool {
    !r.e1kv_applies()
        || r.fields.iter().any(|f| {
            f.code == "801"
                && (f.row_count > 0.
                    || f.amount_cents.unwrap_or_default() != 0
                    || f.amount.unwrap_or_default() != 0.)
        })
}

pub(super) fn title(r: &Report) -> String {
    if r.region() == Region::At {
        return t(if !r.e1kv_applies() {
            "reports:country.e1"
        } else if has_e1(r) {
            "reports:country.bothForms"
        } else {
            "reports:country.e1kv"
        });
    }
    let code = r.jurisdiction.to_ascii_lowercase();
    if !r.country_figures.is_object() {
        return match code.as_str() {
            "au" | "nz" | "in" | "za" => {
                tr("reports:country.annual", &[("country", &r.region_name())])
            }
            "none" => t("reports:country.noResidence"),
            _ => t("reports:breakdown.titleGeneric"),
        };
    }
    t(match code.as_str() {
        "de" => "reports:country.de",
        "us" => "reports:country.us",
        "ch" => "reports:country.ch",
        "ie" => "reports:country.ie",
        "gb" => "reports:country.gb",
        "es" => "reports:country.es",
        "jp" => "reports:country.jp",
        _ => "reports:breakdown.titleGeneric",
    })
}

struct Figure<'a> {
    source: Option<&'a super::model::BreakdownRow>,
    label: String,
    detail: String,
    amount: Option<String>,
    attention: bool,
}

/// Austria already supplies the filing fields and their off-return groups.
/// Other books without a form keep the journal's own holding-period split.
fn journal_rows<'a>(r: &Report, groups: &'a [Group]) -> Vec<Figure<'a>> {
    let au = r.jurisdiction.eq_ignore_ascii_case("au");
    groups
        .iter()
        .flat_map(|g| &g.rows)
        .filter_map(|row| {
            let (label, detail) = match row.key.as_str() {
                "172" | "174" | "176" => (
                    t(&format!("reports:country.at{}", row.key)),
                    tr("reports:country.foreign", &[("code", &row.key)]),
                ),
                "801" if !has_e1(r) => return None,
                "801" => (
                    t("reports:country.speculation"),
                    t("reports:country.e1Field"),
                ),
                "unassigned" => (row.label.clone(), t("reports:country.review")),
                "short_term" if au => (t("reports:country.auShort"), String::new()),
                "long_term" if au => (t("reports:country.auLong"), t("reports:country.noDiscount")),
                "short_term" if !r.by_term() => (t("reports:country.balance"), String::new()),
                "short_term" => (t("reports:country.short"), String::new()),
                "long_term" => (t("reports:country.long"), String::new()),
                _ => (row.label.clone(), String::new()),
            };
            Some(Figure {
                source: Some(row),
                label,
                detail,
                amount: row.display_amount(&r.fiat),
                attention: row.attention,
            })
        })
        .collect()
}

fn threshold(verdict: &Value, cur: &str, hidden: bool) -> String {
    let Some(limit) = verdict["limit"].as_str().and_then(|v| form_amount(v, cur)) else {
        return t("reports:country.unknown");
    };
    let label = tr("reports:country.limit", &[("amount", &limit)]);
    if hidden {
        return label;
    }
    let status = match verdict["result"].as_str() {
        Some("exempt_freigrenze") => "reports:country.exempt",
        Some("taxable") => "reports:country.taxable",
        _ => return label,
    };
    tr(status, &[("amount", &limit)])
}

fn rows(r: &Report, hidden: bool) -> Vec<Figure<'static>> {
    let f = &r.country_figures;
    let field = |key: &str, label: &str, detail: &str| Figure {
        source: None,
        label: t(label),
        detail: detail.into(),
        amount: f[key].as_str().and_then(|v| form_amount(v, &r.fiat)),
        attention: false,
    };
    let present = |key: &str| {
        f[key]
            .as_str()
            .is_some_and(|s| s.bytes().any(|b| matches!(b, b'1'..=b'9')))
    };
    match r.jurisdiction.to_ascii_lowercase().as_str() {
        "de" => {
            let mut rows = vec![
                field(
                    "net_gain",
                    "reports:country.within",
                    &threshold(&f["p23"], &r.fiat, hidden),
                ),
                field(
                    "outside",
                    "reports:country.outside",
                    &t("reports:country.outsideNote"),
                ),
                field(
                    "p22_3",
                    "reports:country.services",
                    &threshold(&f["p22_3_verdict"], &r.fiat, hidden),
                ),
            ];
            if present("mining") {
                rows.push(field("mining", "reports:country.mining", ""));
            }
            rows
        }
        "us" => {
            let line = |key: &str, number: &str| match f[key].as_str() {
                Some(b) => tr("reports:country.box", &[("box", b), ("line", number)]),
                None => t("reports:country.unknownForm"),
            };
            let mut rows = vec![
                field(
                    "short_gain",
                    "reports:country.short",
                    &line("short_box", "3"),
                ),
                field("long_gain", "reports:country.long", &line("long_box", "10")),
                field("ordinary_income", "reports:country.ordinary", ""),
            ];
            if present("fee_cost") {
                rows.push(field("fee_cost", "reports:country.fees", ""));
            }
            rows
        }
        "ch" => vec![
            field("wealth_total", "reports:country.wealth", ""),
            field("income_total", "reports:country.income", ""),
            field("realized_gain", "reports:country.private", ""),
        ],
        "ie" => vec![
            field("line_14", "reports:country.net", &t("reports:country.cg14")),
            field(
                "line_18",
                "reports:country.used",
                &t("reports:country.cg18"),
            ),
            field(
                "line_19",
                "reports:country.chargeable",
                &t("reports:country.cg19"),
            ),
            field(
                "line_23",
                "reports:country.losses",
                &t("reports:country.cg23"),
            ),
            field("case_iv_income", "reports:country.caseIV", ""),
        ],
        "gb" => vec![
            field("net_gains", "reports:country.net", ""),
            field("annual_exempt_amount", "reports:country.allowance", ""),
            field("gains_above_aea", "reports:country.above", ""),
            field("misc_income", "reports:country.misc", ""),
        ],
        "es" => vec![
            field(
                "saldo",
                "reports:country.balance",
                &t("reports:country.casilla1804"),
            ),
            field("rcm", "reports:country.capital", &t("reports:country.rcm")),
            field(
                "casilla_0304",
                "reports:country.misc",
                &t("reports:country.casilla0304"),
            ),
            field("base", "reports:country.base", ""),
        ],
        "jp" => vec![
            field("return_revenue", "reports:country.revenue", ""),
            field("income_receipts_rounded", "reports:country.receipts", ""),
            field("total", "reports:country.total", ""),
            field("return_income", "reports:country.declared", ""),
        ],
        _ => vec![],
    }
}

pub(super) fn summary(tk: &Tk, r: &Report, groups: &[Group], hidden: bool) -> El {
    let line = || {
        row()
            .w_full()
            .center_y()
            .gap(tk.r(0.75))
            .px(tk.r(EDGE))
            .py(tk.r(0.625))
            .border_sides([1., 0., 0., 0.], tk.border)
            .border_layout()
    };
    let message = match r.country_figures["status"].as_str() {
        _ if r.needs_journals => Some("reports:country.stale"),
        None if !r.country_figures.is_object() && groups.is_empty() => {
            Some("reports:country.empty")
        }
        None if !r.country_figures.is_object() => None,
        Some("ok") => None,
        Some("empty") => Some("reports:country.empty"),
        Some("stale") => Some("reports:country.stale"),
        _ => Some("reports:country.unavailable"),
    };
    if let Some(key) = message {
        return line().child(text(t(key)).font(tk.tsm(400.)).color(tk.muted_fg).wrap());
    }
    let mut list = col().w_full();
    let figures = if r.country_figures.is_object() {
        rows(r, hidden)
    } else {
        journal_rows(r, groups)
    };
    let font = tnum(tk.tsm(500.));
    // One amount column, so the transaction counts beside it line up too.
    let amount_w = figures
        .iter()
        .map(|f| match &f.amount {
            Some(_) if hidden => crate::ui::table::text_width(crate::theme::MASK, font),
            Some(s) => crate::ui::table::text_width(s, font),
            None => 0.,
        })
        .fold(0., f32::max);
    for f in figures {
        let ink = if f.attention { tk.warn.solid } else { tk.fg };
        let mut label = col()
            .grow(1.)
            .w(0.)
            .min_w(0.)
            .gap(tk.r(0.125))
            .child(text(f.label).font(tk.tsm(400.)).color(ink).w_full().wrap());
        if !f.detail.is_empty() {
            label = label.child(
                text(f.detail)
                    .font(tk.txs(400.))
                    .color(tk.muted_fg)
                    .w_full()
                    .wrap(),
            );
        }
        let amount = match f.amount {
            Some(s) => sensitive(s, font, ink, hidden),
            None => text("—").font(font).color(tk.muted_fg),
        };
        let mut item = line().child(label);
        if r.region() == Region::At
            && let Some(source) = f.source
        {
            item = item.child(super::view::transactions_link(
                tk,
                format!("rep-row-{}-link", source.key),
                source,
            ));
        }
        list = list.child(item.child(row().min_w(amount_w).justify_end().child(amount)));
    }
    list
}

pub(crate) fn disclosure(tk: &Tk, key: &'static str, open: bool, label: String) -> El {
    row()
        .key(key)
        .w_full()
        .center_y()
        .role("button")
        .expanded(open)
        .focusable(true)
        .label(label.clone())
        .gap(tk.r(0.5))
        .px(tk.r(EDGE))
        .py(tk.r(0.75))
        .border_sides([1., 0., 0., 0.], tk.border)
        .border_layout()
        .hover(tk.accent)
        .hover_group()
        .child(
            ic(
                if open {
                    &I::CHEVRON_DOWN
                } else {
                    &I::CHEVRON_RIGHT
                },
                tk.r(0.875),
                tk.muted_fg,
            )
            .a11y_hidden(),
        )
        .child(
            text(label)
                .font(tk.tsm(500.))
                .color(tk.muted_fg)
                .group_color(tk.fg),
        )
}

#[cfg(test)]
mod tests {
    use super::super::model::breakdown;
    use super::*;
    use serde_json::json;

    #[test]
    fn austria_preserves_form_cents_and_keeps_off_return_rows_visible() {
        let r = Report::parse(&json!({
            "jurisdictionCode":"AT", "year":2026, "e1kvApplies":true,
            "kennzahlRows":[
                {"code":"172","amountEurCents":42000},
                {"code":"174","amountEurCents":9007199254740993_i64,"amount":90071992547409.92},
                {"code":"176","amountEurCents":1050},
                {"code":"801","amountEurCents":0,"rowCount":0}
            ],
            "breakdown":[
                {"key":"174","transactionCount":1,"transactionIds":["sale"],"rowCount":1},
                {"key":"tax_free","gainLossEur":7,"rowCount":1},
                {"key":"swaps","rowCount":1},
                {"key":"unassigned","gainLossEur":-3,"rowCount":1}
            ]
        }));
        let groups = breakdown(&r);
        let summary = journal_rows(&r, &groups);
        assert_eq!(title(&r), t("reports:country.e1kv"));
        assert_eq!(summary.len(), 6);
        assert!(summary[0].detail.contains("172"));
        assert_eq!(summary[1].amount, form_amount("90071992547409.93", "EUR"));
        assert_eq!(summary[2].amount, form_amount("10.50", "EUR"));
        assert_eq!(summary[3].amount, form_amount("7.00", "EUR"));
        assert!(summary[4].amount.is_none());
        assert!(summary[5].attention);
        assert!(groups[0].rows[1].href.as_ref().unwrap().contains("sale"));
        assert_eq!(groups[1].rows[0].key, "801");
    }

    #[test]
    fn speculation_belongs_to_e1_even_when_it_is_the_only_form() {
        for applies in [false, true] {
            let mut fields = vec![json!({"code":"801","amountEurCents":0,"rowCount":1})];
            if applies {
                fields.push(json!({"code":"174","amountEurCents":100}));
            }
            let r = Report::parse(&json!({
                "jurisdictionCode":"at", "e1kvApplies":applies, "kennzahlRows":fields
            }));
            let groups = breakdown(&r);
            let summary = journal_rows(&r, &groups);
            assert_eq!(summary.len(), if applies { 2 } else { 1 });
            assert_eq!(summary.last().unwrap().detail, "E 1 · KZ 801");
            assert_eq!(title(&r).contains("1kv"), applies);
        }
    }

    #[test]
    fn journal_summaries_keep_the_book_currency_and_only_show_applicable_periods() {
        for (code, currency) in [
            ("AU", "AUD"),
            ("IN", "INR"),
            ("NZ", "NZD"),
            ("ZA", "ZAR"),
            ("NONE", "CHF"),
            ("GENERIC", "USD"),
        ] {
            let r = Report::parse(&json!({
                "jurisdictionCode":code, "fiatCurrency":currency,
                "breakdown":[
                    {"key":"short_term","rowCount":2,"gainLossEur":-2.55},
                    {"key":"income","rowCount":1,"incomeEur":30}
                ]
            }));
            let groups = breakdown(&r);
            let summary = journal_rows(&r, &groups);
            assert_eq!(summary.len(), 2);
            assert_eq!(summary[0].amount, form_amount("-2.55", currency));
            assert_eq!(summary[1].amount, form_amount("30.00", currency));
            let label = match code {
                "AU" => "reports:country.auShort",
                "GENERIC" => "reports:country.short",
                _ => "reports:country.balance",
            };
            assert_eq!(summary[0].label, t(label));
            if !matches!(code, "GENERIC" | "NONE") {
                assert!(title(&r).contains(&r.region_name()));
            }
        }
    }

    #[test]
    fn exemption_status_comes_from_the_core_and_is_hidden_with_the_amount() {
        let r = Report::parse(&json!({
            "jurisdictionCode":"DE", "fiatCurrency":"EUR",
            "countryFigures":{"status":"ok","p23":{"limit":"1000.00","result":"exempt_freigrenze"},
             "net_gain":"1000.00","outside":"0.00","mining":"42.00"}
        }));
        let figures = rows(&r, false);
        assert_eq!(figures.len(), 4);
        assert!(figures[0].detail.contains("Below"));
        assert!(!rows(&r, true)[0].detail.contains("Below"));
        assert!(figures[2].amount.is_none());
        assert_eq!(title(&r), "Anlage SO");
    }

    #[test]
    fn unknown_form_years_have_no_guessed_boxes_and_decimals_keep_all_digits() {
        let r = Report::parse(&json!({
            "jurisdictionCode":"US", "fiatCurrency":"USD",
            "countryFigures":{"status":"ok","short_gain":"9007199254740993.01","long_gain":"-0.00","fee_cost":"0.00"}
        }));
        let figures = rows(&r, false);
        assert_eq!(figures.len(), 3);
        assert_eq!(
            figures[0].amount.as_deref(),
            Some("$9,007,199,254,740,993.01")
        );
        assert_eq!(figures[1].amount.as_deref(), Some("$0.00"));
        assert_eq!(figures[0].detail, t("reports:country.unknownForm"));
        assert_eq!(
            title(&Report::default()),
            t("reports:breakdown.titleGeneric")
        );
    }
}
