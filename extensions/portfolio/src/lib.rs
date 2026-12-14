//! This example depends only on the public SDK and CSV/serde.
use kassiber_extension_sdk::*;
use std::collections::BTreeMap;

extension!("../extension.json", handle);

pub fn handle(request: Request) -> Reply {
    match (request.action.as_str(), request.input) {
        ("statement" | "transfers", file @ Input::File(_)) => statement(&file.bytes()?),
        ("activity", Input::Wallet(rows)) => {
            let mut counts = BTreeMap::new();
            for row in rows {
                let (Some(asset), Some(direction), Some(excluded)) =
                    (row.asset, row.direction, row.excluded)
                else {
                    return Err(Failure::InvalidInput);
                };
                if row.occurred_at.is_some() || row.amount_msat.is_some() || row.fee_msat.is_some()
                {
                    return Err(Failure::InvalidInput);
                }
                *counts.entry((asset, direction, excluded)).or_insert(0_u32) += 1;
            }
            Ok(Response {
                tables: vec![Table {
                    title: "Wallet activity".into(),
                    columns: ["Asset", "Direction", "Excluded", "Count"]
                        .map(String::from)
                        .into(),
                    rows: counts
                        .into_iter()
                        .map(|((asset, direction, excluded), count)| {
                            vec![asset, direction, excluded.to_string(), count.to_string()]
                        })
                        .collect(),
                }],
                ..Response::default()
            })
        }
        ("template", Input::None) => Ok(Response::artifact(include_bytes!("../statement.csv"))),
        _ => Err(Failure::Unsupported),
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    id: String,
    account: String,
    occurred_at: String,
    event: String,
    key: String,
    symbol: String,
    class: AssetClass,
    decimals: u8,
    quantity: String,
    currency: Option<String>,
    price: Option<String>,
    as_of: Option<String>,
}

fn statement(bytes: &[u8]) -> Reply {
    let mut assets = BTreeMap::new();
    let mut movements = Vec::new();
    for row in csv::Reader::from_reader(bytes).deserialize::<Row>() {
        let row = row.map_err(|_| Failure::InvalidInput)?;
        let quote = match (row.currency, row.price, row.as_of) {
            (Some(currency), Some(price), Some(as_of)) => Some(Quote {
                currency,
                price,
                as_of,
            }),
            (None, None, None) => None,
            _ => return Err(Failure::InvalidInput),
        };
        let asset = Asset {
            key: row.key.clone(),
            symbol: row.symbol,
            class: row.class,
            decimals: row.decimals,
            quote,
        };
        let prior = assets.insert(row.key.clone(), asset);
        if prior.is_some_and(|p| p != assets[&row.key]) {
            return Err(Failure::InvalidInput);
        }
        movements.push(Movement {
            id: row.id,
            account: row.account,
            asset: row.key,
            occurred_at: row.occurred_at,
            units: units(&row.quantity, row.decimals)?,
            event: row.event,
        });
    }
    if movements.is_empty() {
        return Err(Failure::InvalidInput);
    }
    Ok(Response {
        assets: assets.into_values().collect(),
        movements,
        ..Response::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn statement_round_trip() {
        let input = include_bytes!("../statement.csv");
        let result = statement(input).unwrap();
        assert_eq!(result.assets.len(), 3);
        assert_eq!(result.movements[0].units, "100000000000000000001");
        assert_eq!(result.movements[2].units, "-250000");
        let changed = String::from_utf8_lossy(input).replacen("200.40", "200.50", 1);
        assert_eq!(
            statement(changed.as_bytes()).unwrap_err(),
            Failure::InvalidInput
        );
    }
}
