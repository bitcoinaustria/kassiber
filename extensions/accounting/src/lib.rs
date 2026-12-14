//! An optional, independent double-entry ledger. No wallet, tax or book access.
use kassiber_commerce::*;
use kassiber_extension_sdk::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

extension!("../extension.json", handle);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manual {
    id: String,
    date: String,
    currency: String,
    lines: Vec<Line>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Line {
    account: String,
    debit: Option<String>,
    credit: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reverse {
    id: String,
    date: String,
}

#[derive(Clone)]
struct Entry {
    id: String,
    date: String,
    currency: String,
    // Debit positive, credit negative. Each entry has one denomination.
    postings: Vec<(String, i128)>,
    receipt_msat: Option<u64>,
}

impl Entry {
    fn reverse(&self, id: String, date: String) -> Check<Self> {
        require(date >= self.date)?;
        Ok(Self {
            id,
            date,
            currency: self.currency.clone(),
            postings: self.postings.iter().map(|(a, n)| (a.clone(), -n)).collect(),
            receipt_msat: None,
        })
    }
}

#[derive(Default)]
struct Ledger {
    entries: Vec<Entry>,
    ids: BTreeMap<String, usize>,
    imports: BTreeMap<String, Sale>,
}

fn class(account: &str) -> Check<&str> {
    let (category, name) = account.split_once('.').ok_or(Failure::InvalidInput)?;
    key(name)?;
    require(matches!(
        category,
        "asset" | "liability" | "equity" | "income" | "expense"
    ))?;
    Ok(category)
}

impl Ledger {
    fn post(&mut self, entry: Entry) -> Check<()> {
        date(&entry.date)?;
        scale(&entry.currency)?;
        require(!self.ids.contains_key(&entry.id) && (2..=128).contains(&entry.postings.len()))?;
        let mut accounts = BTreeSet::new();
        let mut sum = 0_i128;
        for (account, value) in &entry.postings {
            class(account)?;
            require(*value != 0 && accounts.insert(account))?;
            sum = sum.checked_add(*value).ok_or(Failure::Overflow)?;
        }
        require(sum == 0)?;
        self.ids.insert(entry.id.clone(), self.entries.len());
        self.entries.push(entry);
        Ok(())
    }

    fn book_sale(&mut self, sale: Sale) -> Check<()> {
        sale.validate()?;
        let previous = self.imports.get(&sale.key);
        let count = if let Some(old) = previous {
            // A later snapshot may only append receipts or void the open sale.
            require(
                old.voided.is_none() && old != &sale && sale.receipts.starts_with(&old.receipts),
            )?;
            let mut original = sale.clone();
            original.receipts.truncate(old.receipts.len());
            original.voided = None;
            require(original == *old)?;
            old.receipts.len()
        } else {
            0
        };
        let issue_id = format!("invoice/{}", sale.key);
        if previous.is_none() {
            let mut postings = vec![
                ("asset.receivable".into(), i128::from(sale.gross()?)),
                ("income.sales".into(), -i128::from(sale.net_units)),
            ];
            if sale.vat_units > 0 {
                postings.push(("liability.vat".into(), -i128::from(sale.vat_units)))
            }
            self.post(Entry {
                id: issue_id.clone(),
                date: sale.issued.clone(),
                currency: sale.currency.clone(),
                postings,
                receipt_msat: None,
            })?;
        }
        for (i, payment) in sale.receipts.iter().enumerate().skip(count) {
            let value = i128::from(sale.value(payment.msat)?);
            self.post(Entry {
                id: format!("receipt/{}/{}", sale.key, i + 1),
                date: payment.date.clone(),
                currency: sale.currency.clone(),
                postings: vec![
                    ("asset.bitcoin".into(), value),
                    ("asset.receivable".into(), -value),
                ],
                receipt_msat: Some(payment.msat),
            })?;
        }
        if let Some(day) = &sale.voided {
            let issue = &self.entries[self.ids[&issue_id]];
            self.post(issue.reverse(format!("void/{}", sale.key), day.clone())?)?;
        }
        self.imports.insert(sale.key.clone(), sale);
        Ok(())
    }
    fn apply(&mut self, event: &Event) -> Check<()> {
        match event.action.as_str() {
            "import" => self.book_sale(event.json()?),
            "post" => {
                let manual: Manual = event.json()?;
                key(&manual.id)?;
                let mut postings = vec![];
                for line in manual.lines {
                    let n = match (line.debit, line.credit) {
                        (Some(n), None) => i128::from(amount(&n, &manual.currency)?),
                        (None, Some(n)) => -i128::from(amount(&n, &manual.currency)?),
                        _ => return Err(Failure::InvalidInput),
                    };
                    postings.push((line.account, n));
                }
                self.post(Entry {
                    id: format!("manual/{}", manual.id),
                    date: manual.date,
                    currency: manual.currency,
                    postings,
                    receipt_msat: None,
                })
            }
            "reverse" => {
                let request: Reverse = event.json()?;
                key(&request.id)?;
                let index = self
                    .ids
                    .get(&format!("manual/{}", request.id))
                    .ok_or(Failure::InvalidInput)?;
                self.post(
                    self.entries[*index]
                        .reverse(format!("reverse/{}", request.id), request.date)?,
                )
            }
            _ => Err(Failure::Unsupported),
        }
    }
}

fn journal(entries: &[Entry]) -> Check<Table> {
    let mut rows = table(
        "Journal",
        &[
            "Entry",
            "Date",
            "Currency",
            "Account",
            "Debit",
            "Credit",
            "Received msat",
        ],
    );
    for entry in entries {
        let c = &entry.currency;
        for (account, n) in &entry.postings {
            rows.rows.push(vec![
                entry.id.clone(),
                entry.date.clone(),
                c.clone(),
                account.clone(),
                display((*n).max(0), c)?,
                display((-n).max(0), c)?,
                entry
                    .receipt_msat
                    .filter(|_| account == "asset.bitcoin")
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
            ]);
        }
    }
    Ok(rows)
}

fn statements(entries: &[Entry]) -> Check<Vec<Table>> {
    let mut balances = BTreeMap::new();
    for entry in entries {
        for (account, n) in &entry.postings {
            // Each posting fits u64, and the bounded history fits far below
            // the number of such postings needed to overflow i128.
            *balances.entry((&entry.currency, account)).or_insert(0_i128) += n;
        }
    }
    let mut trial = table("Trial balance", &["Currency", "Account", "Debit", "Credit"]);
    let mut income = table(
        "Income statement",
        &["Currency", "Income", "Expenses", "Net income"],
    );
    let mut sheet = table(
        "Balance sheet",
        &[
            "Currency",
            "Assets",
            "Liabilities",
            "Equity before result",
            "Current result",
            "Total equity",
        ],
    );
    let mut totals = BTreeMap::<_, BTreeMap<_, i128>>::new();
    for ((currency, account), n) in balances {
        trial.rows.push(vec![
            currency.clone(),
            account.clone(),
            display(n.max(0), currency)?,
            display((-n).max(0), currency)?,
        ]);
        *totals
            .entry(currency)
            .or_default()
            .entry(class(account)?)
            .or_default() += n;
    }
    for (currency, groups) in totals {
        let sum = |category: &str| groups.get(category).copied().unwrap_or_default();
        let fmt = |n| display(n, currency);
        let revenue = -sum("income");
        let costs = sum("expense");
        let result = revenue - costs;
        let equity = -sum("equity");
        require(sum("asset") == -sum("liability") + equity + result)?;
        income.rows.push(vec![
            currency.clone(),
            fmt(revenue)?,
            fmt(costs)?,
            fmt(result)?,
        ]);
        sheet.rows.push(vec![
            currency.clone(),
            fmt(sum("asset"))?,
            fmt(-sum("liability"))?,
            fmt(equity)?,
            fmt(result)?,
            fmt(equity + result)?,
        ]);
    }
    Ok(vec![trial, income, sheet])
}

pub fn handle(request: Request) -> Reply {
    let Input::Journal(history) = request.input else {
        return Err(Failure::Unsupported);
    };
    let mut ledger = history.replay(Ledger::apply)?;
    let tables = match request.action.as_str() {
        "journal" | "statements" => {
            if history.command.is_some() {
                let cutoff: Cutoff = history.command(&request.action)?.json()?;
                date(&cutoff.as_of)?;
                ledger.entries.retain(|entry| entry.date <= cutoff.as_of);
            }
            if request.action == "journal" {
                vec![journal(&ledger.entries)?]
            } else {
                statements(&ledger.entries)?
            }
        }
        name => {
            let start = ledger.entries.len();
            ledger.apply(&history.command(name)?)?;
            vec![journal(&ledger.entries[start..])?]
        }
    };
    Ok(Response {
        tables,
        ..Response::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    fn event(name: &str, value: Value) -> Event {
        Event::new(name, &serde_json::to_vec(&value).unwrap())
    }
    fn sale() -> Value {
        json!({"schema":"kassiber.sale.v1","key":"anon","issued":"2026-12-01",
            "net_units":"100000","vat_units":"20000","currency":"EUR","due_msat":"1200000000",
            "receipts":[],"voided":null})
    }
    fn manual() -> Value {
        serde_json::from_str(include_str!("../expense.json")).unwrap()
    }

    #[test]
    fn incremental_handoff_books_only_deltas_and_blocks_conflicts() {
        let mut ledger = Ledger::default();
        let mut data = sale();
        ledger.apply(&event("import", data.clone())).unwrap();
        assert_eq!(ledger.entries.len(), 1);
        let issue = data.clone();
        data["receipts"] = json!([{"date":"2026-12-02","msat":"300000000"}]);
        ledger.apply(&event("import", data.clone())).unwrap();
        assert_eq!(ledger.entries.len(), 2);
        let trial = statements(&ledger.entries).unwrap();
        assert_eq!(
            trial[0].rows[1],
            ["EUR", "asset.receivable", "900.00", "0.00"]
        );
        assert!(ledger.apply(&event("import", issue)).is_err());
        assert!(ledger.apply(&event("import", data.clone())).is_err());
        for (path, bad) in [
            ("/vat_units", json!("19999")),
            ("/receipts/0/msat", json!("100000000")),
            ("/receipts/0/date", json!("2026-12-03")),
        ] {
            let mut changed = data.clone();
            *changed.pointer_mut(path).unwrap() = bad;
            assert!(ledger.apply(&event("import", changed)).is_err());
        }
        data["receipts"]
            .as_array_mut()
            .unwrap()
            .push(json!({"date":"2026-12-04","msat":"900000000"}));
        ledger.apply(&event("import", data)).unwrap();
        assert_eq!(ledger.entries.len(), 3);
        assert_eq!(
            statements(&ledger.entries).unwrap()[2].rows[0],
            ["EUR", "1200.00", "200.00", "0.00", "1000.00", "1000.00"]
        );
    }

    #[test]
    fn imported_data_is_untrusted_and_void_reverses_the_issue() {
        for (field, bad) in [
            ("schema", json!("other")),
            ("net_units", json!("002")),
            ("net_units", json!(100)),
            ("currency", json!("BTC")),
            ("customer", json!("secret")),
            ("voided", json!("2026-11-30")),
            (
                "receipts",
                json!([{"date":"2026-12-11","msat":"1200000001"}]),
            ),
        ] {
            let mut data = sale();
            data[field] = bad;
            assert!(
                Ledger::default().apply(&event("import", data)).is_err(),
                "{field}"
            );
        }
        let mut ledger = Ledger::default();
        let mut data = sale();
        ledger.apply(&event("import", data.clone())).unwrap();
        data["voided"] = json!("2026-12-02");
        ledger.apply(&event("import", data)).unwrap();
        assert_eq!(ledger.entries.len(), 2);
        assert!(statements(&ledger.entries).unwrap()[0]
            .rows
            .iter()
            .all(|r| r[2] == "0.00" && r[3] == "0.00"));
    }

    #[test]
    fn journal_refuses_unbalanced_or_ambiguous_entries() {
        for lines in [
            json!([{"account":"asset.cash","debit":"1"},{"account":"income.sales","credit":"2"}]),
            json!([{"account":"asset.cash","debit":"1","credit":"1"},{"account":"income.sales","credit":"1"}]),
            json!([{"account":"asset.cash","debit":"1"},{"account":"asset.cash","credit":"1"}]),
            json!([{"account":"asset.cash","debit":"0.001"},{"account":"income.sales","credit":"0.001"}]),
            json!([{"account":"other.cash","debit":"1"},{"account":"income.sales","credit":"1"}]),
        ] {
            let mut data = manual();
            data["lines"] = lines;
            assert!(Ledger::default().apply(&event("post", data)).is_err());
        }
    }

    #[test]
    fn report_cutoff_ignores_later_reversal() {
        let history = vec![
            event("post", manual()),
            Event::new("reverse", include_bytes!("../reverse.json")),
        ];
        let response = handle(Request {
            api: API,
            action: "statements".into(),
            input: Input::Journal(Journal {
                history,
                command: Some(event("statements", json!({"as_of":"2026-12-05"})).data),
            }),
        })
        .unwrap();
        assert_eq!(
            response.tables[1].rows[0],
            ["EUR", "0.00", "25.00", "-25.00"]
        );
    }

    #[test]
    fn currencies_stay_separate_and_reversal_is_once_only() {
        let mut ledger = Ledger::default();
        let mut other = manual();
        other["currency"] = json!("BTC");
        other["id"] = json!("btc");
        ledger.apply(&event("post", other)).unwrap();
        ledger.apply(&event("post", manual())).unwrap();
        assert!(ledger.apply(&event("post", manual())).is_err());
        let cancel = Event::new("reverse", include_bytes!("../reverse.json"));
        ledger.apply(&cancel).unwrap();
        assert!(ledger.apply(&cancel).is_err());
        let reports = statements(&ledger.entries).unwrap();
        assert_eq!(
            reports[1].rows[0],
            ["BTC", "0.00000000000", "25.00000000000", "-25.00000000000"]
        );
        assert_eq!(reports[1].rows[1], ["EUR", "0.00", "0.00", "0.00"]);
    }
}
