//! Private invoicing. The issuer supplies every term and reviews each receipt.
//! No addresses are derived and there is no wallet or network capability.
use kassiber_commerce::*;
use kassiber_extension_sdk::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

extension!("../extension.json", handle);
use kassiber_commerce::invoice::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Select {
    key: String,
}

#[derive(Default)]
struct Register {
    invoices: BTreeMap<String, (Invoice, Sale)>,
    numbers: BTreeSet<String>,
    references: BTreeSet<String>,
    changed: String,
}

impl Register {
    fn apply(&mut self, event: &Event) -> Check<()> {
        match event.action.as_str() {
            "issue" => {
                let invoice: Invoice = event.json()?;
                let sale = invoice.sale()?;
                require(
                    self.numbers.insert(invoice.number.clone())
                        && !self.invoices.contains_key(&sale.key),
                )?;
                self.changed.clone_from(&sale.key);
                self.invoices.insert(sale.key.clone(), (invoice, sale));
            }
            "receive" => {
                let payment: Payment = event.json()?;
                key(&payment.reference)?;
                require(payment.reviewed && self.references.insert(payment.reference))?;
                let (_, sale) = self
                    .invoices
                    .get_mut(&payment.key)
                    .ok_or(Failure::InvalidInput)?;
                self.changed = payment.key;
                sale.receipts.push(Receipt {
                    date: payment.date,
                    msat: payment.msat,
                });
                sale.validate()?;
            }
            "void" => {
                let cancel: Void = event.json()?;
                let (_, sale) = self
                    .invoices
                    .get_mut(&cancel.key)
                    .ok_or(Failure::InvalidInput)?;
                require(sale.voided.is_none())?;
                self.changed = cancel.key;
                sale.voided = Some(cancel.date);
                sale.validate()?;
            }
            _ => return Err(Failure::Unsupported),
        }
        Ok(())
    }
}

fn summary(sale: &Sale) -> Check<Vec<String>> {
    let paid = sale.validate()?;
    let (state, left) = if sale.voided.is_some() {
        ("void", 0)
    } else if paid == sale.due_msat {
        ("paid", 0)
    } else if paid > 0 {
        ("partial", sale.due_msat - paid)
    } else {
        ("open", sale.due_msat)
    };
    let money = |n: u64| display(n.into(), &sale.currency);
    Ok(vec![
        sale.key.clone(),
        state.into(),
        sale.issued.clone(),
        sale.currency.clone(),
        money(sale.net_units)?,
        money(sale.vat_units)?,
        money(sale.gross()?)?,
        money(sale.value(left)?)?,
        paid.to_string(),
        left.to_string(),
    ])
}

pub fn handle(request: Request) -> Reply {
    let Input::Journal(journal) = request.input else {
        return Err(Failure::Unsupported);
    };
    if request.action == "probe" {
        for event in journal.history {
            key(&event.json::<Select>()?.key)?;
        }
        return Ok(Response::default());
    }
    // Only the original issue command needs names and payment instructions.
    // Substitute inert text for fields withheld on replay, never on a new issue.
    let mut state = journal.replay(|state: &mut Register, event| {
        if event.action != "issue" {
            return state.apply(event);
        }
        let mut data: serde_json::Value = event.json()?;
        let map = data.as_object_mut().ok_or(Failure::InvalidInput)?;
        for name in ["customer", "seller", "payment_instructions"] {
            map.insert(name.into(), "withheld".into());
        }
        let bytes = serde_json::to_vec(&data).map_err(|_| Failure::InvalidInput)?;
        state.apply(&Event::new("issue", &bytes))
    })?;
    let name = request.action.as_str();
    let mut rows = table(
        "Invoices",
        &[
            "Key",
            "Status",
            "Issued",
            "Currency",
            "Net",
            "VAT",
            "Gross",
            "Outstanding",
            "Paid msat",
            "Due msat",
        ],
    );
    let mut as_of = None;
    match name {
        "status" => {
            let select: Select = journal.command(name)?.json()?;
            let (_, sale) = state
                .invoices
                .get(&select.key)
                .ok_or(Failure::InvalidInput)?;
            let mut response = Response::default();
            rows.rows.push(summary(sale)?);
            response.tables.push(rows);
            return Ok(response);
        }
        "list" => {
            if journal.command.is_some() {
                let cutoff: Cutoff = journal.command(name)?.json()?;
                let day = date(&cutoff.as_of)?;
                state.invoices.retain(|_, (_, sale)| {
                    sale.receipts.retain(|payment| payment.date <= cutoff.as_of);
                    if sale.voided.as_ref().is_some_and(|v| v > &cutoff.as_of) {
                        sale.voided = None;
                    }
                    sale.issued <= cutoff.as_of
                });
                as_of = Some(day);
            }
        }
        _ => state.apply(&journal.command(name)?)?,
    }
    rows.columns.extend(["Number".into(), "Due date".into()]);
    if as_of.is_some() {
        rows.columns.push("Days overdue".into());
    }
    for (invoice, sale) in state.invoices.values() {
        if name != "list" && sale.key != state.changed {
            continue;
        }
        let mut row = summary(sale)?;
        row.extend([invoice.number.clone(), invoice.due.clone()]);
        if let Some(day) = as_of {
            let outstanding = sale.voided.is_none() && sale.validate()? < sale.due_msat;
            let days = if outstanding {
                (day - date(&invoice.due)?).whole_days().max(0)
            } else {
                0
            };
            row.push(days.to_string());
        }
        rows.rows.push(row);
    }
    Ok(Response {
        tables: vec![rows],
        ..Response::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn issue() -> Value {
        serde_json::from_str(include_str!("../issue.json")).unwrap()
    }
    fn event(name: &str, data: &Value) -> Event {
        Event::new(name, &serde_json::to_vec(data).unwrap())
    }
    fn query(history: &[Event], action: &str) -> Reply {
        handle(Request {
            api: API,
            action: action.into(),
            input: Input::Journal(Journal {
                history: history.to_vec(),
                command: Some(Event::new(action, include_bytes!("../select.json")).data),
            }),
        })
    }

    #[test]
    fn exact_btc_and_vat_without_float_or_rounding() {
        let mut bill = issue();
        bill["currency"] = json!("BTC");
        bill["lines"] = json!([{"description":"Proofreading","quantity":1,"unit_price":"0.00000000005","vat_bps":2000}]);
        bill["due_msat"] = json!("6");
        let sale = |invoice: &Value| event("issue", invoice).json::<Invoice>().unwrap().sale();
        let valid = sale(&bill).unwrap();
        assert_eq!(
            (valid.net_units, valid.vat_units, valid.due_msat),
            (5, 1, 6)
        );
        bill["due_msat"] = json!("7");
        assert!(sale(&bill).is_err());
        bill["lines"][0]["unit_price"] = json!("0.00000000001");
        assert_eq!(sale(&bill), Err(Failure::Precision));
        bill["lines"][0]["unit_price"] = json!("0.000000000001");
        assert_eq!(sale(&bill), Err(Failure::Precision));
    }

    #[test]
    fn refuses_ambiguous_dates_quantities_and_overflow() {
        for (path, bad) in [
            ("/due", json!("2026-02-29")),
            ("/issued", json!("2026-12-16")),
            ("/lines/0/unit_price", json!(5.50)),
            ("/lines/0/unit_price", json!("0.001")),
            ("/lines/0/unit_price", json!("184467440737095516.15")),
            ("/lines/0/quantity", json!(0)),
            ("/customer", json!("hidden\u{202e}name")),
        ] {
            let mut bill = issue();
            *bill.pointer_mut(path).unwrap() = bad;
            assert!(
                Register::default().apply(&event("issue", &bill)).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn receipt_requires_review_unique_reference_valid_amount_and_date() {
        let first = event("issue", &issue());
        let partial: Value = serde_json::from_str(include_str!("../partial.json")).unwrap();
        let receive = event("receive", &partial);
        let cancel = Event::new("void", include_bytes!("../void.json"));
        for (field, bad) in [
            ("reviewed", json!(false)),
            ("msat", json!("1300000000")),
            ("date", json!("2026-11-30")),
            ("msat", json!("1")),
            ("msat", json!("0")),
        ] {
            let mut payment = partial.clone();
            payment[field] = bad;
            assert!(query(&[first.clone(), event("receive", &payment)], "status").is_err());
        }
        for last in [receive.clone(), first.clone(), cancel.clone()] {
            assert!(query(&[first.clone(), receive.clone(), last], "status").is_err());
        }
        assert!(query(&[first.clone(), cancel.clone(), receive], "status").is_err());
        assert_eq!(
            query(&[first, cancel], "status").unwrap().tables[0].rows[0][1],
            "void"
        );
    }

    #[test]
    fn receivables_age_only_after_the_due_date_and_ignore_later_payment() {
        let history = vec![
            event("issue", &issue()),
            event(
                "receive",
                &json!({
                    "key":"E7WY9QN3","reference":"late","msat":"1200000000","date":"2026-12-22","reviewed":true
                }),
            ),
        ];
        let list = |day: &str| {
            handle(Request {
                api: API,
                action: "list".into(),
                input: Input::Journal(Journal {
                    history: history.clone(),
                    command: Some(event("list", &json!({"as_of":day})).data),
                }),
            })
            .unwrap()
        };
        assert!(list("2026-11-30").tables[0].rows.is_empty());
        assert_eq!(list("2026-12-20").tables[0].rows[0][12], "5");
        assert_eq!(list("2026-12-22").tables[0].rows[0][12], "0");
    }
}
