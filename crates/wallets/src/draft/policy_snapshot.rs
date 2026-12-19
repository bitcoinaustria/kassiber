//! Shared read model for a supported Bitcoin account. No descriptors, public
//! keys, paths, local names or device information. The desktop compiles this
//! same source for matching device-local observations to a fresh snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WalletPolicySnapshot {
    /// Stable within the book across renames, grouping and policy edits.
    pub account_id: String,
    /// Content version, compatible with historical signer receipts.
    pub policy_id: String,
    pub network: String,
    pub script_type: String,
    pub required: usize,
    /// Opaque account-scoped key IDs, in the order of the private signer roster.
    pub key_ids: Vec<String>,
}

impl WalletPolicySnapshot {
    pub fn applies(&self, account: &str, policy: &str, key: Option<&str>) -> bool {
        self.account_id == account
            && self.policy_id == policy
            && key.is_none_or(|id| self.key_ids.iter().any(|k| k == id))
    }
}
