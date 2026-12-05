//! Maintainer tool: extend the bundled Kraken BTC history from Kraken's
//! downloadable OHLCVT ZIP archives. Not part of the product binary.
//!
//! ```text
//! cargo run -p kassiber-rates --example update-bundled-kraken -- \
//!     [--dry-run] Kraken_OHLCVT_2026Q2.zip Kraken_OHLCVT_2026Q3.zip
//! ```
//!
//! The four bundled files (`btc_hourly/XBT{EUR,USD}_60.csv` and
//! `btc_daily/XBT{EUR,USD}_1440.csv`) are the base. Each archive, in argument
//! order, overlays its member of the same name, so a later archive wins for a
//! timestamp both carry. Kraken's cells are copied as they are; only
//! surrounding whitespace is dropped. Rows are validated the way `rates sync`
//! accepts them, so a malformed archive fails instead of shipping. The report
//! lists new and changed rows and any missing steps inside the archives'
//! range, so a re-published quarter that rewrites history is visible.
use std::{collections::BTreeMap, path::Path, process::ExitCode};

const FILES: [(&str, i64); 4] = [
    ("btc_hourly/XBTEUR_60.csv", 60),
    ("btc_hourly/XBTUSD_60.csv", 60),
    ("btc_daily/XBTEUR_1440.csv", 1440),
    ("btc_daily/XBTUSD_1440.csv", 1440),
];

type Rows = BTreeMap<i64, String>;

fn parse(text: &str, step: i64, source: &str) -> Result<Rows, String> {
    let mut rows = Rows::new();
    for (number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let at = || format!("{source}:{}", number + 1);
        let cells: Vec<&str> = line.split(',').map(str::trim).collect();
        if cells.len() != 7 {
            return Err(format!("{}: expected 7 columns, got {}", at(), cells.len()));
        }
        let timestamp: i64 = cells[0]
            .parse()
            .map_err(|_| format!("{}: timestamp {:?} is not an integer", at(), cells[0]))?;
        if timestamp.rem_euclid(step) != 0 {
            return Err(format!(
                "{}: timestamp {timestamp} is off the {step}s grid",
                at()
            ));
        }
        for price in &cells[1..5] {
            match kassiber_pydecimal::finite_price(price) {
                Ok(value) if value > kassiber_pydecimal::Decimal::zero() => {}
                _ => {
                    return Err(format!(
                        "{}: price {price:?} is not a positive number",
                        at()
                    ))
                }
            }
        }
        match kassiber_pydecimal::finite_price(cells[5]) {
            Ok(value) if value >= kassiber_pydecimal::Decimal::zero() => {}
            _ => {
                return Err(format!(
                    "{}: volume {:?} is not a number >= 0",
                    at(),
                    cells[5]
                ))
            }
        }
        cells[6]
            .parse::<u64>()
            .map_err(|_| format!("{}: trades {:?} is not a count", at(), cells[6]))?;
        if rows.insert(timestamp, cells.join(",")).is_some() {
            return Err(format!("{}: duplicate timestamp {timestamp}", at()));
        }
    }
    Ok(rows)
}

fn close_time(source_timestamp: i64, step: i64) -> String {
    kassiber_rates::time::epoch(source_timestamp + step)
        .unwrap_or_else(|| format!("@{}", source_timestamp + step))
}

fn run(dry_run: bool, archives: &[String]) -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/kraken");
    for (relative, minutes) in FILES {
        let step = minutes * 60;
        let path = root.join(relative);
        let name = relative.rsplit('/').next().unwrap();
        let original = std::fs::read_to_string(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let base = parse(&original, step, relative)?;
        let mut merged = base.clone();
        let (mut low, mut high) = (i64::MAX, i64::MIN);
        for archive in archives {
            let source = format!("{archive}:{name}");
            let text = kassiber_rates::read_kraken_archive_member(Path::new(archive), name)
                .map_err(|error| format!("{source}: {error}"))?
                .ok_or_else(|| format!("{archive} has no {name} member"))?;
            let rows = parse(&text, step, &source)?;
            if let (Some(first), Some(last)) = (rows.keys().next(), rows.keys().last()) {
                low = low.min(*first);
                high = high.max(*last);
            }
            merged.extend(rows);
        }
        let added = merged.keys().filter(|t| !base.contains_key(t)).count();
        let changed = base.iter().filter(|(t, row)| merged[*t] != **row).count();
        let missing = if low <= high {
            (low..=high)
                .step_by(step as usize)
                .filter(|t| !merged.contains_key(t))
                .count()
        } else {
            0
        };
        let last = *merged.keys().last().ok_or("empty bundle")?;
        println!(
            "{relative}: {} -> {} rows, {added} new, {changed} changed, \
             {missing} missing steps in the archives' range, last close {}",
            base.len(),
            merged.len(),
            close_time(last, step),
        );
        let mut output = String::with_capacity(original.len() + added * 64);
        for row in merged.values() {
            output.push_str(row);
            output.push('\n');
        }
        if !dry_run && output != original {
            let temporary = path.with_extension("csv.tmp");
            std::fs::write(&temporary, &output)
                .and_then(|()| std::fs::rename(&temporary, &path))
                .map_err(|error| format!("{}: {error}", path.display()))?;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut dry_run = false;
    let mut archives = Vec::new();
    for argument in std::env::args().skip(1) {
        match argument.as_str() {
            "--dry-run" => dry_run = true,
            "-h" | "--help" => {
                eprintln!(
                    "usage: update-bundled-kraken [--dry-run] <Kraken_OHLCVT archive.zip>..."
                );
                return ExitCode::SUCCESS;
            }
            _ => archives.push(argument),
        }
    }
    if archives.is_empty() {
        eprintln!("usage: update-bundled-kraken [--dry-run] <Kraken_OHLCVT archive.zip>...");
        return ExitCode::from(2);
    }
    match run(dry_run, &archives) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("update-bundled-kraken: {error}");
            ExitCode::FAILURE
        }
    }
}
