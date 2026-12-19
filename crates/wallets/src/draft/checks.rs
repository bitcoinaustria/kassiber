//! Closed book format shared by the daemon and the private wallet UI.
//! No names, proofs, addresses, public keys or paths belong here.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Format {
    Descriptor,
    Combined,
    Branches,
    Core,
    Specter,
    Electrum,
    Caravan,
    Multisig,
    Diy,
    Bsms,
    Account,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Channel {
    File,
    ClipboardRequested,
    Qr,
    Bbqr,
    Ur,
    CryptoOutput,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum Check {
    #[serde(rename = "Bip137Signer")]
    Signer {
        key: String,
        usb: bool,
    },
    Address {
        branch: u8,
        index: u32,
        device: bool,
    },
    Export {
        format: Format,
        channel: Channel,
    },
    Changed {
        previous: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub utc: u64,
    pub policy: String,
    pub version: u32,
    pub check: Check,
}

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    pub device: u8,
    pub role: u8,
    pub label: u8,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Log {
    pub schema: u8,
    pub account: String,
    pub policy: String,
    pub version: u32,
    pub exports: bool,
    pub metadata: BTreeMap<String, Metadata>,
    pub events: Vec<Event>,
    #[serde(default)]
    pub imported: usize,
}

pub fn id(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

impl Log {
    pub fn new(account: &str, policy: &str) -> Self {
        Self {
            schema: 1,
            account: account.into(),
            policy: policy.into(),
            version: 1,
            exports: false,
            metadata: BTreeMap::new(),
            events: vec![],
            imported: 0,
        }
    }
    pub fn valid(&self, account: &str) -> bool {
        self.schema == 1
            && self.account == account
            && id(account)
            && id(&self.policy)
            && self.metadata.iter().all(|(key, m)| id(key) && m.valid())
            && self.version > 0
            && self.imported <= self.events.len()
            && self.events.iter().all(|e| {
                id(&e.policy)
                    && e.utc < 253402300800
                    && (1..=self.version).contains(&e.version)
                    && match &e.check {
                        Check::Signer { key, .. } => id(key),
                        Check::Address { branch, index, .. } => *branch <= 1 && *index < 1 << 31,
                        Check::Changed { previous } => id(previous),
                        Check::Export { .. } => true,
                    }
            })
    }
    pub fn tracking(&self) -> bool {
        self.exports
            || self
                .events
                .iter()
                .any(|e| matches!(e.check, Check::Signer { .. } | Check::Address { .. }))
    }
    pub fn observe(&mut self, policy: &str, utc: u64) -> Option<()> {
        if self.policy != policy {
            self.version = self.version.checked_add(1)?;
            let previous = std::mem::replace(&mut self.policy, policy.to_owned());
            self.push(Check::Changed { previous }, utc);
        }
        Some(())
    }
    pub fn push(&mut self, check: Check, utc: u64) {
        self.events.push(Event {
            utc,
            policy: self.policy.clone(),
            version: self.version,
            check,
        });
    }
}
// Stable persisted codes. Append new choices, never reorder or reuse a code.
pub const DEVICES: &[&str] = &[
    "",
    "BitBox02",
    "Trezor One",
    "Trezor Model T",
    "Trezor Safe 3",
    "Trezor Safe 5",
    "Ledger Nano S Plus",
    "Ledger Nano X",
    "COLDCARD Mk4",
    "COLDCARD Q",
    "Jade",
    "Passport",
    "Specter DIY",
];
pub const ROLES: &[&str] = &[
    "none",
    "personal",
    "management",
    "finance",
    "operations",
    "external",
];
pub const LABELS: &[&str] = &["none", "primary", "secondary", "reserve", "temporary"];

impl Metadata {
    pub fn valid(&self) -> bool {
        (self.device as usize) < DEVICES.len()
            && (self.role as usize) < ROLES.len()
            && (self.label as usize) < LABELS.len()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Edit {
    Observe,
    Exports(bool),
    Metadata {
        key: String,
        value: Metadata,
    },
    Export {
        format: Format,
        channel: Channel,
    },
    Address {
        branch: u8,
        index: u32,
        device: bool,
    },
    Signer {
        fingerprint: String,
        nonce: String,
        signature: String,
        usb: bool,
        utc: u64,
    },
    Import(Log),
    Clear,
}
