//! Calculate the ledger or prove knowledge of the actual exported file set.
//! Recompute the file code here. Never accept a host digest as the witness.
#![no_main]
use kassiber_tax_core::{ledger::request::LedgerRequest, ledger_typed, sequential};
use risc0_zkvm::guest::env;

risc0_zkvm::guest::entry!(main);

fn main() {
    let mut size = [0; 4];
    env::read_slice(&mut size);
    let len = u32::from_le_bytes(size) as usize;
    assert!(len <= 16 * 1024 * 1024);
    let mut bytes = vec![0; len];
    env::read_slice(&mut bytes);
    let report = if let Some(input) = bytes.strip_prefix(b"KEXPORT1\n") {
        export(input)
    } else {
        calculate(&bytes)
    };
    let public = serde_json::to_vec(&report).unwrap();
    assert!(public.len() <= 256 * 1024);
    env::commit_slice(&public);
}

fn field<'a>(input: &mut &'a [u8]) -> &'a [u8] {
    let (size, rest) = input.split_at(4);
    let len = u32::from_le_bytes(size.try_into().unwrap()) as usize;
    let (part, rest) = rest.split_at(len);
    *input = rest;
    part
}

fn export(mut input: &[u8]) -> serde_json::Value {
    let code = core::str::from_utf8(field(&mut input)).unwrap();
    assert!(code.starts_with("KFILE1."));
    let mut check = kassiber_verify::export::ExportCheck::parse(code).unwrap();
    let ledger = field(&mut input);
    let mut count = 0u32;
    let mut size = 0usize;
    while !input.is_empty() {
        let path = core::str::from_utf8(field(&mut input)).unwrap();
        let data = field(&mut input);
        check.update(data);
        check.end_file(path).unwrap();
        count += 1;
        size += data.len();
    }
    assert_eq!(check.finish().unwrap(), code);
    let mut out = serde_json::json!({"format":"KEXPORT1","code":code,"files":count,"bytes":size});
    if !ledger.is_empty() {
        out["calculation"] = calculate(ledger);
    }
    out
}

fn calculate(bytes: &[u8]) -> serde_json::Value {
    let Ok(input) = serde_json::from_slice::<LedgerRequest>(bytes) else {
        panic!("invalid ledger")
    };
    let Ok(result) = sequential(|| ledger_typed(&input)) else {
        panic!("calculation refused")
    };
    assert!(result.ok && result.quarantines.is_empty() && !result.tax_summary.is_empty());
    serde_json::json!({
        "format": "KLEDGER1",
        "engine": result.engine_version,
        "policy": input.policy.country,
        "method": input.policy.method,
        "pool_scope": input.policy.pool_scope,
        "summary": result.tax_summary,
    })
}
