//! An independent read of the report a proof names. Only the listed fields
//! are compared with the proven totals. Never take a hash or an assertion of
//! equality from the writer.
use super::{check_page, list, text, value, Context, Decimal, Lang, Rounding, Value};
use base64::{engine::general_purpose::STANDARD, Engine};
use kassiber_pdf::engine;
use kassiber_verify::{
    export::ExportCheck,
    pdf,
    proof::{Proof, Statement},
    Result,
};
use serde_json::{json, Value as Json};
mod archive;

const BAD: &str = "report does not reproduce the proven figures";
const RENDER: &str = "cannot reproduce the supplied report with this renderer";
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
/// Place it inside the QR-covered incremental update as PDF comments.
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

fn replay(bytes: &[u8]) -> Result<Option<Value>> {
    let Some(pos) = bytes.windows(START.len()).rposition(|w| w == START) else {
        return Ok(None);
    };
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
    let at = check_page::reserve(&mut printed.bytes, &encode(&data)?).ok_or(RENDER)?;
    // KPDF1 validates this exact slot (including pixels) independently.
    let slot = at..at + pdf::SLOT;
    printed.bytes[slot.clone()].copy_from_slice(bytes.get(slot).ok_or(RENDER)?);
    if printed.bytes != bytes {
        return Err(RENDER);
    }
    Ok(Some(data))
}

struct Totals([Decimal; 3]);
impl Totals {
    fn new(calc: &Json) -> Result<Self> {
        let rows = calc["summary"]
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or(BAD)?;
        let mut totals = FIELDS.map(|_| Decimal::zero());
        // More than the maximum significant digits plus alignment and carry
        // for every row in the bounded guest journal. Round only for display.
        let ctx = Context::new(256, Rounding::HalfEven);
        for row in rows {
            for (field, total) in FIELDS.into_iter().zip(&mut totals) {
                let amount = amount(row[field].as_str().ok_or(BAD)?)?;
                *total = total.add(&amount, &ctx).map_err(|_| BAD)?;
            }
        }
        Ok(Self(totals))
    }
    fn check_pdf(&self, data: &Value, lang: Lang, country: &str) -> Result<String> {
        let meta = value(data, "meta");
        let sections = list(data, "sections");
        let summary = sections.get(1).ok_or(BAD)?;
        let kpis = list(summary, "blocks").first().ok_or(BAD)?;
        let items = list(kpis, "items");
        if list(meta, "keywords") != [super::s("kassiber"), super::s("full"), super::s(country)]
            || super::get(meta, "watermark").is_some()
            || super::get(meta, "compact_statement").is_some()
            || text(summary, "id") != "summary"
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
            return Err(BAD);
        }
        let currency = currency(&text(&items[3], "label"))?;
        for ((item, key), total) in items[3..].iter().zip(LABELS).zip(&self.0) {
            let label = lang.tf(key, &[("fiat", &currency)]);
            if text(item, "label") != label
                || sections
                    .iter()
                    .flat_map(|s| list(s, "blocks"))
                    .flat_map(|b| list(b, "items"))
                    .filter(|i| text(i, "label") == label)
                    .count()
                    != 1
                || text(item, "value") != lang.number(total, 2)
                || text(item, "tone") != "ink"
                || !text(item, "detail").is_empty()
            {
                return Err(BAD);
            }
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
        return Err(BAD);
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
/// names what was compared. A report without its print data, as one with
/// hidden names, only has its file checked.
pub fn check_figures(proof: &Proof, bytes: &[u8]) -> Result<Json> {
    proof.matches(bytes)?;
    let mut checked = json!({"file":true,"pdf_render":false,"calculated_fields":[]});
    let Statement::Report { code, .. } = &proof.statement else {
        return Ok(checked);
    };
    let labels = ExportCheck::parse(code)?.labels();
    let mut fields = labels.split('|');
    let country = fields.next().ok_or(BAD)?;
    if fields.next() != Some("full-report") {
        return Err(BAD);
    }
    let lang = Lang::for_country(country);
    let totals = Totals::new(&proof.result()?)?;
    if bytes.starts_with(b"%PDF-") {
        if pdf::pdf_labels(&pdf::embedded_code(bytes)?)? != labels {
            return Err(BAD);
        }
        let Some(data) = replay(bytes)? else {
            return Ok(checked);
        };
        checked["source"] =
            json!({"section":"summary","unit_label":totals.check_pdf(&data, lang, country)?});
        checked["pdf_render"] = json!(true);
    } else {
        checked["source"] = archive::check(bytes, &totals, lang, country)?;
    }
    checked["calculated_fields"] =
        json!(["realized_proceeds", "realized_cost_basis", "realized_gain"]);
    checked["decimal_places"] = json!(2);
    checked["amounts"] = json!(totals
        .0
        .iter()
        .map(|n| Lang::En.number(n, 2))
        .collect::<Vec<_>>());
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
    let checked = check_figures(&proof, &base)?;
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

    fn totals() -> Totals {
        Totals::new(&json!({"summary":[
            {"proceeds":"1E-1","cost_basis":"155E-2","gain_loss":"-145E-2"},
            {"proceeds":"2E-1","cost_basis":"0","gain_loss":"2E-1"}
        ]}))
        .unwrap()
    }

    #[test]
    fn checks_newly_rendered_reports_even_if_their_internal_hashes_match() {
        let totals = totals();
        for entry in kassiber_tax_countries::COUNTRIES {
            let code = entry.code;
            for (gain, ok) in [("-1.25", true), ("-1.24", false)] {
                let doc = document(code, gain);
                let input = check_page::check_document(&doc, false).unwrap();
                assert_eq!(
                    totals.check_pdf(&input.data, doc.lang, code).is_ok(),
                    ok,
                    "{code} PDF"
                );
                for (kind, bytes) in [
                    ("csv", design::csv_zip(&doc).unwrap()),
                    ("xlsx", design::xlsx(&doc).unwrap()),
                ] {
                    assert_eq!(
                        archive::check(&bytes, &totals, doc.lang, code).is_ok(),
                        ok,
                        "{code} {kind}"
                    );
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
        let input = check_page::check_document(&doc, false).unwrap();
        let comments = encode(&input.data).unwrap();
        let mut bytes = engine::render(input).unwrap().bytes;
        let at = check_page::reserve(&mut bytes, &comments).unwrap();
        let stamp = |bytes: &mut [u8]| {
            let check =
                ExportCheck::create(false, &[42; 16], "de|full-report|1.0|1234567").unwrap();
            pdf::fill_slot(bytes, at, check, false).unwrap();
            pdf::compare_pdf(&pdf::embedded_code(bytes).unwrap(), bytes).unwrap();
        };
        stamp(&mut bytes);
        let data = replay(&bytes).unwrap().unwrap();
        totals().check_pdf(&data, doc.lang, "de").unwrap();
        bytes[48] ^= 1;
        stamp(&mut bytes);
        assert!(replay(&bytes).is_err());
    }
}
