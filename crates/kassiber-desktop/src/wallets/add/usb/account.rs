//! The one standard account a device is read for, and the descriptor the import
//! review checks.
use super::Problem;
use bitcoin::{
    Network, NetworkKind,
    bip32::{ChildNumber, DerivationPath, Fingerprint, Xpub},
};

/// The single-key script types a bare account key can be read for.
fn purpose(script: &str) -> Option<u32> {
    Some(match script {
        "p2wpkh" => 84,
        "p2sh-p2wpkh" => 49,
        "p2pkh" => 44,
        "p2tr" => 86,
        _ => return None,
    })
}

/// One standard account. A device's custom paths stay with its own export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    script: String,
    network: Network,
    index: u32,
    purpose: u32,
}

impl Account {
    pub fn new(script: &str, environment: &str, index: &str) -> Option<Self> {
        let network = match environment {
            "main" => Network::Bitcoin,
            "test" => Network::Testnet,
            "testnet4" => Network::Testnet4,
            "signet" => Network::Signet,
            "regtest" => Network::Regtest,
            _ => return None,
        };
        let index = index.trim();
        if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Self {
            script: script.into(),
            network,
            index: index.parse().ok().filter(|n| *n < 1 << 31)?,
            purpose: purpose(script)?,
        })
    }

    /// The network id the USB layer opens the device with.
    pub fn network(&self) -> &'static str {
        match self.network {
            Network::Bitcoin => "main",
            Network::Testnet => "test",
            Network::Testnet4 => "testnet4",
            Network::Signet => "signet",
            Network::Regtest => "regtest",
        }
    }

    pub fn path(&self) -> DerivationPath {
        let step = |index| ChildNumber::Hardened { index };
        let coin = u32::from(self.network != Network::Bitcoin);
        vec![step(self.purpose), step(coin), step(self.index)].into()
    }

    /// The key as the descriptor the import review checks. A key of another
    /// account is refused, whatever the device called it.
    pub fn descriptor(&self, fingerprint: Fingerprint, mut key: Xpub) -> Result<String, Problem> {
        if key.depth != 3 || key.child_number != (ChildNumber::Hardened { index: self.index }) {
            return Err(Problem::Other);
        }
        // Some devices encode a test account as an xpub instead of a tpub.
        key.network = NetworkKind::from(self.network);
        let key = format!("[{fingerprint}/{}]{key}/<0;1>/*", self.path());
        Ok(match self.script.as_str() {
            "p2wpkh" => format!("wpkh({key})"),
            "p2sh-p2wpkh" => format!("sh(wpkh({key}))"),
            "p2pkh" => format!("pkh({key})"),
            "p2tr" => format!("tr({key})"),
            _ => return Err(Problem::Other),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "tpubDCdXCCt6F9BvmsPk8R6rmZLiFz6jYKcgSNEGvmV7U44XTBe46A6kHMCrRg45ZoiQ3aPCFWczELYvhq66vp2GXRLZEXaTTJ4XcZiT21Uvy92";

    #[test]
    fn a_standard_account_becomes_a_descriptor_with_its_origin() {
        let fp: Fingerprint = "12345678".parse().unwrap();
        let mut key: Xpub = KEY.parse().unwrap();
        key.depth = 3;
        key.child_number = ChildNumber::Hardened { index: 2 };
        for (script, environment, path, start) in [
            (
                "p2wpkh",
                "main",
                "84'/0'/2'",
                "wpkh([12345678/84'/0'/2']xpub",
            ),
            (
                "p2wpkh",
                "signet",
                "84'/1'/2'",
                "wpkh([12345678/84'/1'/2']tpub",
            ),
            (
                "p2sh-p2wpkh",
                "main",
                "49'/0'/2'",
                "sh(wpkh([12345678/49'/0'/2']xpub",
            ),
            ("p2pkh", "main", "44'/0'/2'", "pkh([12345678/44'/0'/2']xpub"),
            ("p2tr", "main", "86'/0'/2'", "tr([12345678/86'/0'/2']xpub"),
        ] {
            let account = Account::new(script, environment, " 2 ").unwrap();
            assert_eq!(account.path().to_string(), path);
            assert_eq!(account.network(), environment);
            let text = account.descriptor(fp, key).unwrap();
            assert!(text.starts_with(start), "{text}");
            assert!(text.contains("/<0;1>/*)"));
        }
        // A key of another account or depth never reaches the review.
        let account = Account::new("p2wpkh", "main", "1").unwrap();
        assert_eq!(account.descriptor(fp, key), Err(Problem::Other));
        key.child_number = ChildNumber::Hardened { index: 1 };
        key.depth = 4;
        assert_eq!(account.descriptor(fp, key), Err(Problem::Other));
    }

    #[test]
    fn only_a_plain_account_number_on_a_known_network_is_read() {
        for index in ["", "-1", "1/2", "0x1", "2147483648"] {
            assert!(Account::new("p2wpkh", "main", index).is_none(), "{index}");
        }
        assert!(Account::new("p2wpkh", "liquidv1", "0").is_none());
        assert!(Account::new("p2wsh", "main", "0").is_none());
    }
}
