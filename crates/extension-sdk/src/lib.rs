//! Version 1 of the Kassiber extension ABI. Use [`extension!`] in a wasm32
//! cdylib and test the same handler directly on the native target.
//! Quantities and prices cross the boundary as decimal strings.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};

pub mod records;
pub mod ui;

pub const API: u32 = 1;
/// Cargo version of the Rust SDK, independent of the wire API.
pub const SDK_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Identifier grammar shared by manifests, typed record IDs and sale handoffs.
pub fn valid_identifier(s: &str) -> bool {
    (1..=96).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub api: u32,
    pub id: String,
    pub version: String,
    pub publisher: String,
    pub actions: Vec<Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records: Option<records::Schema>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub name: String,
    pub description: String,
    pub input: Scope,
    pub outputs: Vec<Output>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<ui::Page>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "wallet_fields"
    )]
    pub wallet_fields: Vec<WalletField>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    None,
    File,
    Wallet,
    Journal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    Portfolio,
    Tables,
    Artifact,
    CryptoDraft,
    /// Append the exact command to the encrypted history after approval.
    Append,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub api: u32,
    pub action: String,
    pub input: Input,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    None,
    File(String),
    Wallet(Vec<Observation>),
    Journal(Journal),
}

impl Input {
    pub fn file(bytes: &[u8]) -> Self {
        Self::File(STANDARD.encode(bytes))
    }
    pub fn bytes(&self) -> Result<Vec<u8>, Failure> {
        let Self::File(data) = self else {
            return Err(Failure::InvalidInput);
        };
        STANDARD.decode(data).map_err(|_| Failure::InvalidInput)
    }
    pub fn scope(&self) -> Scope {
        match self {
            Self::None => Scope::None,
            Self::File(_) => Scope::File,
            Self::Wallet(_) => Scope::Wallet,
            Self::Journal(_) => Scope::Journal,
        }
    }
}

/// Host-maintained history in commit order. The guest never sees the file
/// path, passphrase or ciphertext. Only approved input can become an event.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    pub history: Vec<Event>,
    pub command: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub action: String,
    pub data: String,
}

impl Event {
    pub fn new(action: &str, data: &[u8]) -> Self {
        Self {
            action: action.to_owned(),
            data: STANDARD.encode(data),
        }
    }
    pub fn bytes(&self) -> Result<Vec<u8>, Failure> {
        STANDARD
            .decode(&self.data)
            .map_err(|_| Failure::InvalidInput)
    }
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, Failure> {
        serde_json::from_slice(&self.bytes()?).map_err(|_| Failure::InvalidInput)
    }
}

impl Journal {
    pub fn command(&self, action: &str) -> Result<Event, Failure> {
        Ok(Event {
            action: action.into(),
            data: self.command.clone().ok_or(Failure::InvalidInput)?,
        })
    }
    /// Rebuild application state with the same validator used for new events.
    pub fn replay<T: Default>(
        &self,
        apply: fn(&mut T, &Event) -> Result<(), Failure>,
    ) -> Result<T, Failure> {
        let mut state = T::default();
        for event in &self.history {
            apply(&mut state, event)?;
        }
        Ok(state)
    }
}

fn wallet_fields<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<WalletField>, D::Error> {
    let fields = Vec::<WalletField>::deserialize(d)?;
    if fields.is_empty() {
        return Err(serde::de::Error::custom("empty wallet_fields"));
    }
    Ok(fields)
}

/// Fields available for a single explicitly selected wallet window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WalletField {
    OccurredAt,
    Asset,
    Direction,
    AmountMsat,
    FeeMsat,
    Excluded,
}

impl WalletField {
    pub fn name(self) -> &'static str {
        match self {
            Self::OccurredAt => "occurred_at",
            Self::Asset => "asset",
            Self::Direction => "direction",
            Self::AmountMsat => "amount_msat",
            Self::FeeMsat => "fee_msat",
            Self::Excluded => "excluded",
        }
    }
}

/// A projected wallet observation. Fields outside the grant are absent. Fees are separate fields as in transactions.list.
/// No inference of custody, taxable events or balances is implied.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount_msat: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee_msat: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excluded: Option<bool>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Response {
    pub assets: Vec<Asset>,
    pub movements: Vec<Movement>,
    pub tables: Vec<Table>,
    /// Base64 bytes. The guest cannot supply a path or write a file.
    pub artifact: Option<String>,
}

impl Response {
    pub fn artifact(bytes: &[u8]) -> Self {
        Self {
            artifact: Some(STANDARD.encode(bytes)),
            ..Self::default()
        }
    }
    pub fn artifact_bytes(&self) -> Result<Option<Vec<u8>>, Failure> {
        self.artifact
            .as_ref()
            .map(|s| STANDARD.decode(s).map_err(|_| Failure::InvalidInput))
            .transpose()
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    /// Local instrument key, e.g. a venue + symbol, ISIN, or chain + contract.
    pub key: String,
    pub symbol: String,
    pub class: AssetClass,
    pub decimals: u8,
    pub quote: Option<Quote>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetClass {
    Crypto,
    Stock,
    Fund,
    Bond,
    Commodity,
    Fiat,
    Derivative,
    Other,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quote {
    pub currency: String,
    /// Positive decimal price of one whole unit.
    pub price: String,
    pub as_of: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Movement {
    pub id: String,
    pub account: String,
    pub asset: String,
    pub occurred_at: String,
    /// Signed base units, canonical integer text. Crypto always uses 10^-11.
    pub units: String,
    /// Descriptive only, e.g. purchase, split, dividend, staking, fee.
    pub event: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Fixed errors keep source file values and guest panic text out of diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    InvalidInput,
    Unsupported,
    Precision,
    Overflow,
}

pub type Reply = Result<Response, Failure>;

/// Convert a signed decimal quantity without rounding or using floating point.
pub fn units(decimal: &str, scale: u8) -> Result<String, Failure> {
    let magnitude = decimal.strip_prefix('-').unwrap_or(decimal);
    let (whole, fraction) = match magnitude.split_once('.') {
        Some((_, "")) => return Err(Failure::InvalidInput),
        Some(parts) => parts,
        None => (magnitude, ""),
    };
    if whole.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(Failure::InvalidInput);
    }
    if scale > 18 || fraction.len() > usize::from(scale) {
        return Err(Failure::Precision);
    }
    let raw = format!("{whole}{fraction:0<width$}", width = usize::from(scale));
    let digits = raw.trim_start_matches('0');
    if digits.len() > 64 {
        return Err(Failure::Overflow);
    }
    Ok(if digits.is_empty() {
        "0".into()
    } else if decimal.starts_with('-') {
        format!("-{digits}")
    } else {
        digits.into()
    })
}

#[doc(hidden)]
pub fn dispatch(bytes: &[u8], handler: fn(Request) -> Reply) -> Vec<u8> {
    let reply = match serde_json::from_slice::<Request>(bytes) {
        Ok(request) if request.api == API => handler(request),
        _ => Err(Failure::InvalidInput),
    };
    serde_json::to_vec(&reply).expect("serializable SDK reply")
}

/// Embed the manifest and export the v1 functions. Each call uses a fresh
/// instance. Pointers stay valid while the host copies the corresponding buffer.
#[macro_export]
macro_rules! extension {
    ($manifest:literal, $handler:path) => {
        #[cfg(target_arch = "wasm32")]
        mod kassiber_abi {
            use super::*;
            #[used]
            #[unsafe(link_section = "kassiber.v1")]
            static MANIFEST: [u8; include_bytes!($manifest).len()] = *include_bytes!($manifest);
            static BUFFER: std::sync::Mutex<Vec<u8>> = std::sync::Mutex::new(Vec::new());
            #[unsafe(no_mangle)]
            pub extern "C" fn kassiber_alloc(len: u32) -> u32 {
                let mut buffer = BUFFER.lock().unwrap();
                buffer.resize(len as usize, 0);
                buffer.as_mut_ptr() as u32
            }
            #[unsafe(no_mangle)]
            pub extern "C" fn kassiber_run() -> u64 {
                let mut buffer = BUFFER.lock().unwrap();
                *buffer = $crate::dispatch(&buffer, $handler);
                ((buffer.as_ptr() as u64) << 32) | buffer.len() as u64
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_conversion() {
        assert_eq!(units("-0.00000000001", 11).unwrap(), "-1");
        assert_eq!(units("-0", 0).unwrap(), "0");
        assert_eq!(units("001.23", 6).unwrap(), "1230000");
        assert_eq!(units("0.000000000001", 11), Err(Failure::Precision));
        for value in ["1.", "+1", ".", "1e2", " 1", "1.2.3", "NaN", "--1"] {
            assert_eq!(units(value, 11), Err(Failure::InvalidInput));
        }
    }
}

#[cfg(test)]
mod wire {
    use super::*;
    use serde_json::json;

    #[test]
    fn v1_manifest_vocabulary_and_wire_examples() {
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../manifest.schema.json")).unwrap();
        assert_eq!(schema["properties"]["api"]["const"], API);
        let props = &schema["$defs"]["action"]["properties"];
        assert_eq!(
            props["input"]["enum"],
            json!([Scope::None, Scope::File, Scope::Wallet, Scope::Journal])
        );
        assert_eq!(
            props["outputs"]["items"]["enum"],
            json!([
                Output::Portfolio,
                Output::Tables,
                Output::Artifact,
                Output::CryptoDraft,
                Output::Append
            ])
        );
        let fields = [
            WalletField::OccurredAt,
            WalletField::Asset,
            WalletField::Direction,
            WalletField::AmountMsat,
            WalletField::FeeMsat,
            WalletField::Excluded,
        ];
        assert_eq!(props["wallet_fields"]["items"]["enum"], json!(fields));
        assert_eq!(json!(fields.map(WalletField::name)), json!(fields));
        let request = br#"{"api":1,"action":"example","input":{"file":"AP8="}}"#;
        let result = dispatch(request, |req| Ok(Response::artifact(&req.input.bytes()?)));
        assert_eq!(
            result,
            br#"{"Ok":{"assets":[],"movements":[],"tables":[],"artifact":"AP8="}}"#
        );
        assert_eq!(
            dispatch(
                br#"{"api":2,"action":"example","input":"none"}"#,
                |_| panic!()
            ),
            br#"{"Err":"invalid_input"}"#
        );
    }
}
