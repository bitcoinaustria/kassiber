//! Offline extension host. A module is inert until a caller selects one
//! declared action with precisely the corresponding input scope.
pub use kassiber_extension_sdk as sdk;
use sdk::{Action, Input, Manifest, Reply, Request, Response, Scope, API};
use serde::Serialize;
use sha2::{Digest, Sha256};
mod engine;
pub mod grants;
mod portfolio;
pub mod registry;
pub mod ui;
pub mod worker;
pub use portfolio::Position;

pub type Result<T> = std::result::Result<T, &'static str>;
const MIB: usize = 1024 * 1024;
const MAX_MODULE: usize = 4 * MIB;
const TRAP: &str = "Extension trapped or exceeded its execution budget";
const ABI: &str = "Invalid extension ABI or memory range";
const INVALID: &str = "Invalid extension manifest";

pub struct Extension {
    module: Vec<u8>,
    manifest: Manifest,
    digest: String,
}

#[derive(Serialize)]
pub struct Inspection<'a> {
    pub sha256: &'a str,
    pub manifest: &'a Manifest,
    pub trust: &'static str,
}

#[derive(Serialize)]
pub struct Preview<'a> {
    pub extension: Inspection<'a>,
    pub action: &'a str,
    pub request_sha256: String,
    pub advisory_only: bool,
    pub positions: Vec<Position>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transactions: Option<Vec<portfolio::Draft>>,
    pub result: Response,
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn identifier(s: &str) -> bool {
    (1..=96).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn plain(s: &str, max: usize) -> bool {
    s.len() <= max
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn validate_manifest(manifest: &Manifest) -> Result<()> {
    if manifest.records.is_some() || manifest.actions.iter().any(|a| a.input == Scope::Journal) {
        return Err(INVALID);
    }
    if manifest.api != API
        || !identifier(&manifest.id)
        || !identifier(&manifest.version)
        || manifest.publisher.trim().is_empty()
        || !plain(&manifest.publisher, 128)
        || !(1..=64).contains(&manifest.actions.len())
    {
        return Err(INVALID);
    }
    let mut names = std::collections::HashSet::new();
    for a in &manifest.actions {
        ui::validate_page(a)?;
        let has_fields = !a.wallet_fields.is_empty();
        if (a.input == Scope::Wallet) != has_fields
            || a.wallet_fields
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != a.wallet_fields.len()
        {
            return Err(INVALID);
        }
        if a.outputs.contains(&sdk::Output::Append) && a.input != Scope::Journal {
            return Err(INVALID);
        }
        if a.outputs.contains(&sdk::Output::CryptoDraft)
            && (a.input != Scope::File || !a.outputs.contains(&sdk::Output::Portfolio))
        {
            return Err(INVALID);
        }
        if !identifier(&a.name)
            || !names.insert(&a.name)
            || !plain(&a.description, 512)
            || a.description.trim().is_empty()
            || a.outputs.is_empty()
            || a.outputs
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != a.outputs.len()
        {
            return Err(INVALID);
        }
    }
    Ok(())
}

impl Extension {
    /// Compile, inspect the embedded manifest and verify the ABI without
    /// instantiating or evaluating any guest code.
    pub fn validate(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_MODULE {
            return Err("Extension exceeds 4 MiB");
        }
        let section = worker::exchange(bytes, &[])?;
        if section.len() > 65536 {
            return Err(INVALID);
        }
        let manifest = serde_json::from_slice(&section).map_err(|_| INVALID)?;
        validate_manifest(&manifest)?;
        Ok(Self {
            module: bytes.to_vec(),
            manifest,
            digest: sha256(bytes),
        })
    }

    pub fn inspect(&self) -> Inspection<'_> {
        Inspection {
            sha256: &self.digest,
            manifest: &self.manifest,
            trust: "unreviewed third-party code",
        }
    }

    pub fn action(&self, name: &str, scope: Scope) -> Result<&Action> {
        self.manifest
            .actions
            .iter()
            .find(|a| a.name == name && a.input == scope)
            .ok_or("Unknown extension action or incorrect input scope")
    }

    pub fn run(&self, name: &str, input: Input) -> Result<Preview<'_>> {
        if matches!(input, Input::Wallet(_) | Input::Journal(_)) {
            return Err("Expected an explicit private data grant");
        }
        self.run_authorized(name, input)
    }

    fn run_authorized(&self, name: &str, input: Input) -> Result<Preview<'_>> {
        self.evaluate(name, input, &self.digest)
    }

    /// Only the operator can opt into a previous package's draft IDs.
    /// The source pin never changes the loaded code or reaches the worker.
    pub fn run_with_draft_source(
        &self,
        name: &str,
        input: Input,
        source: &str,
    ) -> Result<Preview<'_>> {
        if !registry::valid_pin(source) {
            return Err("Expected the original draft package's lowercase SHA-256");
        }
        if !matches!(input, Input::File(_))
            || !self
                .action(name, Scope::File)?
                .outputs
                .contains(&sdk::Output::CryptoDraft)
        {
            return Err("A draft source requires a crypto draft file action");
        }
        self.evaluate(name, input, source)
    }

    fn evaluate(&self, name: &str, input: Input, draft_source: &str) -> Result<Preview<'_>> {
        let action = self.action(name, input.scope())?;
        ui::validate_input(action, &input)?;
        let bytes = serde_json::to_vec(&Request {
            api: API,
            action: action.name.clone(),
            input,
        })
        .map_err(|_| ABI)?;
        if bytes.len() > 3 * MIB {
            return Err("Extension request exceeds 3 MiB");
        }
        let reply = worker::exchange(&self.module, &bytes)?;
        let result = serde_json::from_slice::<Reply>(&reply)
            .map_err(|_| "Malformed extension reply")?
            .map_err(|failure| match failure {
                sdk::Failure::InvalidInput => "Extension rejected input",
                sdk::Failure::Unsupported => "Extension does not support this input",
                sdk::Failure::Precision => "Extension refused excess precision",
                sdk::Failure::Overflow => "Extension refused an out-of-range amount",
            })?;
        let positions = portfolio::check(&self.manifest.id, action, &result)?;
        let transactions = action
            .outputs
            .contains(&sdk::Output::CryptoDraft)
            .then(|| portfolio::draft(&self.manifest, &self.digest, draft_source, &result))
            .transpose()?;
        Ok(Preview {
            extension: self.inspect(),
            action: &action.name,
            request_sha256: sha256(&bytes),
            advisory_only: true,
            positions,
            transactions,
            result,
        })
    }
}

#[cfg(test)]
mod tests;
