use serde_json::Value;
fn ledger(name: &str) -> kassiber_tax_core::ledger::request::LedgerRequest {
    let all: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/repo/tax-engine/core/tests/data/ledger_fixtures.json"
    )))
    .unwrap();
    let case = all["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == name)
        .unwrap();
    serde_json::from_value(case["request"].clone()).unwrap()
}
pub fn fixture() -> (Vec<u8>, Value) {
    use kassiber_tax_core::ledger::{
        advice,
        realized::{answer, realized},
    };
    let request = ledger("generic-holding-period-30-days-fifo");
    let native = kassiber_tax_core::ledger_typed(&request).unwrap();
    let years = realized(&request, &native).unwrap();
    let mut expected = serde_json::json!({
        "engine": native.engine_version,
        "policy": request.policy.country,
        "method": request.policy.method,
        "pool_scope": request.policy.pool_scope,
        "years": answer(&request, years, None).unwrap(),
    });
    use kassiber_tax_core::ledger::figures::{calculate, Display};
    use sha2::{Digest, Sha256};
    let display = Display {
        country: "generic".into(),
        currency: "EUR".into(),
        private: false,
        swiss: None,
        accounts: request
            .wallets
            .iter()
            .flat_map(|w| [w.id.clone(), w.label.clone().unwrap()])
            .map(|k| (k, "Test".into()))
            .collect(),
        platforms: vec![],
        observations: vec![],
        prices: Default::default(),
        months: [("2024-03".into(), Default::default())]
            .into_iter()
            .collect(),
    };
    let rows = calculate(&request, &native, &display)
        .unwrap()
        .encode()
        .unwrap();
    let digest: [u8; 32] = Sha256::digest(&rows).into();
    expected["figures"] = serde_json::json!(digest);
    let private = advice::encode(request, Some(&display)).unwrap();
    (private, expected)
}
