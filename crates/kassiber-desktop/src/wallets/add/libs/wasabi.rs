//! lib/wasabiBundle.ts: assemble the Wasabi RPC responses pasted into the Add connection form
//! into the `source_bundle` `ui.wallets.import_file` takes.

use serde_json::{Map, Value};

use crate::i18n::t;

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Errors {
    pub history: Option<String>,
    pub coins: Option<String>,
    pub wallet_info: Option<String>,
    pub additional: Option<String>,
}

impl Errors {
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.history.is_none()
            && self.coins.is_none()
            && self.wallet_info.is_none()
            && self.additional.is_none()
    }
}

pub struct Built {
    /// The bundle; the web always builds one, so this is `Some` (possibly partial) even when
    /// `errors` is not empty.
    pub bundle: Option<Value>,
    pub errors: Errors,
}

fn parse_field(value: &str, slot: &mut Option<String>) -> Option<Value> {
    let json = value.strip_prefix('\u{feff}').unwrap_or(value).trim();
    if json.is_empty() {
        return None;
    }
    match serde_json::from_str::<Value>(json) {
        Ok(v) => Some(v),
        Err(_) => {
            *slot = Some(t("connections:add.wasabi.errorJson"));
            None
        }
    }
}

/// `buildWasabiBundle`.
pub fn build_bundle(history: &str, coins: &str, wallet_info: &str, additional: &str) -> Built {
    let mut e = Errors::default();
    let mut bundle = Map::new();
    if let Some(extra) = parse_field(additional, &mut e.additional) {
        match extra {
            Value::Object(m) => bundle.extend(m),
            _ => e.additional = Some(t("connections:add.wasabi.errorAdditional")),
        }
    }
    match parse_field(history, &mut e.history) {
        None if e.history.is_none() => e.history = Some(t("connections:add.wasabi.errorHistory")),
        None => {}
        Some(h) => {
            bundle.insert("gethistory".into(), h);
        }
    }
    if let Some(c) = parse_field(coins, &mut e.coins) {
        bundle.insert("listcoins".into(), c);
    }
    if let Some(w) = parse_field(wallet_info, &mut e.wallet_info) {
        bundle.insert("getwalletinfo".into(), w);
    }
    let bundle = Value::Object(bundle);
    // A longer request ends the daemon (`MAX_REQUEST_LINE_CHARS`).
    if e.history.is_none() && bundle.to_string().chars().count() > 900_000 {
        e.history = Some(t("connections:add.wasabi.errorTooLong"));
    }
    Built {
        bundle: Some(bundle),
        errors: e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builds_bundle() {
        let b = build_bundle(
            "\u{feff}{\"result\":[{\"tx\":\"aa\",\"datetime\":1576568069}]}",
            r#"{"result":[{"txid":"aa","index":0}]}"#,
            r#"{"result":{"walletName":"Wasabi"}}"#,
            r#"{"listpaymentsincoinjoin":{"result":[]}}"#,
        );
        assert!(b.errors.is_empty());
        assert_eq!(
            b.bundle.unwrap(),
            json!({
                "gethistory": {"result": [{"tx": "aa", "datetime": 1576568069}]},
                "listcoins": {"result": [{"txid": "aa", "index": 0}]},
                "getwalletinfo": {"result": {"walletName": "Wasabi"}},
                "listpaymentsincoinjoin": {"result": []},
            })
        );
    }
}
