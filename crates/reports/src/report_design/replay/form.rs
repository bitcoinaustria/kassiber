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

/// The one table of a form that holds certain figures.
struct Table<'a, const N: usize> {
    /// Where the columns asked for stand.
    places: [usize; N],
    rows: &'a [Value],
    /// Whether each has the title Kassiber prints. Figures under another name
    /// say something else. Ask only after comparing them: a wrong figure is
    /// wrong under any title.
    titled: Result<()>,
}

/// Finds the table `id`. Each of `columns` is a key and its title.
fn table<'a, const N: usize>(
    data: &'a Value,
    id: &str,
    columns: [(&str, &str); N],
    lang: Lang,
) -> Result<Table<'a, N>> {
    let sections = list(data, "sections").iter();
    let mut tables = sections
        .flat_map(|section| list(section, "blocks"))
        .filter(|block| text(block, "id") == id);
    let (Some(table), None) = (tables.next(), tables.next()) else {
        return Err(RENDER);
    };
    let (mut places, mut titled) = ([0; N], Ok(()));
    for (place, (key, label)) in places.iter_mut().zip(columns) {
        let mut found = list(table, "columns").iter().enumerate();
        let mut found = found.by_ref().filter(|(_, c)| text(c, "key") == key);
        let (Some((at, column)), None) = (found.next(), found.next()) else {
            return Err(RENDER);
        };
        if text(column, "label") != lang.t(label) {
            titled = Err(RENDER);
        }
        *place = at;
    }
    Ok(Table {
        places,
        rows: list(table, "rows"),
        titled,
    })
}

fn cell(row: &Value, at: usize) -> Result<String> {
    let Value::List(cells) = row else {
        return Err(RENDER);
    };
    cells.get(at).map(super::super::py_str).ok_or(RENDER)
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

    /// The E 1kv is about one year. Its overview, its proof page and the table
    /// a reader copies from print the fields.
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
        let columns = [
            ("kennzahl", "col.kennzahl"),
            ("amount_eur", "col.amount_eur"),
        ];
        let table = table(data, "e1kv_kennzahlen", columns, lang)?;
        let [code_at, amount_at] = table.places;
        let mut seen = Vec::new();
        for row in table.rows {
            let (code, shown) = (cell(row, code_at)?, cell(row, amount_at)?);
            let sum = form.fields.iter().find(|(name, _)| *name == code);
            // Kassiber fills no other field, so another amount there is not its own.
            let fits = match sum {
                Some((_, sum)) => Totals::printed(sum, lang)?.contains(&shown),
                None => shown == "\u{2014}" || shown == lang.number(&Decimal::zero(), 2),
            };
            if !fits || seen.contains(&code) {
                return Err(BAD);
            }
            seen.push(code);
        }
        let fields = &mut form.fields.iter();
        if !fields.all(|(code, _)| seen.contains(code)) {
            return Err(BAD);
        }
        table.titled
    }

    /// Germany's form has two tables with one row for each year.
    pub(super) fn check_anlage_so(&self, data: &Value, lang: Lang) -> Result<()> {
        let year = ("tax_year", "col.tax_year");
        let sales = [
            year,
            ("p23_proceeds", "de.col.proceeds"),
            ("p23_cost", "de.col.cost"),
            ("p23_expenses", "de.col.expenses"),
            ("p23_net_gain", "de.col.net_gain"),
        ];
        let fields = ["proceeds", "cost_basis", "expenses", "gain_loss"];
        self.yearly(table(data, "anlage_so", sales, lang)?, fields, lang)?;
        let income = [
            year,
            ("p22_3_total", "de.col.p22_3_total"),
            ("mining_total", "de.col.mining"),
        ];
        let fields = ["services", "mining"];
        self.yearly(
            table(data, "anlage_so_leistungen", income, lang)?,
            fields,
            lang,
        )
    }

    /// A table with the year first and then one amount for each of `fields`.
    fn yearly<const N: usize, const M: usize>(
        &self,
        table: Table<'_, N>,
        fields: [&str; M],
        lang: Lang,
    ) -> Result<()> {
        if table.rows.len() != self.years.len() {
            return Err(RENDER);
        }
        for (row, form) in table.rows.iter().zip(&self.years) {
            if cell(row, table.places[0])? != form.year.to_string() {
                return Err(BAD);
            }
            for (at, field) in table.places[1..].iter().zip(fields) {
                let sum = form.fields.iter().find(|(name, _)| name == field);
                let (_, sum) = sum.ok_or(BAD)?;
                if !Totals::printed(sum, lang)?.contains(&cell(row, *at)?) {
                    return Err(BAD);
                }
            }
        }
        table.titled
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
        let row =
            |code: &str, amount: String| json!([get(&format!("row {code}"), code), "", amount]);
        let mut rows: Vec<_> = amounts
            .iter()
            .map(|(code, amount)| row(code, get(&format!("table {code}"), &get(code, amount))))
            .collect();
        rows.push(row("803", get("table 803", "0,00")));
        rows.push(row("175", get("table 175", "\u{2014}")));
        load(json!({
            "meta": {"keywords": ["kassiber", "austrian_e1kv", get("country", "at")]},
            "sections": [
                {"id": "scope", "blocks": [{"rows": [
                    {"label": lang.t("col.tax_year"), "value": get("year", "2025")},
                    {"label": lang.t("scope.method"), "value": get("method", "FIFO")},
                ]}]},
                {"id": "summary", "blocks": [{"items": items}]},
                {"id": "form", "blocks": [{"id": "e1kv_kennzahlen", "columns": [
                    {"key": "kennzahl", "label": get("label", lang.t("col.kennzahl"))},
                    {"key": "field", "label": lang.t("col.field")},
                    {"key": "amount_eur", "label": lang.t("col.amount_eur")},
                ], "rows": rows}]},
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
            // The table a reader copies from, alone.
            ("table 174", "9.999.999,00"),
            ("table 801", "\u{2014}"),
            // A field Kassiber never fills, one that is missing, and one twice.
            ("table 803", "12,00"),
            ("table 175", "12,00"),
            ("row 174", "999"),
            ("row 175", "174"),
            ("year", "2024"),
            ("method", "HIFO"),
            ("country", "de"),
        ] {
            assert_eq!(check(&[change]), Err(BAD), "{change:?}");
        }
        // Another version may name a column otherwise. The reader compares then.
        assert_eq!(check(&[("label", "Feld")]), Err(RENDER));
        // A wrong figure is wrong under any title.
        let both = [("label", "Feld"), ("table 174", "9.999.999,00")];
        assert_eq!(check(&both), Err(BAD));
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
        let table = |id: &str, columns: &[(&str, &str)], cells: &[&str]| {
            let columns = columns.iter();
            let columns: Vec<_> = columns
                .map(|(key, label)| json!({"key": key, "label": lang.t(label)}))
                .collect();
            json!({"id": id, "columns": columns, "rows": [cells]})
        };
        let sales = [
            ("tax_year", "col.tax_year"),
            ("p23_proceeds", "de.col.proceeds"),
            ("p23_cost", "de.col.cost"),
            ("p23_expenses", "de.col.expenses"),
            ("p23_net_gain", "de.col.net_gain"),
        ];
        let printed = |sales: [(&str, &str); 5], sale: [&str; 5], income: [&str; 3]| {
            let columns = [
                ("tax_year", "col.tax_year"),
                ("p22_3_total", "de.col.p22_3_total"),
                ("mining_total", "de.col.mining"),
            ];
            let sales = table("anlage_so", &sales, &sale);
            let services = table("anlage_so_leistungen", &columns, &income);
            let data = load(json!({"sections": [{"blocks": [sales, services]}]}));
            forms.check_anlage_so(&data, lang)
        };
        let check = |sale, income| printed(sales, sale, income);
        let sale = ["2024", "18.200,16", "9.000,00", "1,50", "9.198,66"];
        let income = ["2024", "12,00", "0,00"];
        assert_eq!(check(sale, income), Ok(()));
        // Proceeds called costs and costs called proceeds, with every figure right.
        let mut swapped = sales;
        (swapped[1].1, swapped[2].1) = (sales[2].1, sales[1].1);
        assert_eq!(printed(swapped, sale, income), Err(RENDER));
        let mut wrong = sale;
        wrong[4] = "9.999,00";
        assert_eq!(printed(swapped, wrong, income), Err(BAD));
        // The columns may stand in another order.
        let (mut order, mut cells) = (sales, sale);
        order.swap(1, 4);
        cells.swap(1, 4);
        assert_eq!(printed(order, cells, income), Ok(()));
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
