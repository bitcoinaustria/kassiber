//! Kraken Spot Ledgers. The export's txid is a ledger id, never a chain
//! transaction. Only the ledger fields enter the shared mapper. In particular
//! amountusd, feeusd and balanceusd are estimates, not execution prices.
use super::*;

pub(super) fn load(source: ExportSource<'_>, mapper: &mut Mapper) -> Result<(), AppError> {
    let mut ids = BTreeSet::new();
    let mut rows = Vec::new();
    let mut groups = BTreeMap::<String, (usize, usize)>::new();
    let input = csv::rows(&source.text()?)?;
    crate::file_import::settlement::check(&input, &[])?;
    for (index, row) in input.into_iter().enumerate() {
        let invalid = || refused(format!("Invalid Kraken ledger row {}", index + 1), MAPPED);
        let cell = |key: &str| row.data[key].as_str().unwrap_or("").trim();
        if row.rest.is_some() || row.headers.iter().any(|key| !row.data[key].is_string()) {
            return Err(invalid());
        }
        // An unfamiliar fee column may specify a different asset. Only the
        // known layout without a unit implies the ledger asset.
        if index == 0
            && row.headers.iter().any(|key| {
                key.trim().to_ascii_lowercase().contains("fee")
                    && !matches!(key.as_str(), "fee" | "feeusd" | "feecurrency")
            })
        {
            return Err(invalid());
        }
        let id = cell("txid");
        let reference = cell("refid");
        let kind = cell("type");
        let asset = cell("asset");
        let class = cell("aclass");
        if id.is_empty()
            || !ids.insert(id.to_owned())
            || asset.is_empty()
            || class.is_empty()
            || kind.is_empty()
            || !row.data["refid"].is_string()
            || !row.data["balance"].is_string()
        {
            return Err(invalid());
        }
        let invalid_field = |key: &str| {
            refused(
                format!(
                    "Invalid Kraken ledger row {}: invalid {key} value",
                    index + 1
                ),
                MAPPED,
            )
        };
        let numeric = |key| {
            let value = cell(key);
            if value.is_empty()
                || !value
                    .bytes()
                    .all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'-' | b'+'))
            {
                return Err(invalid_field(key));
            }
            PriceNumber::parse(value).map_err(|_| invalid_field(key))
        };
        let amount = numeric("amount")?;
        let fee = numeric("fee")?;
        let unit = cell("feecurrency");
        if !is_zero(&fee)?
            && ((!unit.is_empty() && unit != asset)
                || (unit.is_empty() && row.data.get("feecurrency").is_some()))
        {
            return Err(invalid());
        }
        let (date, clock) = cell("time")
            .split_once(' ')
            .ok_or_else(|| invalid_field("time"))?;
        let time = contract::wall_time("UTC", date, clock).map_err(|_| invalid_field("time"))?;
        let entry = dict([
            ("refid", s(reference)),
            ("type", s(kind)),
            ("time", Py::from(time / 1000)),
            ("subtype", s(cell("subtype"))),
            ("aclass", s(class)),
            ("asset", s(asset)),
            ("amount", s(cell("amount"))),
            ("fee", s(cell("fee"))),
            ("balance", s(cell("balance"))),
            ("wallet", s(cell("wallet"))),
            ("subclass", s(cell("subclass"))),
            ("feecurrency", s(unit)),
        ]);
        let (code, category) = head(&entry);
        if matches!(category, Class::Bitcoin | Class::Crypto) {
            for (name, value) in [("amount", &amount), ("fee", &fee)] {
                let PriceNumber::Finite(value) = value else {
                    return Err(invalid());
                };
                assets::exact_units(&code, name, value)?;
            }
        }
        if kind != kind.to_ascii_lowercase() {
            return Err(invalid());
        }
        if matches!(kind, "trade" | "spend" | "receive") {
            if reference.is_empty() || !at_least_zero(&fee)? {
                return Err(invalid());
            }
            let pair = groups.entry(reference.to_owned()).or_default();
            if !is_zero(&amount)? {
                if at_least_zero(&amount)? {
                    if kind == "spend" {
                        return Err(invalid());
                    }
                    pair.0 += 1;
                } else {
                    if kind == "receive" {
                        return Err(invalid());
                    }
                    pair.1 += 1;
                }
            } else if is_zero(&fee)? || category == Class::Fiat {
                return Err(invalid());
            }
        }
        rows.push((id.into(), entry));
    }
    if groups.values().any(|pair| *pair != (1, 1)) {
        return Err(refused(
            "Incomplete Kraken trade".into(),
            "Export all currencies for the same period, including the fiat side of each trade.",
        ));
    }
    map_ledger(&rows, None, &Funding::default(), mapper)
}
