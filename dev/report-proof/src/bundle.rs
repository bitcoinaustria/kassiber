use super::*;
use kassiber_verify::{Claim, ROWS};
use serde::Deserialize;

pub struct Bundle {
    pub claim: Claim,
    pub manifest: Vec<u8>,
    pub gains: [u64; ROWS],
}

#[derive(Deserialize)]
struct Manifest {
    schema: String,
    report: String,
    country: String,
    fiat_currency: String,
    kassiber_version: String,
    kassiber_commit: String,
    period: Period,
    files: Vec<Member>,
    #[serde(default)]
    draft: bool,
    preview_notice: Option<String>,
    source_coverage_notice: Option<String>,
}
#[derive(Deserialize)]
struct Period {
    start: String,
    end: String,
}
#[derive(Deserialize)]
struct Member {
    name: String,
    columns: Vec<String>,
    rows: usize,
    sha256: String,
}

fn cents(s: &str) -> Result<u64> {
    let (whole, part) = s.split_once('.').unwrap_or((s, ""));
    if whole.is_empty()
        || (part.is_empty() && s.contains('.'))
        || part.len() > 2
        || !whole
            .bytes()
            .chain(part.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err("expected nonnegative EUR with at most two decimal places".into());
    }
    let fraction = match part.len() {
        0 => 0,
        1 => part.parse::<u64>()? * 10,
        _ => part.parse()?,
    };
    whole
        .parse::<u64>()?
        .checked_mul(100)
        .and_then(|v| v.checked_add(fraction))
        .ok_or_else(|| "cent amount out of range".into())
}

fn member<'a>(dir: &Path, m: &'a Manifest, name: &str) -> Result<(&'a Member, Vec<u8>)> {
    // All paths come from callers in this module, never from a manifest.
    let mut files = m.files.iter().filter(|f| f.name == name);
    let entry = files.next().ok_or("missing required table")?;
    if files.next().is_some() {
        return Err("duplicate table".into());
    }
    let data = read(&dir.join(name), 8 << 20)?;
    if format!("{:x}", Sha256::digest(&data)) != entry.sha256 {
        return Err("CSV hash mismatch".into());
    }
    Ok((entry, data))
}

fn table(dir: &Path, m: &Manifest, name: &str, header: &str) -> Result<Vec<csv::StringRecord>> {
    let (entry, data) = member(dir, m, name)?;
    if entry
        .columns
        .iter()
        .map(String::as_str)
        .ne(header.split(','))
    {
        return Err("unsupported table".into());
    }
    let mut reader = csv::Reader::from_reader(data.as_slice());
    if reader.headers()?.iter().ne(header.split(',')) {
        return Err("unexpected CSV columns".into());
    }
    let rows = reader
        .records()
        .take(50_001)
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|_| "invalid CSV rows")?;
    if rows.len() > 50_000 || entry.rows != rows.len() {
        return Err("invalid row count".into());
    }
    Ok(rows)
}

pub fn load(dir: &Path) -> Result<Bundle> {
    let manifest = read(&dir.join("manifest.json"), 1 << 20)?;
    load_manifest(dir, manifest)
}

fn load_manifest(dir: &Path, manifest: Vec<u8>) -> Result<Bundle> {
    let m: Manifest =
        serde_json::from_slice(&manifest).map_err(|_| "need a versioned Austrian CSV bundle")?;
    if m.schema != "kassiber.report/1"
        || m.report != "austrian_e1kv"
        || m.country != "at"
        || m.fiat_currency != "EUR"
        || m.draft
        || m.preview_notice.is_some()
        || m.source_coverage_notice.is_some()
        || kassiber_release::version::parse_version(&m.kassiber_version).is_none()
    {
        return Err("unsupported report, draft or coverage notice".into());
    }
    let year = m
        .period
        .start
        .strip_suffix("-01-01")
        .ok_or("invalid start date")?
        .parse::<u16>()?;
    if m.period.start != format!("{year}-01-01") || m.period.end != format!("{year}-12-31") {
        return Err("expected one calendar year".into());
    }
    // The remaining tables are bound by digest only. Restrict v1 to this
    // layout so an omitted or unknown member never yields a bundle match.
    let other = [
        "e1kv_sections.csv",
        "income.csv",
        "holdings_by_wallet.csv",
        "movements.csv",
        "assumptions.csv",
        "transactions.csv",
    ];
    if m.files.len() != 3 + other.len() {
        return Err("unsupported bundle layout".into());
    }
    for name in other {
        member(dir, &m, name)?;
    }
    let summary = table(dir, &m, "summary.csv", "section,key,value,unit")?;
    if summary
        .iter()
        .any(|r| matches!(&r[0], "preview" | "source_coverage" | "draft"))
    {
        return Err("incomplete or draft report".into());
    }
    let fact = |section: &str, key: &str| -> Result<&str> {
        let mut rows = summary.iter().filter(|r| &r[0] == section && &r[1] == key);
        let row = rows.next().ok_or("missing summary field")?;
        if rows.next().is_some() || (key == "kz_174" && &row[3] != "EUR") {
            return Err("ambiguous summary field".into());
        }
        Ok(&row[2])
    };
    if fact("issues", "quarantines")? != "0"
        || fact("issues", "kennzahl_mismatches")? != "0"
        || fact("scope", "tax_year")? != year.to_string()
        || fact("scope", "fiat_currency")? != "EUR"
    {
        return Err("unresolved issues or inconsistent scope".into());
    }
    let total_cents = cents(fact("summary", "kz_174")?)?;
    let fields = table(
        dir,
        &m,
        "e1kv_kennzahlen.csv",
        "kennzahl,field,form,amount_eur",
    )?;
    let mut kz = fields.iter().filter(|r| &r[0] == "174");
    let field = kz.next().ok_or("missing KZ 174")?;
    if kz.next().is_some() || &field[2] != "E 1kv" || cents(&field[3])? != total_cents {
        return Err("KZ 174 summary mismatch".into());
    }
    let columns = concat!(
        "section,date,wallet,asset,quantity,quantity_msat,regime,",
        "holding_days,cost_basis,proceeds,gain,kennzahl"
    );
    let rows = table(dir, &m, "disposals.csv", columns)?;
    let mut gains = [0; ROWS];
    let mut count = 0;
    for row in rows.iter().filter(|r| &r[11] == "174") {
        if !row[1].starts_with(&format!("{year}-")) {
            return Err("inconsistent sale year".into());
        }
        *gains.get_mut(count).ok_or("over eight KZ 174 rows")? = cents(&row[10])?;
        count += 1;
    }
    if count == 0 || gains.iter().try_fold(0u64, |sum, n| sum.checked_add(*n)) != Some(total_cents)
    {
        return Err("KZ 174 disposal gains do not reconcile".into());
    }
    Ok(Bundle {
        claim: Claim {
            year,
            total_cents,
            version: m.kassiber_version,
            revision: m.kassiber_commit,
        },
        manifest,
        gains,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_export_and_refusals() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/austrian");
        let b = load(&dir).unwrap();
        assert_eq!(b.claim.total_cents, 110);
        assert_eq!(b.gains, [110, 0, 0, 0, 0, 0, 0, 0]);
        let original: serde_json::Value = serde_json::from_slice(&b.manifest).unwrap();
        for (field, value) in [
            ("draft", serde_json::json!(true)),
            ("preview_notice", serde_json::json!("unreviewed")),
            ("source_coverage_notice", serde_json::json!("incomplete")),
            ("country", serde_json::json!("de")),
        ] {
            let mut changed = original.clone();
            changed[field] = value;
            assert!(load_manifest(&dir, serde_json::to_vec(&changed).unwrap()).is_err());
        }
        for i in 0..9 {
            let mut changed = original.clone();
            changed["files"][i]["sha256"] = serde_json::json!("wrong");
            assert!(load_manifest(&dir, serde_json::to_vec(&changed).unwrap()).is_err());
        }
    }

    #[test]
    fn exact_euro_cents() {
        for (text, val) in [("1", 100), ("0.1", 10), ("1.02", 102), ("0.00", 0)] {
            assert_eq!(super::cents(text).unwrap(), val);
        }
        for text in ["1.001", "1e2", "-1.10", "1.", "1,12", "184467440737095517"] {
            assert!(super::cents(text).is_err());
        }
    }
}
