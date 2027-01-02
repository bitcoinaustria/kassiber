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
    pub(super) kinds: BTreeMap<String, (String, Option<&'static str>)>,
    /// A status can have the same text as a type, including the empty string.
    pub(super) statuses: BTreeMap<String, (String, bool)>,
    pub(super) date_order: Option<Order>,
    pub(super) decimal: Option<char>,
    pub(in crate::file_import) timezone: Option<String>,
    pub(super) no_type: Option<NoType>,
    pub(super) amount_includes_fee: Option<bool>,
    // Numeric corrections apply to one exact export only, never its successors.
    pub(in crate::file_import) repair: Option<String>,
    pub(in crate::file_import) edits: BTreeMap<(usize, usize), String>,
    pub(super) digest: Option<String>,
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
                "repair" => {
                    let hash = text()?;
                    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err(invalid(key));
                    }
                    plan.repair = Some(hash.into());
                }
                "corrections" => {
                    let edits = value["cells"]
                        .as_array()
                        .filter(|v| !v.is_empty() && v.len() <= 256)
                        .ok_or_else(|| invalid(key))?;
                    let digest = value["digest"]
                        .as_str()
                        .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
                        .ok_or_else(|| invalid(key))?;
                    plan.digest = Some(digest.into());
                    for item in edits {
                        let row = item["row"]
                            .as_u64()
                            .filter(|r| (1..=1_048_576).contains(r))
                            .ok_or_else(|| invalid(key))?
                            as usize;
                        let col = item["column"]
                            .as_u64()
                            .filter(|c| *c < read::MAX_COLUMNS as u64)
                            .ok_or_else(|| invalid(key))?
                            as usize;
                        let replacement = item["value"].as_str().ok_or_else(|| invalid(key))?;
                        let unsigned = replacement.strip_prefix('-').unwrap_or(replacement);
                        let mut parts = unsigned.split(['.', ',']);
                        let digits =
                            |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
                        if replacement.len() > 60
                            || !digits(parts.next().unwrap_or_default())
                            || !parts.next().is_none_or(digits)
                            || parts.next().is_some()
                            || plan.edits.insert((row, col), replacement.into()).is_some()
                        {
                            return Err(invalid(key));
                        }
                    }
                }
                "sheet" => plan.sheet = Some(number(1)?),
                "header_row" => plan.header_row = Some(number(0)?),
                "columns" => {
                    for column in value.as_array().ok_or_else(|| invalid(key))? {
                        plan.column(column)?;
                    }
                }
                "kinds" | "statuses" => {
                    for (label, kind) in value.as_object().ok_or_else(|| invalid(key))? {
                        let answer = kind.as_str().ok_or_else(|| invalid(key))?;
                        if ecash::without_tokens(label).is_some() {
                            return Err(invalid("A mapping label contains an ecash token"));
                        }
                        let normalized = ledger::key(label);
                        // Older plans put final in kinds. A skip in kinds alone
                        // cannot establish that an unknown status was reviewed.
                        if key == "statuses" || answer == FINAL {
                            let keep = match answer {
                                FINAL => true,
                                "skip" => false,
                                _ => return Err(invalid("statuses needs final or skip")),
                            };
                            if plan
                                .statuses
                                .insert(normalized, (label.clone(), keep))
                                .is_some_and(|(_, prior)| prior != keep)
                            {
                                return Err(invalid("conflicting status answers"));
                            }
                        } else {
                            let kind = match answer {
                                "skip" => None,
                                kind => Some(ledger_type(kind).ok_or_else(|| {
                                    invalid("kinds needs a ledger Type or \"skip\"")
                                })?),
                            };
                            plan.kinds.insert(normalized, (label.clone(), kind));
                        }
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
        if plan.repair.is_some()
            && object
                .keys()
                .any(|k| !matches!(k.as_str(), "repair" | "corrections" | "timezone"))
        {
            return Err(invalid("provider repair cannot remap columns"));
        }
        Ok(plan)
    }

    pub(in crate::file_import) fn check_digest(&self, digest: &str) -> Result<(), AppError> {
        if self.digest.iter().chain(&self.repair).any(|d| d != digest) {
            return Err(invalid("corrections require the same file"));
        }
        Ok(())
    }

    pub(super) fn validate_edits(&self, table: &read::Table) -> Result<(), AppError> {
        for &(row, col) in self.edits.keys() {
            if self.sheet != table.sheet
                || self.header_row != Some(table.header_row)
                || !self
                    .columns
                    .iter()
                    .any(|(i, f, _)| *i == col && (f.coins() || f.money() || *f == Field::Fee))
                || table
                    .rows
                    .binary_search_by_key(&row, |r| r.0)
                    .ok()
                    .is_none_or(|i| col >= table.rows[i].1.len())
            {
                return Err(invalid("corrections need a numeric column and a data row"));
            }
        }
        Ok(())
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
                            || (values::fiat(unit) && field != Field::Amount)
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
        if let Some(hash) = &self.repair {
            out["repair"] = json!(hash);
        }
        if !self.edits.is_empty() {
            let cells: Vec<_> = self
                .edits
                .iter()
                .map(|(&(row, column), value)| json!({"row":row,"column":column,"value":value}))
                .collect();
            out["corrections"] = json!({"digest":self.digest,"cells":cells});
        }
        if let Some(zone) = &self.timezone {
            out["timezone"] = json!(zone);
        }
        if self.repair.is_some() {
            return out;
        }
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
        if !self.statuses.is_empty() {
            out["statuses"] = Json::Object(
                self.statuses
                    .values()
                    .map(|(label, keep)| (label.clone(), json!(if *keep { FINAL } else { "skip" })))
                    .collect(),
            );
        }
        if let Some(order) = self.date_order {
            out["date_order"] = json!(order.as_str());
        }
        if let Some(decimal) = self.decimal {
            out["decimal"] = json!(decimal.to_string());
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
        for (label, status) in &earlier.statuses {
            plan.statuses.entry(label.clone()).or_insert(status.clone());
        }
        plan.date_order = plan.date_order.or(earlier.date_order);
        plan.decimal = plan.decimal.or(earlier.decimal);
        plan.timezone = plan.timezone.or(earlier.timezone.clone());
        plan.no_type = plan.no_type.or(earlier.no_type);
        plan.amount_includes_fee = plan.amount_includes_fee.or(earlier.amount_includes_fee);
        plan
    }
}
