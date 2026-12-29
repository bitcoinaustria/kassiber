//! Desktop workspace services use the same setup core as the CLI.
// Onboarding selects the new book. Keep this desktop-only action out of
// the service list used by AI dispatch.
pub const ONBOARDING_KIND: &str = "ui.onboarding.complete";

pub const KINDS: &[&str] = &[
    "ui.workspace.create",
    "ui.workspace.rename",
    "ui.workspace.delete",
];
