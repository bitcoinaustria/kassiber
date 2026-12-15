//! A payment list is staged, checked in full, then applied in one edit.
//! Labels stay local to the editor. Transaction construction uses only the
//! original output order, normalized addresses and whole sats.
mod import;
mod list;
#[cfg(test)]
mod tests;
#[path = "../../../../../wallets/src/records.rs"]
#[rustfmt::skip]
mod records;
use super::*;
use crate::{i18n::tr, ui::address, wallets::workspace};
use intent::{MAX_RECIPIENTS, Payee};

pub(super) use import::scene;
pub(super) use import::{back, begin, import_view};
pub(super) use list::{compose_list, controls, export_button, window};
pub(super) const PAGE: usize = 6;
const MAX_FILE: usize = 1024 * 1024;

#[derive(Default)]
pub(super) struct State {
    upload: Option<import::Upload>,
    page: usize,
    search: TextEdit,
    editing: Option<u64>,
    table: bool,
    next_upload: u64,
}

impl State {
    pub fn importing(&self) -> bool {
        self.upload.is_some()
    }
    pub fn reset_page(&mut self) {
        self.search = TextEdit::default();
        self.page = 0;
        self.editing = None;
    }
    pub fn focus(&mut self, index: usize, id: u64) {
        self.reset_page();
        self.page = index / PAGE;
        self.editing = Some(id);
    }
    pub fn use_table(&self, count: usize) -> bool {
        count > 2 || self.table
    }
}

fn network(a: &App) -> Option<bitcoin::Network> {
    let d = &a.wallets.detail;
    let id = d
        .draft
        .as_ref()?
        .source
        .as_ref()
        .and_then(|v| v["network"].as_str())
        .or_else(|| d.utxos.ready()?["wallet"]["network"].as_str())
        .map(str::to_owned)
        .or_else(|| super::super::current(a)?.network)?;
    match id.as_str() {
        "main" => Some(bitcoin::Network::Bitcoin),
        "test" => Some(bitcoin::Network::Testnet),
        "testnet4" => Some(bitcoin::Network::Testnet4),
        "signet" => Some(bitcoin::Network::Signet),
        "regtest" => Some(bitcoin::Network::Regtest),
        _ => None,
    }
}

fn label_ok(label: &str) -> bool {
    label.len() <= 128
        && !label
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

pub(super) fn count(n: usize) -> String {
    tr(
        "connections:draft.payeeCount",
        &[("count", &crate::format::count_in(n, crate::i18n::lang()))],
    )
}

// CSV is intentionally explicit about the unit. Do not infer denominations
// from decimal points or silently shift a column in a malformed record.
struct Imported {
    rows: Vec<Payee>,
    total: u64,
}

#[derive(Debug)]
struct Fault {
    key: &'static str,
    row: usize,
}
impl Fault {
    fn message(&self) -> String {
        let text = t(self.key);
        if self.row == 0 {
            text
        } else {
            format!("{} {} · {text}", t("connections:draft.line"), self.row)
        }
    }
}

fn checked_destination(raw: &str, wallet_network: bitcoin::Network) -> Option<bitcoin::Address> {
    let raw = raw.trim();
    address::ungroup(raw)
        .unwrap_or_else(|| raw.to_owned())
        .parse::<bitcoin::Address<bitcoin::address::NetworkUnchecked>>()
        .ok()?
        .require_network(wallet_network)
        .ok()
        .filter(bitcoin::Address::is_spend_standard)
}

// All imported rows are canonical and unique after parse(). Check the entire
// existing list before appending, including its original display unit.
fn combined_total(
    p: &intent::Payment,
    list: &Imported,
    wallet_network: bitcoin::Network,
) -> Result<u64, Fault> {
    let invalid = || Fault {
        key: "connections:draft.csvExisting",
        row: 0,
    };
    if p.max || p.payees.len() + list.rows.len() > MAX_RECIPIENTS {
        return Err(Fault {
            key: "connections:draft.csvSize",
            row: 0,
        });
    }
    let mut seen: std::collections::BTreeSet<_> =
        list.rows.iter().map(|r| r.validated.clone()).collect();
    let mut total = list.total;
    for r in &p.payees {
        let addr = checked_destination(&r.address.text, wallet_network).ok_or_else(invalid)?;
        let value = intent::amount(&r.amount.text, p.btc)
            .filter(|n| *n >= addr.script_pubkey().minimal_non_dust().to_sat())
            .ok_or_else(invalid)?;
        if !label_ok(&r.label.text) {
            return Err(invalid());
        }
        if !seen.insert(addr.to_string()) {
            return Err(Fault {
                key: "connections:draft.csvDuplicate",
                row: 0,
            });
        }
        total = total
            .checked_add(value)
            .filter(|v| *v <= bitcoin::Amount::MAX_MONEY.to_sat())
            .ok_or_else(invalid)?;
    }
    Ok(total)
}

fn parse(data: &str, btc: bool, wallet_network: bitcoin::Network) -> Result<Imported, Fault> {
    let fault = |key, row| Fault { key, row };
    let format = |row| fault("connections:draft.csvColumns", row);
    let bounds = || fault("connections:draft.csvSize", 0);
    if data.len() > MAX_FILE {
        return Err(bounds());
    }
    let first = data
        .trim_start_matches('\u{feff}')
        .lines()
        .find(|line| !line.trim().is_empty())
        .ok_or_else(|| format(0))?;
    let separator = first
        .chars()
        .find(|c| matches!(c, '\t' | ';' | ','))
        .ok_or_else(|| format(1))?;
    let rows = records::records(data, separator, MAX_RECIPIENTS + 1, 3).map_err(|e| match e {
        records::Error::TooManyRows => bounds(),
        records::Error::TooManyFields(row) | records::Error::AfterQuote(row) => format(row),
        records::Error::Unclosed => format(0),
    })?;
    let mut out = Vec::with_capacity(rows.len());
    let mut total = 0u64;
    let mut unique = std::collections::BTreeSet::new();
    let mut columns = None;
    for (i, cells) in rows.iter().enumerate() {
        let line = i + 1;
        if cells.len() < 2 {
            return Err(format(line));
        }
        let raw = cells[0].trim();
        if i == 0
            && matches!(
                raw.to_ascii_lowercase().as_str(),
                "address" | "adresse" | "recipient" | "empfänger"
            )
        {
            if let Some(h) = cells.get(2)
                && !matches!(
                    h.trim().to_ascii_lowercase().as_str(),
                    "label" | "name" | "bezeichnung"
                )
            {
                return Err(format(line));
            }
            columns = Some(cells.len());
            match cells[1].trim().to_ascii_lowercase().as_str() {
                "amount" | "betrag" => {}
                "amount (btc)" | "amount_btc" | "betrag (btc)" | "btc" if btc => {}
                "amount (sat)" | "amount (sats)" | "amount_sat" | "betrag (sat)" | "sat"
                | "sats"
                    if !btc => {}
                _ => return Err(fault("connections:draft.csvUnit", line)),
            }
            continue;
        }
        if columns == Some(2) && cells.len() != 2 {
            return Err(format(line));
        }
        // With a comma delimiter, a numeric third field could be the
        // fractional part of a decimal amount. Never guess its meaning.
        if separator == ','
            && cells.get(2).is_some_and(|s| {
                !s.trim().is_empty() && s.trim().bytes().all(|b| b.is_ascii_digit())
            })
        {
            return Err(format(line));
        }
        let addr = checked_destination(raw, wallet_network)
            .ok_or_else(|| fault("connections:draft.csvAddress", line))?;
        let script = addr.script_pubkey();
        let value = intent::amount(&cells[1], btc)
            .filter(|n| *n >= script.minimal_non_dust().to_sat())
            .ok_or_else(|| fault("connections:draft.csvAmount", line))?;
        if !unique.insert(script) {
            return Err(fault("connections:draft.csvDuplicate", line));
        }
        total = total
            .checked_add(value)
            .filter(|v| *v <= bitcoin::Amount::MAX_MONEY.to_sat())
            .ok_or_else(|| fault("connections:draft.csvAmount", line))?;
        let label = cells.get(2).map(|s| s.trim()).unwrap_or_default();
        if !label_ok(label) {
            return Err(fault("connections:draft.csvLabel", line));
        }
        let raw = addr.to_string();
        out.push(Payee {
            own: None,
            id: i as u64,
            address: TextEdit::new(raw.clone()),
            validated: raw,
            amount: TextEdit::new(if btc {
                intent::btc(value)
            } else {
                value.to_string()
            }),
            label: TextEdit::new(label),
            conversion: None,
        });
    }
    if out.len() > MAX_RECIPIENTS {
        return Err(bounds());
    }
    if out.is_empty() {
        return Err(format(0));
    }
    Ok(Imported { rows: out, total })
}

fn csv(p: &intent::Payment) -> Option<Vec<u8>> {
    let mut body = String::from("address,amount_sat,label\r\n");
    for row in &p.payees {
        let amount = intent::amount(&row.amount.text, p.btc)?;
        let dest = row.address.text.trim();
        let dest = address::ungroup(dest).unwrap_or_else(|| dest.to_owned());
        let label = row.label.text.trim();
        if !quote::valid_address(&dest) || !label_ok(label) {
            return None;
        }
        // Avoid spreadsheet evaluation of labels from untrusted lists.
        let safe = if label.starts_with(['=', '+', '-', '@'])
            || !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit())
        {
            format!("'{label}")
        } else {
            label.to_owned()
        };
        let escaped = records::csv_field(&safe);
        body.push_str(&format!("{dest},{amount},{escaped}\r\n"));
    }
    Some(body.into_bytes())
}
