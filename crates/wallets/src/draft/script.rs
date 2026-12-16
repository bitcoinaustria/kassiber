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
