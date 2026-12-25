//! The figures of a tax form: Austria's E 1kv, and Germany's Anlage SO in the
//! full report.
use super::{
    amount, list, method_name, text, value, Decimal, Json, Lang, Result, Totals, Value, BAD, RENDER,
};
use serde_json::json;

/// One year's form, with its fields in the order the form has them.
struct Form {
    year: i64,
    fields: Vec<(String, Decimal)>,
}

/// The forms a proof returned. Empty for a country whose form we do not fill.
pub(super) struct Forms {
    years: Vec<Form>,
    method: String,
}

/// The value printed beside `label` in the first block of facts.
fn fact(data: &Value, label: &str) -> Result<String> {
    let scope = list(data, "sections").first().ok_or(RENDER)?;
    let blocks = list(scope, "blocks").iter();
    let mut found = blocks
        .flat_map(|block| list(block, "rows"))
        .filter(|fact| text(fact, "label") == label);
    match (found.next(), found.next()) {
        (Some(fact), None) if text(scope, "id") == "scope" => Ok(text(fact, "value")),
        _ => Err(RENDER),
    }
}

impl Forms {
    pub(super) fn new(calculated: &Json) -> Result<Self> {
        let mut years = Vec::new();
        for year in calculated["years"].as_array().ok_or(BAD)? {
            let Some(form) = year["form"].as_object() else {
                continue;
            };
            let field = |(name, value): (&String, &Json)| {
                Ok((name.clone(), amount(value.as_str().ok_or(BAD)?)?))
            };
            years.push(Form {
                year: year["year"].as_i64().ok_or(BAD)?,
                fields: form.iter().map(field).collect::<Result<_>>()?,
            });
        }
        let method = calculated["method"].as_str().ok_or(BAD)?.to_uppercase();
        Ok(Self { years, method })
    }

    /// The answer for a checker: `forms`, in English numbers.
    pub(super) fn show(&self, checked: &mut Json) {
        if self.years.is_empty() {
            return;
        }
        let fields = |form: &Form| -> Vec<Json> {
            let field = |(name, sum): &(String, Decimal)| json!([name, Lang::En.number(sum, 2)]);
            form.fields.iter().map(field).collect()
        };
        let years = self.years.iter();
        checked["decimal_places"] = json!(2);
        checked["forms"] = years
            .map(|form| json!({"year": form.year, "fields": fields(form)}))
            .collect();
    }

    /// The E 1kv is about one year. Its overview and its proof page print the
    /// fields.
    pub(super) fn check_e1kv(&self, data: &Value, lang: Lang, country: &str) -> Result<()> {
        let [form] = self.years.as_slice() else {
            return Err(BAD);
        };
        let meta = value(data, "meta");
        let keywords = ["kassiber", "austrian_e1kv", country].map(super::super::s);
        if list(meta, "keywords") != keywords || super::super::get(meta, "watermark").is_some() {
            return Err(BAD);
        }
        let method = fact(data, lang.t("scope.method"))?;
        let used =
            method == method_name(lang, &self.method) || method.eq_ignore_ascii_case(&self.method);
        if !used || fact(data, lang.t("col.tax_year"))? != form.year.to_string() {
            return Err(BAD);
        }
        let sections = list(data, "sections").iter();
        let mut overviews = sections.filter(|section| text(section, "id") == "summary");
        let overview = overviews.next().ok_or(RENDER)?;
        let [figures] = list(overview, "blocks") else {
            return Err(RENDER);
        };
        let items = list(figures, "items");
        if overviews.next().is_some() || items.len() != form.fields.len() {
            return Err(RENDER);
        }
        let page = list(value(data, "check"), "facts");
        if page.len() != items.len() {
            return Err(BAD);
        }
        for ((item, repeated), (code, sum)) in items.iter().zip(page).zip(&form.fields) {
            let field = format!("{} {code}", lang.t("col.kennzahl"));
            if text(item, "detail") != field
                || text(item, "label") != lang.t(&format!("at.headline.{code}"))
            {
                return Err(RENDER);
            }
            let shown = Totals::printed(sum, lang)?.map(|sum| format!("{sum}\u{a0}\u{20ac}"));
            if !shown.contains(&text(item, "value"))
                || text(repeated, "label") != format!("{} ({field})", text(item, "label"))
                || text(repeated, "value") != text(item, "value")
            {
                return Err(BAD);
            }
        }
        Ok(())
    }

    /// Germany's form has two tables with one row for each year.
    pub(super) fn check_anlage_so(&self, data: &Value, lang: Lang) -> Result<()> {
        for (id, columns) in [
            (
                "anlage_so",
                &[
                    ("p23_proceeds", "proceeds"),
                    ("p23_cost", "cost_basis"),
                    ("p23_expenses", "expenses"),
                    ("p23_net_gain", "gain_loss"),
                ][..],
            ),
            (
                "anlage_so_leistungen",
                &[("p22_3_total", "services"), ("mining_total", "mining")],
            ),
        ] {
            let sections = list(data, "sections").iter();
            let mut tables = sections
                .flat_map(|section| list(section, "blocks"))
                .filter(|block| text(block, "id") == id);
            let table = tables.next().ok_or(RENDER)?;
            let (names, rows) = (list(table, "columns"), list(table, "rows"));
            if tables.next().is_some() || rows.len() != self.years.len() {
                return Err(RENDER);
            }
            let at = |key: &str| {
                let found = names.iter().position(|column| text(column, "key") == key);
                found.ok_or(RENDER)
            };
            let year = at("tax_year")?;
            for (row, form) in rows.iter().zip(&self.years) {
                let Value::List(cells) = row else {
                    return Err(RENDER);
                };
                let cell = |at: usize| cells.get(at).map(super::super::py_str).ok_or(RENDER);
                if cell(year)? != form.year.to_string() {
                    return Err(BAD);
                }
                for (column, field) in columns {
                    let sum = form.fields.iter().find(|(name, _)| name == field);
                    let (_, sum) = sum.ok_or(BAD)?;
                    if !Totals::printed(sum, lang)?.contains(&cell(at(column)?)?) {
                        return Err(BAD);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(json: Json) -> Value {
        kassiber_pytext::loads(&json.to_string()).unwrap()
    }

    /// What the template gets for a form that prints `changes` instead of the
    /// proven figures.
    fn printed(changes: &[(&str, &str)]) -> Value {
        let lang = Lang::for_country("at");
        let get = |key: &str, proven: &str| {
            let change = changes.iter().find(|(name, _)| *name == key);
            change.map_or(proven, |(_, shown)| *shown).to_owned()
        };
        let amounts = [
            ("172", "420,00"),
            ("174", "5.639,57"),
            ("176", "0,00"),
            ("801", "0,00"),
        ];
        let field = |code: &str| format!("{} {code}", lang.t("col.kennzahl"));
        let euro = |amount: String| format!("{amount}\u{a0}€");
        let items = amounts.map(|(code, amount)| {
            json!({"label": lang.t(&format!("at.headline.{code}")), "detail": field(code),
                "value": euro(get(code, amount))})
        });
        let facts = amounts.map(|(code, amount)| {
            let shown = get(&format!("page {code}"), &get(code, amount));
            let label = lang.t(&format!("at.headline.{code}"));
            json!({"label": format!("{label} ({})", field(code)), "value": euro(shown)})
        });
        load(json!({
            "meta": {"keywords": ["kassiber", "austrian_e1kv", get("country", "at")]},
            "sections": [
                {"id": "scope", "blocks": [{"rows": [
                    {"label": lang.t("col.tax_year"), "value": get("year", "2025")},
                    {"label": lang.t("scope.method"), "value": get("method", "FIFO")},
                ]}]},
                {"id": "summary", "blocks": [{"items": items}]},
            ],
            "check": {"facts": facts},
        }))
    }

    #[test]
    fn a_form_shows_exactly_what_was_proven() {
        let lang = Lang::for_country("at");
        let calculated = json!({"method": "fifo", "years": [{"year": 2025, "form":
            {"172": "42E1", "174": "563957E-2", "176": "0", "801": "0E-2"}}]});
        let forms = Forms::new(&calculated).unwrap();
        let check = |changes: &[(&str, &str)]| forms.check_e1kv(&printed(changes), lang, "at");
        assert_eq!(check(&[]), Ok(()));
        for change in [
            ("172", "419,99"),
            ("174", "0,01"),
            ("176", "1,00"),
            ("801", "5,00"),
            ("page 174", "9.999.999,00"),
            ("year", "2024"),
            ("method", "HIFO"),
            ("country", "de"),
        ] {
            assert_eq!(check(&[change]), Err(BAD), "{change:?}");
        }
        // Another year's proof, and the totals of all years, prove no form.
        let two = json!({"method": "fifo", "years":
            [calculated["years"][0], calculated["years"][0]]});
        for other in [two, json!({"method": "fifo", "years": [{"year": 2025}]})] {
            let forms = Forms::new(&other).unwrap();
            assert_eq!(forms.check_e1kv(&printed(&[]), lang, "at"), Err(BAD));
        }
    }

    #[test]
    fn both_tables_of_the_german_form_are_compared() {
        let lang = Lang::for_country("de");
        let forms = Forms::new(&json!({"method": "fifo", "years": [{"year": 2024, "form": {
            "proceeds": "182001600E-4", "cost_basis": "9000", "expenses": "15E-1",
            "gain_loss": "91986600E-4", "services": "12", "mining": "0"}}]}))
        .unwrap();
        let table = |id: &str, keys: &[&str], cells: &[&str]| {
            let columns: Vec<_> = keys.iter().map(|key| json!({"key": key})).collect();
            json!({"id": id, "columns": columns, "rows": [cells]})
        };
        let check = |sale: [&str; 5], income: [&str; 3]| {
            let keys = [
                "tax_year",
                "p23_proceeds",
                "p23_cost",
                "p23_expenses",
                "p23_net_gain",
            ];
            let sales = table("anlage_so", &keys, &sale);
            let keys = ["tax_year", "p22_3_total", "mining_total"];
            let services = table("anlage_so_leistungen", &keys, &income);
            let data = load(json!({"sections": [{"blocks": [sales, services]}]}));
            forms.check_anlage_so(&data, lang)
        };
        let sale = ["2024", "18.200,16", "9.000,00", "1,50", "9.198,66"];
        let income = ["2024", "12,00", "0,00"];
        assert_eq!(check(sale, income), Ok(()));
        for at in 0..5 {
            let mut other = sale;
            other[at] = "2023";
            assert_eq!(check(other, income), Err(BAD), "{at}");
        }
        for at in 0..3 {
            let mut other = income;
            other[at] = "2023";
            assert_eq!(check(sale, other), Err(BAD), "{at}");
        }
        assert_eq!(
            forms.check_anlage_so(&load(json!({"sections": []})), lang),
            Err(RENDER)
        );
    }
}
