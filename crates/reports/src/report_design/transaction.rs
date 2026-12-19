//! An explicitly requested copy of a verified proposal. No book, key,
//! change address, device name, wallet label or signature metadata on paper.
use super::{pdf, Block, Cell, Column, Document, Kind, Lang, Section, Table};
use kassiber_envelope::AppError;
use serde_json::Value;

pub fn transaction(review: &Value, lang: Lang, stamp: String) -> Result<String, AppError> {
    let error = || AppError::new("validation", "Cannot produce a transaction document.");
    let tr = |en: &str, de: &str| {
        if lang == Lang::En {
            en.to_owned()
        } else {
            de.to_owned()
        }
    };
    let signed = review["txid"].is_string();
    let txid = review["proposal_txid"].as_str().ok_or_else(error)?;
    let network = review["network"].as_str().ok_or_else(error)?;
    let fee = review["fee_sat"].as_u64().ok_or_else(error)?;
    let items = review["recipients"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(review));
    let mut rows = Vec::new();
    for (i, p) in items.iter().enumerate() {
        let addr = p["recipient"].as_str().ok_or_else(error)?;
        if !addr.is_ascii() || addr.is_empty() {
            return Err(error());
        }
        let grouped = addr
            .as_bytes()
            .chunks(4)
            .map(|g| String::from_utf8_lossy(g))
            .collect::<Vec<_>>()
            .join(" ");
        rows.push(vec![
            Cell::Count(i as i64 + 1),
            Cell::Text(grouped),
            Cell::Text(p["amount_sat"].as_u64().ok_or_else(error)?.to_string()),
        ]);
    }
    let table = Table {
        id: "outputs",
        title: tr("Destinations", "Ziele"),
        columns: vec![
            Column::new("index", "#", Kind::Count, 0.6),
            Column::new("address", tr("Address", "Adresse"), Kind::Code, 6.6),
            Column::new(
                "amount_sat",
                tr("Amount (sat)", "Betrag (sat)"),
                Kind::Count,
                2.,
            ),
        ],
        rows,
        total: None,
        note: format!("{} · {fee} sat", tr("Network fee", "Netzwerkgebühr")),
    };
    let status = if signed {
        tr("Signed transaction", "Signierte Transaktion")
    } else {
        tr("Transaction proposal", "Transaktionsentwurf")
    };
    let section = Section {
        id: "bitcoin",
        title: status,
        lead: tr(
            "This document does not establish broadcast, confirmation or receipt of funds.",
            "Dieses Dokument belegt weder Versand noch Bestätigung oder Geldeingang.",
        ),
        page_break: false,
        landscape: false,
        blocks: vec![
            Block::Note {
                text: format!("TXID  ·  {txid}"),
                accent: false,
            },
            Block::Table(table),
        ],
    };
    let doc = Document {
        kind: "bitcoin_transaction",
        title: tr("Bitcoin transaction", "Bitcoin-Transaktion"),
        kicker: "Kassiber Pro".into(),
        book: String::new(),
        period: network.into(),
        period_start: String::new(),
        period_end: String::new(),
        generated_at: stamp,
        input_version: None,
        fiat: String::new(),
        country: String::new(),
        lang,
        watermark: (!signed).then(|| tr("DRAFT", "ENTWURF")),
        privacy_mode: false,
        sections: vec![section],
    };
    let (bytes, _) = pdf(&doc)?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err(error());
    }
    use std::fmt::Write;
    let mut hex = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(&mut hex, "{b:02x}").map_err(|_| error())?;
    }
    Ok(hex)
}
