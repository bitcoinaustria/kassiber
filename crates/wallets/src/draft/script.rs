//! Shared by the daemon and the isolated desktop workspace. Only public
//! account origins are accepted. Branch and address indices are added later.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Script {
    #[default]
    Wpkh,
    ShWpkh,
    Pkh,
    Tr,
    Wsh,
    ShWsh,
    Sh,
}
impl Script {
    pub const MAX_COSIGNERS: usize = 16;

    pub fn max_signers(self) -> usize {
        match self {
            // The complete legacy redeem script must fit one 520-byte stack element.
            Self::Sh => 15,
            Self::Wsh | Self::ShWsh => Self::MAX_COSIGNERS,
            _ => 1,
        }
    }
    pub fn choices(multi: bool) -> &'static [Self] {
        use Script::*;
        if multi {
            &[Wsh, ShWsh, Sh]
        } else {
            &[Wpkh, Tr, ShWpkh, Pkh]
        }
    }
    pub fn id(self) -> &'static str {
        use Script::*;
        match self {
            Wpkh => "p2wpkh",
            ShWpkh => "p2sh-p2wpkh",
            Pkh => "p2pkh",
            Tr => "p2tr",
            Wsh => "p2wsh",
            ShWsh => "p2sh-p2wsh",
            Sh => "p2sh",
        }
    }
    /// Select the same public account for display and validation. These are
    /// unverified input fields until the daemon checks the complete policy.
    pub fn export_fields(self, data: &serde_json::Value) -> Option<(&str, &str, &str)> {
        let section = match self {
            Script::Wpkh => "bip84",
            Script::ShWpkh => "bip49",
            Script::Pkh => "bip44",
            Script::Tr => "bip86",
            Script::Wsh => "bip48_2",
            Script::ShWsh => "bip48_1",
            Script::Sh => "bip45",
        };
        let item = data.get(section).unwrap_or(data);
        let field = |names: &[&str]| names.iter().find_map(|name| item[*name].as_str());
        // Coldcard generic JSON, multisig JSON and standard keystore exports.
        let origin = data["xfp"]
            .as_str()
            .or_else(|| field(&["masterFingerprint", "master_fingerprint", "xfp"]))?;
        let (xpub, deriv) = if Script::choices(true).contains(&self) && data[self.id()].is_string()
        {
            let xpub = data[self.id()].as_str()?;
            (xpub, data[format!("{}_deriv", self.id())].as_str()?)
        } else {
            let xpub = field(&["xpub", "extendedPublicKey"])?;
            (xpub, field(&["deriv", "derivation", "path"])?)
        };
        Some((origin, deriv, xpub))
    }

    /// The desktop supplies display aliases, the daemon validated key origins.
    pub fn policy_text(self, k: usize, keys: &str) -> String {
        match self {
            Script::Pkh => format!("pkh({keys})"),
            Script::Wpkh => format!("wpkh({keys})"),
            Script::ShWpkh => format!("sh(wpkh({keys}))"),
            Script::Tr => format!("tr({keys})"),
            Script::Sh => format!("sh(sortedmulti({k},{keys}))"),
            Script::Wsh => format!("wsh(sortedmulti({k},{keys}))"),
            Script::ShWsh => format!("sh(wsh(sortedmulti({k},{keys})))"),
        }
    }

    pub fn standard(self, coin: u32, account: u32) -> Vec<u32> {
        use Script::*;
        match self {
            Wpkh => vec![84, coin, account],
            ShWpkh => vec![49, coin, account],
            Pkh => vec![44, coin, account],
            Tr => vec![86, coin, account],
            Wsh => vec![48, coin, account, 2],
            ShWsh => vec![48, coin, account, 1],
            Sh => vec![45],
        }
    }
    pub fn accepts(self, path: &bitcoin::bip32::DerivationPath, main: bool, custom: bool) -> bool {
        let h = 1 << 31;
        let mut parts = path.to_u32_vec();
        if !(1..=8).contains(&parts.len()) || parts.iter().any(|n| *n < h) {
            return false;
        }
        for part in &mut parts {
            *part -= h;
        }
        if parts == self.standard(u32::from(!main), parts.get(2).copied().unwrap_or_default()) {
            return true;
        }
        // Never reinterpret another standard account or another network as
        // a custom path. A nonstandard origin requires an explicit override.
        custom && !matches!(parts[0], 44 | 45 | 48 | 49 | 84 | 86)
    }
}
