//! Native pages. The host owns the widgets, consent, file pickers and navigation.
//! A form is one JSON file on the existing v1 wire. The same bytes work with ext test.
use crate::{Failure, Input, Table};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Both payloads must fit together in a daemon request after base64 encoding.
pub const MODULE_BYTES: usize = 512 * 1024;
pub const FILE_BYTES: usize = 192 * 1024;
pub const MAX_FIELDS: usize = 16;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub title: String,
    /// Empty for a file picker or an action without input.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub id: String,
    pub label: String,
    pub control: Control,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Control {
    Text,
    Decimal { scale: u8 },
    Choice { options: Vec<String> },
    Toggle,
}

/// All fields are required. Decimals remain strings, toggles are JSON booleans.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Answer {
    Text(String),
    Toggle(bool),
}

pub type Form = BTreeMap<String, Answer>;

impl Input {
    pub fn from_form(form: &Form) -> Self {
        Self::file(&serde_json::to_vec(form).expect("serializable form"))
    }

    /// Reject duplicate answers, including escaped spellings of the same key.
    pub fn form(&self) -> Result<Form, Failure> {
        struct Fields;
        impl<'de> serde::de::Visitor<'de> for Fields {
            type Value = Form;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a form object")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Form, M::Error> {
                let mut form = Form::new();
                while let Some((id, value)) = map.next_entry()? {
                    if form.len() >= MAX_FIELDS || form.insert(id, value).is_some() {
                        return Err(serde::de::Error::custom("invalid fields"));
                    }
                }
                Ok(form)
            }
        }
        let bytes = self.bytes()?;
        let mut d = serde_json::Deserializer::from_slice(&bytes);
        let form = serde::Deserializer::deserialize_map(&mut d, Fields)
            .map_err(|_| Failure::InvalidInput)?;
        d.end().map_err(|_| Failure::InvalidInput)?;
        Ok(form)
    }
}

/// Host-computed position. A missing quote never turns into a zero valuation.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Position {
    pub account: String,
    pub asset_id: String,
    pub quantity: String,
    pub market_value: Option<String>,
    pub currency: Option<String>,
}

/// The entire read-only result a desktop page can display.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageResult {
    pub tables: Vec<Table>,
    pub positions: Vec<Position>,
}

impl Field {
    /// Used for inline feedback and checked again by the host before execution.
    pub fn accepts(&self, answer: &Answer) -> bool {
        match (&self.control, answer) {
            (Control::Text, Answer::Text(s)) => {
                !s.trim().is_empty()
                    && s.len() <= 256
                    && !s.chars().any(|c| {
                        c.is_control()
                            || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                    })
            }
            (Control::Decimal { scale }, Answer::Text(s)) => {
                s.len() <= 84 && crate::units(s, *scale).is_ok()
            }
            (Control::Choice { options }, Answer::Text(s)) => options.contains(s),
            (Control::Toggle, Answer::Toggle(_)) => true,
            _ => false,
        }
    }
}
