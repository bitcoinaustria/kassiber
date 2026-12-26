//! The matching as the desktop, the CLI and the book exchange it. Every part
//! is optional; what is absent is suggested.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NoType {
    Sign,
    Is(&'static str),
}

/// How to read a file's table (docs/reference/daemon.md, `ui.wallets.table_match`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub(super) sheet: Option<usize>,
    /// 0 for a table without a header row.
    pub(super) header_row: Option<usize>,
    pub(super) columns: Vec<(usize, Field, Option<String>)>,
    /// Row labels by their normalized text: a ledger Type, or `None` to skip.
    /// A status is answered here as well, by [`FINAL`] or `None`.
    pub(super) kinds: BTreeMap<String, (String, Option<&'static str>)>,
    pub(super) date_order: Option<Order>,
    pub(super) decimal: Option<char>,
    pub(super) timezone: Option<String>,
    pub(super) no_type: Option<NoType>,
    pub(super) amount_includes_fee: Option<bool>,
}

/// The answer that a status means the row happened.
pub(super) const FINAL: &str = "final";
/// The ledger Types a label can be given.
pub(super) const TYPES: [(&str, bool); 18] = [
    ("Buy", true),
    ("Sell", false),
    ("Deposit", true),
    ("Withdrawal", false),
    ("Spend", false),
    ("Income", true),
    ("Salary", true),
    ("Mining", true),
    ("Staking", true),
    ("Interest", true),
    ("Lending interest", true),
    ("Airdrop", true),
    ("Fork", true),
    ("Gift received", true),
    ("Gift sent", false),
    ("Donation", false),
    ("Lost", false),
    ("Stolen", false),
];
pub(super) fn ledger_type(text: &str) -> Option<&'static str> {
    TYPES
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(text.trim()))
        .map(|(name, _)| *name)
}
/// Whether a Type brings coins in.
pub(super) fn incoming(kind: &str) -> bool {
    TYPES
        .iter()
        .any(|(name, inbound)| *name == kind && *inbound)
}

fn invalid(what: &str) -> AppError {
    refuse(
        format!("Invalid plan: {what}"),
        "Send back the plan of the last answer with your change in it.",
    )
}

impl Plan {
    pub fn from_python(value: &Py) -> Result<Self, AppError> {
        let raw = kassiber_pyjson::dumps(value, &Default::default())
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .ok_or_else(|| invalid("not readable"))?;
        Self::parse(&raw)
    }

    pub fn parse(raw: &Json) -> Result<Self, AppError> {
        let object = raw.as_object().ok_or_else(|| invalid("not an object"))?;
        let mut plan = Self::default();
        for (key, value) in object.iter().filter(|(_, v)| !v.is_null()) {
            let number = |low: u64| {
                value
                    .as_u64()
                    .filter(|n| (low..=1_048_576).contains(n))
                    .map(|n| n as usize)
                    .ok_or_else(|| invalid(key))
            };
            let text = || value.as_str().ok_or_else(|| invalid(key));
            match key.as_str() {
                "sheet" => plan.sheet = Some(number(1)?),
                "header_row" => plan.header_row = Some(number(0)?),
                "columns" => {
                    for column in value.as_array().ok_or_else(|| invalid(key))? {
                        plan.column(column)?;
                    }
                }
                "kinds" => {
                    for (label, kind) in value.as_object().ok_or_else(|| invalid(key))? {
                        let kind =
                            match kind.as_str().ok_or_else(|| invalid(key))? {
                                "skip" => None,
                                FINAL => Some(FINAL),
                                kind => Some(ledger_type(kind).ok_or_else(|| {
                                    invalid("kinds needs a ledger Type or \"skip\"")
                                })?),
                            };
                        plan.kinds.insert(ledger::key(label), (label.clone(), kind));
                    }
                }
                "date_order" => {
                    plan.date_order = Some(Order::parse(text()?).ok_or_else(|| invalid(key))?)
                }
                "decimal" => {
                    plan.decimal = Some(match text()? {
                        "," => ',',
                        "." => '.',
                        _ => return Err(invalid(key)),
                    })
                }
                "timezone" => plan.timezone = Some(text()?.to_owned()),
                "no_type" => {
                    plan.no_type = Some(match text()? {
                        "sign" => NoType::Sign,
                        kind => NoType::Is(
                            ledger_type(kind)
                                .filter(|kind| {
                                    ["Buy", "Sell", "Deposit", "Withdrawal"].contains(kind)
                                })
                                .ok_or_else(|| invalid(key))?,
                        ),
                    })
                }
                "amount_includes_fee" => {
                    plan.amount_includes_fee = Some(value.as_bool().ok_or_else(|| invalid(key))?)
                }
                _ => return Err(invalid(&format!("unknown part '{key}'"))),
            }
        }
        Ok(plan)
    }

    fn column(&mut self, column: &Json) -> Result<(), AppError> {
        let index = column["index"]
            .as_u64()
            .filter(|n| *n < read::MAX_COLUMNS as u64)
            .ok_or_else(|| invalid("columns.index"))? as usize;
        let field = column["field"]
            .as_str()
            .and_then(Field::parse)
            .ok_or_else(|| invalid("columns.field"))?;
        let unit = match &column["unit"] {
            Json::Null => None,
            Json::String(unit) => Some(
                values::declared(unit)
                    .filter(|unit| {
                        ((values::bitcoin(unit) || assets::accepts_crypto_ticker(unit))
                            && !field.money())
                            || (values::fiat(unit) && !field.coins())
                    })
                    .ok_or_else(|| invalid("columns.unit"))?,
            ),
            _ => return Err(invalid("columns.unit")),
        };
        // The latest choice wins: a column has one field, a field one column.
        for (at, taken, _) in &mut self.columns {
            if *taken == field && *at != index {
                *taken = Field::Ignore;
            }
        }
        self.columns.retain(|(at, ..)| *at != index);
        self.columns.push((index, field, unit));
        Ok(())
    }

    pub(in crate::file_import) fn to_json(&self) -> Json {
        let mut out = json!({});
        if let Some(sheet) = self.sheet {
            out["sheet"] = json!(sheet);
        }
        if let Some(row) = self.header_row {
            out["header_row"] = json!(row);
        }
        out["columns"] = self
            .columns
            .iter()
            .map(|(index, field, unit)| {
                let mut column = json!({"index": index, "field": field.as_str()});
                if let Some(unit) = unit {
                    column["unit"] = json!(unit);
                }
                column
            })
            .collect();
        if !self.kinds.is_empty() {
            out["kinds"] = Json::Object(
                self.kinds
                    .values()
                    .map(|(label, kind)| (label.clone(), json!(kind.unwrap_or("skip"))))
                    .collect(),
            );
        }
        if let Some(order) = self.date_order {
            out["date_order"] = json!(order.as_str());
        }
        if let Some(decimal) = self.decimal {
            out["decimal"] = json!(decimal.to_string());
        }
        if let Some(zone) = &self.timezone {
            out["timezone"] = json!(zone);
        }
        if let Some(no_type) = self.no_type {
            out["no_type"] = json!(match no_type {
                NoType::Sign => "sign",
                NoType::Is(kind) => kind,
            });
        }
        if let Some(included) = self.amount_includes_fee {
            out["amount_includes_fee"] = json!(included);
        }
        out
    }

    /// States whether amounts have the fee in them, where the plan does not.
    pub fn state_fee(&mut self, included: Option<bool>) {
        self.amount_includes_fee = self.amount_includes_fee.or(included);
    }

    /// `self`, with what it leaves open taken from `earlier`.
    pub(super) fn over(&self, earlier: Option<&Plan>) -> Plan {
        let mut plan = self.clone();
        let Some(earlier) = earlier else {
            return plan;
        };
        for (label, kind) in &earlier.kinds {
            plan.kinds.entry(label.clone()).or_insert(kind.clone());
        }
        plan.date_order = plan.date_order.or(earlier.date_order);
        plan.decimal = plan.decimal.or(earlier.decimal);
        plan.timezone = plan.timezone.or(earlier.timezone.clone());
        plan.no_type = plan.no_type.or(earlier.no_type);
        plan.amount_includes_fee = plan.amount_includes_fee.or(earlier.amount_includes_fee);
        plan
    }
}
