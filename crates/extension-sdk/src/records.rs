//! An opt-in schema for encrypted journals. The v1 Journal wire carries
//! canonical JSON commands and only the projected fields of earlier events.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schema {
    pub version: u32,
    pub types: Vec<RecordType>,
    pub reads: Vec<Projection>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordType {
    /// Name of the append action. Every record has an identifier named key.
    pub action: String,
    /// When present, key references an earlier root of this type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub fields: Vec<Field>,
    /// Additional unique identifiers within this type.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unique: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Kind {
    Id,
    Text,
    Date,
    Flag,
    Count,
    /// Canonical signed integer string in thousandths of a satoshi.
    Msat,
    /// An exact decimal string. Never rounded.
    Decimal {
        scale: u8,
    },
    /// A bounded array of closed rows, one level deep.
    Rows {
        fields: Vec<Field>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Projection {
    pub action: String,
    /// Only read-only reports may request all keys.
    #[serde(default)]
    pub all: bool,
    /// Exact type.field pairs. A row collection is one field.
    pub fields: Vec<String>,
}

impl Projection {
    pub fn grant(&self) -> String {
        format!(
            "{}:{}",
            if self.all { "all" } else { "selected" },
            self.fields.join(",")
        )
    }
}

impl Schema {
    pub fn read(&self, action: &str) -> Option<&Projection> {
        self.reads.iter().find(|p| p.action == action)
    }
}
