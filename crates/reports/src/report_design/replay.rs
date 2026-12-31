//! Independently read the figures in the report a proof names.
use super::{check_page, list, method_name, text, value, Context, Decimal, Lang, Rounding, Value};
use base64::{engine::general_purpose::STANDARD, Engine};
use kassiber_pdf::engine;
use kassiber_verify::{
    export::ExportCheck,
    pdf,
    proof::{fits_country, Proof, Statement, FORM},
    Result,
};
use serde_json::{json, Value as Json};
mod archive;
mod figures;
mod form;
use form::Forms;

const BAD: &str = "report does not reproduce the proven figures";
/// No word against the file: another version may lay it out in another way.
const RENDER: &str = "cannot read the figures in this report";
/// A mandatory row check could not run. Never show a successful summary check.
pub const UNREADABLE_LAYOUT: &str = "cannot verify the printed rows in this PDF layout";
const START: &[u8] = b"\n%KassiberPrint1\n";
const END: &[u8] = b"%EndKassiberPrint1\n";
const LIMIT: usize = 8 * 1024 * 1024;
const FIELDS: [&str; 3] = ["proceeds", "cost_basis", "gain_loss"];
const LABELS: [&str; 3] = [
    "kpi.realized_proceeds_income",
    "kpi.realized_cost_basis",
    "kpi.realized_gain_income",
];

/// Only the post-formatting Typst data, never a book or the source model.
/// Names a report hides are gone before that. Place it inside the QR-covered
/// incremental update as PDF comments.
pub(super) fn encode(data: &Value) -> Result<Vec<u8>> {
    let raw = kassiber_pyjson::dumps(data, &Default::default()).map_err(|_| RENDER)?;
    if raw.len() > LIMIT {
        return Err("report exceeds the local replay limit");
    }
    let mut out = START.to_vec();
    let compressed = miniz_oxide::deflate::compress_to_vec(raw.as_bytes(), 6);
    for line in STANDARD.encode(compressed).as_bytes().chunks(220) {
        out.push(b'%');
        out.extend(line);
        out.push(b'\n');
    }
    out.extend(END);
    Ok(out)
}

fn replay(bytes: &[u8]) -> Result<Value> {
    let pos = bytes
        .windows(START.len())
        .rposition(|w| w == START)
        .ok_or(RENDER)?;
    let rest = &bytes[pos + START.len()..];
    let end = rest
        .windows(END.len())
        .position(|w| w == END)
        .ok_or(RENDER)?;
    let mut encoded = vec![];
    for line in rest[..end].split_inclusive(|b| *b == b'\n') {
        encoded.extend(
            line.strip_prefix(b"%")
                .and_then(|l| l.strip_suffix(b"\n"))
                .ok_or(RENDER)?,
        );
    }
    let z = STANDARD.decode(encoded).map_err(|_| RENDER)?;
    let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(&z, LIMIT).map_err(|_| RENDER)?;
    // Bound nesting before the order-preserving parser and reject non-JSON numbers.
    serde_json::from_slice::<Json>(&raw).map_err(|_| RENDER)?;
    let data = kassiber_pytext::loads(std::str::from_utf8(&raw).map_err(|_| RENDER)?)
        .map_err(|_| RENDER)?;
    let meta = value(&data, "meta");
    let [y, m, d, h, i, s] = list(meta, "date") else {
        return Err(RENDER);
    };
    let part = |v: &Value| match v {
        Value::Int(n) => i32::try_from(n.clone()).map_err(|_| RENDER),
        _ => Err(RENDER),
    };
    let u = |v| u8::try_from(part(v)?).map_err(|_| RENDER);
    let created = engine::Stamp {
        year: part(y)?,
        month: u(m)?,
        day: u(d)?,
        hour: u(h)?,
        minute: u(i)?,
        second: u(s)?,
    };
    // Never use a template, asset path, or font supplied by a sender.
    let mut printed = engine::render(engine::Document {
        template: engine::REPORT,
        data: data.clone(),
        files: Vec::new(),
        created,
    })
    .map_err(|_| RENDER)?;
    if !printed.off_page.is_empty() {
        return Err(RENDER);
    }
    let size = pdf::slot_size(bytes).map_err(|_| RENDER)?;
    let at = check_page::reserve(&mut printed.bytes, &encode(&data)?, size).ok_or(RENDER)?;
    // The embedded comparison validates the exact QR stream independently.
    let slot = at..at + size;
    printed.bytes[slot.clone()].copy_from_slice(bytes.get(slot).ok_or(RENDER)?);
    if printed.bytes != bytes {
        return Err(RENDER);
    }
    Ok(data)
}

/// Room for every digit of a year's sums and for adding them up. Rounding is
/// only for display.
fn exact() -> Context {
    Context::new(256, Rounding::HalfEven)
}

struct Totals {
    sums: [Decimal; 3],
    /// Gains from fees paid in bitcoin, which the three sums leave out.
    fees: Decimal,
    /// As the book stores it.
    method: String,
}
impl Totals {
    fn new(calc: &Json) -> Result<Self> {
        let years = calc["years"]
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or(BAD)?;
        let mut sums = FIELDS.map(|_| Decimal::zero());
        let mut fees = Decimal::zero();
        for year in years {
            let fields = FIELDS.into_iter().zip(&mut sums);
            for (field, sum) in fields.chain([("fees", &mut fees)]) {
                if field == "fees" && year[field].is_null() {
                    continue;
                }
                let amount = amount(year[field].as_str().ok_or(BAD)?)?;
                *sum = sum.add(&amount, &exact()).map_err(|_| BAD)?;
            }
        }
        let method = calc["method"].as_str().ok_or(BAD)?.to_uppercase();
        Ok(Self { sums, fees, method })
    }

    fn show(&self, checked: &mut Json) {
        checked["decimal_places"] = json!(2);
        let sums = self.sums.iter().map(|n| Lang::En.number(n, 2));
        checked["amounts"] = sums.collect();
        if !self.fees.is_zero() {
            checked["fees"] = json!(Lang::En.number(&self.fees, 2));
        }
    }

    /// Whether a report that prints `method` names the one that was used.
    fn used(&self, method: &str, lang: Lang) -> bool {
        method == method_name(lang, &self.method) || method.eq_ignore_ascii_case(&self.method)
    }

    /// How a report may print `total`. It adds up binary fractions, so a sum
    /// that ends in half a cent can fall to either side.
    fn printed(total: &Decimal, lang: Lang) -> Result<[String; 2]> {
        let nudge = |by: &str| -> Result<String> {
            let by = by.parse::<Decimal>().map_err(|_| BAD)?;
            Ok(lang.number(&total.add(&by, &exact()).map_err(|_| BAD)?, 2))
        };
        Ok([nudge("-0.000001")?, nudge("0.000001")?])
    }

    fn check_pdf(&self, data: &Value, lang: Lang, country: &str) -> Result<String> {
        let meta = value(data, "meta");
        let sections = list(data, "sections");
        let summary = sections.get(1).ok_or(RENDER)?;
        let kpis = list(summary, "blocks").first().ok_or(RENDER)?;
        let items = list(kpis, "items");
        if list(meta, "keywords") != [super::s("kassiber"), super::s("full"), super::s(country)]
            || super::get(meta, "watermark").is_some()
            || super::get(meta, "compact_statement").is_some()
        {
            return Err(BAD);
        }
        if text(summary, "id") != "summary"
            || text(summary, "title") != lang.t("summary.title.figures")
            || sections
                .iter()
                .filter(|s| text(s, "id") == "summary")
                .count()
                != 1
            || list(summary, "blocks")
                .iter()
                .filter(|b| text(b, "t") == "kpis")
                .count()
                != 1
            || text(kpis, "t") != "kpis"
            || items.len() != 6
        {
            return Err(RENDER);
        }
        let scope = sections.first().ok_or(RENDER)?;
        let mut methods = list(scope, "blocks")
            .iter()
            .flat_map(|b| list(b, "rows"))
            .filter(|fact| text(fact, "label") == lang.t("scope.method"));
        let method = methods.next().ok_or(RENDER)?;
        if text(scope, "id") != "scope" || methods.next().is_some() {
            return Err(RENDER);
        }
        if !self.used(&text(method, "value"), lang) {
            return Err(BAD);
        }
        let currency = currency(&text(&items[3], "label"))?;
        for ((item, key), total) in items[3..].iter().zip(LABELS).zip(&self.sums) {
            let label = lang.tf(key, &[("fiat", &currency)]);
            if text(item, "label") != label
                || sections
                    .iter()
                    .flat_map(|s| list(s, "blocks"))
                    .flat_map(|b| list(b, "items"))
                    .filter(|i| text(i, "label") == label)
                    .count()
                    != 1
                || text(item, "tone") != "ink"
                || !text(item, "detail").is_empty()
            {
                return Err(RENDER);
            }
            if !Self::printed(total, lang)?.contains(&text(item, "value")) {
                return Err(BAD);
            }
        }
        // The proof page prints them again.
        let page = list(value(data, "check"), "facts");
        let same = |a: &Value, b: &Value| {
            ["label", "value"]
                .iter()
                .all(|key| text(a, key) == text(b, key))
        };
        if page.len() != 3 || !page.iter().zip(&items[3..]).all(|(a, b)| same(a, b)) {
            return Err(BAD);
        }
        Ok(currency)
    }
}

fn currency(label: &str) -> Result<String> {
    let unit = label
        .trim_end_matches([')', '）'])
        .chars()
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<String>();
    if unit.len() != 3 || !unit.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(RENDER);
    }
    Ok(unit)
}
fn amount(raw: &str) -> Result<Decimal> {
    if raw.len() > 80
        || !raw
            .bytes()
            .all(|b| b.is_ascii_digit() || b"+-.Ee".contains(&b))
    {
        return Err(BAD);
    }
    let d = raw.parse::<Decimal>().map_err(|_| BAD)?;
    if d.exponent() < -80 || d.adjusted() > 80 {
        return Err(BAD);
    }
    Ok(d)
}

/// Compares the totals in `proof` with the figures in the file itself, and
/// names what was compared.
pub fn check_figures(proof: &Proof, bytes: &[u8]) -> Result<Json> {
    proof.matches(bytes)?;
    match &proof.statement {
        Statement::Report { code, year } => {
            let result = proof.result()?;
            if proof.version()? >= 2 && year.is_none() && bytes.starts_with(b"%PDF-") {
                return check_full_pdf(&result, code, bytes);
            }
            check_report(&result, code, bytes)
        }
        Statement::Funds { .. } | Statement::Continuity { .. } => {
            Ok(json!({"file":true,"calculated_fields":[]}))
        }
    }
}

fn check_full_pdf(result: &Json, code: &str, bytes: &[u8]) -> Result<Json> {
    if result.get("figures").is_none() {
        return Err(BAD);
    }
    // RENDER permits a manual summary comparison on older reports.
    // A v2 full PDF requires the row check even on an unfamiliar layout.
    match check_report(result, code, bytes) {
        Err(RENDER) => Err(UNREADABLE_LAYOUT),
        checked => checked,
    }
}

/// Compares `calculated`, what the tax engine returned, with the report
/// `bytes` whose file code is `code`.
pub fn check_report(calculated: &Json, code: &str, bytes: &[u8]) -> Result<Json> {
    let mut checked = json!({"file":true,"pdf_render":false});
    let labels = ExportCheck::parse(code)?.labels();
    let mut fields = labels.split('|');
    let country = fields.next().ok_or(BAD)?;
    let form = match fields.next() {
        Some("full-report") => false,
        Some(FORM) => true,
        _ => return Err(BAD),
    };
    if !fits_country(country, &calculated["policy"]) {
        return Err(BAD);
    }
    let lang = Lang::for_country(country);
    let forms = Forms::new(calculated)?;
    if form {
        if pdf::pdf_labels(&pdf::embedded_code(bytes)?)? != labels {
            return Err(BAD);
        }
        forms.check_e1kv(&replay(bytes)?, lang, country)?;
        checked["pdf_render"] = json!(true);
        checked["source"] = json!({"section":"summary","unit_label":"EUR"});
        forms.show(&mut checked);
        return Ok(checked);
    }
    let totals = Totals::new(calculated)?;
    if bytes.starts_with(b"%PDF-") {
        if pdf::pdf_labels(&pdf::embedded_code(bytes)?)? != labels {
            return Err(BAD);
        }
        let data = replay(bytes)?;
        let currency = totals.check_pdf(&data, lang, country)?;
        checked["source"] = json!({"section":"summary","unit_label":currency});
        if let Some(digest) = calculated.get("figures") {
            checked["financial_rows"] = figures::check(&data, country, lang, &currency, digest)?;
        }
        checked["pdf_render"] = json!(true);
        if country == "de" {
            forms.check_anlage_so(&data, lang)?;
            forms.show(&mut checked);
        }
    } else {
        checked["source"] = archive::check(bytes, &totals, lang, country)?;
    }
    checked["calculated_fields"] =
        json!(["realized_proceeds", "realized_cost_basis", "realized_gain"]);
    totals.show(&mut checked);
    Ok(checked)
}

/// The answer for a file this version cannot read figures from. It says what
/// was proven and leaves the comparison to the reader.
fn uncompared(proof: &Proof) -> Result<Json> {
    let mut checked = json!({"file":true,"compared":false});
    let (result, forms) = (proof.result()?, Forms::new(&proof.result()?)?);
    if matches!(proof.statement, Statement::Report { year: None, .. }) {
        Totals::new(&result)?.show(&mut checked);
    }
    forms.show(&mut checked);
    Ok(checked)
}

/// Opens a file, checks its proof with the local program and compares the
/// figures. `companion` is the PNG or proof beside a file that carries none.
pub fn verify(bytes: &[u8], companion: Option<&[u8]>) -> std::result::Result<Json, String> {
    use kassiber_verify::{carried, helper};
    let (base, proof) = match companion {
        None => carried::open_pdf(bytes)?,
        Some(beside) => {
            let proof = if beside.starts_with(b"\x89PNG") {
                carried::png_proof(beside)?
            } else {
                beside.to_vec()
            };
            (bytes.to_vec(), Proof::parse(&proof)?)
        }
    };
    let checked = match check_figures(&proof, &base) {
        Err(RENDER) => uncompared(&proof)?,
        Err(UNREADABLE_LAYOUT) => {
            // A failed proof is still invalid even when the layout is unfamiliar.
            helper::verify(&proof)?;
            return Err(UNREADABLE_LAYOUT.into());
        }
        checked => checked?,
    };
    let mut claims = helper::verify(&proof)?;
    claims["checked"] = checked;
    Ok(claims)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report_design::{self as design, Block, Cell, Document};

    fn document(country: &str, gain: &str) -> Document {
        let model = json!({
            "profile":{"tax_country":country,"fiat_currency":"EUR","label":"Test","gains_algorithm":"fifo","tax_long_term_days":365},
            "generated_at":"2026-01-02T03:04:05Z","workspace":"Example",
            "rollups":{"realized":{"proceeds":0.30000000000000004,"cost_basis":1.55,"gain_loss":-1.25}}
        });
        let mut doc = design::full(&kassiber_pytext::loads(&model.to_string()).unwrap());
        let Block::Kpis(items) = &mut doc.sections[1].blocks[0] else {
            panic!()
        };
        items[5].value = Cell::Fiat(amount(gain).unwrap());
        doc
    }

    fn with_proof_page(doc: &Document) -> engine::Document<'static> {
        let args = kassiber_envelope::dict([("_proof", Value::Bool(true))]);
        check_page::final_document(doc, &args).unwrap()
    }

    fn totals() -> Totals {
        Totals::new(&calculated(json!({"kind":"generic"}), "fifo")).unwrap()
    }

    fn calculated(policy: Json, method: &str) -> Json {
        json!({"policy":policy,"method":method,"years":[
            {"year":2023,"proceeds":"1E-1","cost_basis":"155E-2","gain_loss":"-145E-2"},
            {"year":2024,"proceeds":"2E-1","cost_basis":"0","gain_loss":"2E-1","fees":"3"}
        ]})
    }

    #[test]
    fn checks_newly_rendered_reports_even_if_their_internal_hashes_match() {
        let totals = totals();
        for entry in kassiber_tax_countries::COUNTRIES {
            let code = entry.code;
            for (gain, ok) in [("-1.25", true), ("-1.24", false)] {
                let doc = document(code, gain);
                let input = with_proof_page(&doc);
                let is = |checked: Result<()>| checked == if ok { Ok(()) } else { Err(BAD) };
                let checked = totals.check_pdf(&input.data, doc.lang, code);
                assert!(is(checked.map(|_| ())), "{code} PDF");
                for (kind, bytes) in [
                    ("csv", design::csv_zip(&doc).unwrap()),
                    ("xlsx", design::xlsx(&doc).unwrap()),
                ] {
                    let checked = archive::check(&bytes, &totals, doc.lang, code);
                    assert!(is(checked.map(|_| ())), "{code} {kind}");
                }
            }
        }
    }

    #[test]
    fn archive_replay_accepts_windows_and_unix_but_not_mixed_or_unknown_origins() {
        let doc = document("de", "-1.25");
        let totals = totals();
        for mut bytes in [design::csv_zip(&doc).unwrap(), design::xlsx(&doc).unwrap()] {
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
            // High byte of "version made by" in each central directory header.
            let origins: Vec<_> = (0..zip.len())
                .map(|i| zip.by_index(i).unwrap().central_header_start() as usize + 5)
                .collect();
            let check = |bytes: &[u8]| archive::check(bytes, &totals, doc.lang, "de").is_ok();
            for system in [zip::System::Amiga, zip::System::Dos, zip::System::Unix] {
                for &offset in &origins {
                    bytes[offset] = system as u8;
                }
                assert_eq!(check(&bytes), system != zip::System::Amiga);
            }
            bytes[origins[0]] = zip::System::Dos as u8;
            assert!(!check(&bytes));
        }
    }

    #[test]
    fn a_fresh_comparison_code_cannot_replace_the_rendered_page() {
        let doc = document("de", "-1.25");
        let input = with_proof_page(&doc);
        let comments = encode(&input.data).unwrap();
        let mut bytes = engine::render(input).unwrap().bytes;
        let at = check_page::reserve(&mut bytes, &comments, pdf::SLOT).unwrap();
        let stamp = |bytes: &mut [u8]| {
            let check =
                ExportCheck::create(false, &[42; 16], "de|full-report|1.0|1234567").unwrap();
            pdf::fill_slot(bytes, at, check, false).unwrap();
            pdf::compare_pdf(&pdf::embedded_code(bytes).unwrap(), bytes).unwrap();
        };
        stamp(&mut bytes);
        let data = replay(&bytes).unwrap();
        totals().check_pdf(&data, doc.lang, "de").unwrap();
        bytes[48] ^= 1;
        stamp(&mut bytes);
        assert!(replay(&bytes).is_err());
    }

    /// Every later version changes the layout or a label. That must not turn an
    /// honest report into a false one.
    #[test]
    fn a_report_of_another_version_is_unread_and_not_false() {
        let doc = document("generic", "-1.25");
        let input = with_proof_page(&doc);
        let comments = encode(&input.data).unwrap();
        let mut bytes = engine::render(input).unwrap().bytes;
        let at = check_page::reserve(&mut bytes, &comments, pdf::SLOT).unwrap();
        let labels = "generic|full-report|1.0|1234567";
        let calculated = calculated(json!({"kind":"generic"}), "fifo");
        for answer in [None, Some(RENDER)] {
            let check = ExportCheck::create(false, &[42; 16], labels).unwrap();
            pdf::fill_slot(&mut bytes, at, check, true).unwrap();
            let code = file_code(labels, &bytes);
            let checked = check_report(&calculated, &code, &bytes);
            assert_eq!(checked.err(), answer);
            if answer == Some(RENDER) {
                assert_eq!(check_full_pdf(&calculated, &code, &bytes), Err(BAD));
                let mut v2 = calculated.clone();
                v2["figures"] = json!({});
                assert_eq!(check_full_pdf(&v2, &code, &bytes), Err(UNREADABLE_LAYOUT));
            }
            // This version would print this byte in another way.
            bytes[48] ^= 1;
        }
        let other = Lang::for_country("es");
        let xlsx = design::xlsx(&doc).unwrap();
        let checked = archive::check(&xlsx, &totals(), other, "generic");
        assert_eq!(checked, Err(RENDER));
    }

    fn file_code(labels: &str, file: &[u8]) -> String {
        let mut code = ExportCheck::create(false, &[42; 16], labels).unwrap();
        code.update(file);
        code.end_file("").unwrap();
        code.finish().unwrap()
    }

    /// The reader sees the proof page first. It cannot show another figure than
    /// the summary, and it cannot be left out.
    #[test]
    fn the_proof_page_shows_the_same_three_figures() {
        let doc = document("de", "-1.25");
        let data = with_proof_page(&doc).data;
        let check = |facts: Vec<Value>| {
            let (mut data, mut page) = (data.clone(), value(&data, "check").clone());
            super::super::replace(&mut page, "facts", Value::List(facts));
            super::super::replace(&mut data, "check", page);
            totals().check_pdf(&data, doc.lang, "de").is_ok()
        };
        let facts = list(value(&data, "check"), "facts").to_vec();
        assert!(check(facts.clone()));
        assert!(!check(vec![]) && !check(facts[..2].to_vec()));
        for at in 0..3 {
            for key in ["label", "value"] {
                let mut other = facts.clone();
                super::super::replace(&mut other[at], key, super::super::s("5.000.000,00"));
                assert!(!check(other));
            }
        }
    }

    /// Every way a true proof could be put beside a report it does not fit.
    #[test]
    fn a_report_must_show_the_proven_totals_country_and_method() {
        let generic = || json!({"kind":"generic","long_term_days":365});
        let mut hidden = document("generic", "-1.25");
        hidden.apply_privacy_mode();
        for (doc, policy, method, fits) in [
            (document("generic", "-1.25"), generic(), "fifo", true),
            (hidden, generic(), "fifo", true),
            (document("generic", "-1.24"), generic(), "fifo", false),
            (document("generic", "-1.25"), generic(), "hifo", false),
            (document("at", "-1.25"), generic(), "fifo", false),
            (document("at", "-1.25"), json!({"kind":"at"}), "fifo", true),
        ] {
            let args = kassiber_envelope::dict([
                ("_proof", Value::Bool(true)),
                ("_comparison_page", Value::Bool(true)),
            ]);
            let (pdf, _) = check_page::export_pdf(&doc, &args).unwrap();
            let calculated = calculated(policy.clone(), method);
            let plain = format!("{}|full-report|1.0|1234567", doc.country);
            let page = pdf::pdf_labels(&pdf::embedded_code(&pdf).unwrap()).unwrap();
            for (labels, file) in [
                (&page, pdf),
                (&plain, design::csv_zip(&doc).unwrap()),
                (&plain, design::xlsx(&doc).unwrap()),
            ] {
                let checked = check_report(&calculated, &file_code(labels, &file), &file);
                assert_eq!(checked.is_ok(), fits, "{policy} {method} {checked:?}");
                assert!(!fits || checked.unwrap()["fees"] == "3.00");
            }
        }
    }

    #[test]
    fn half_a_cent_may_be_printed_either_way() {
        let half = "27481.435".parse().unwrap();
        let printed = Totals::printed(&half, Lang::En).unwrap();
        assert_eq!(printed, ["27,481.43", "27,481.44"]);
        let plain = "27481.434".parse().unwrap();
        assert_eq!(Totals::printed(&plain, Lang::En).unwrap(), ["27,481.43"; 2]);
    }
}
