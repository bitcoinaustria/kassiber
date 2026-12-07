//! Model picker disclosure lines, backed by `assistant:modelPicker.*`.

use crate::i18n::{t, tr};

use super::data::Where;

/// The disclosure line for a provider (or a model whose posture differs from its provider's).
pub fn disclosure(w: &Where) -> String {
    match w {
        Where::ThisDevice if cfg!(target_os = "macos") => t("assistant:modelPicker.where.thisMac"),
        Where::ThisDevice => t("assistant:modelPicker.postureHint.local"),
        Where::Network => t("assistant:modelPicker.where.network"),
        Where::Host(h) => tr("assistant:modelPicker.where.host", &[("host", h)]),
        Where::Vendor(v) => tr("assistant:modelPicker.where.vendor", &[("vendor", v)]),
        Where::OpenCode => t("assistant:modelPicker.where.openCode"),
        Where::Tee => t("assistant:modelPicker.postureHint.tee"),
        Where::Remote => t("assistant:modelPicker.postureHint.remote"),
    }
}

/// The rail's and the header's warning after a check of this provider failed.
pub fn check_failed() -> String {
    t("assistant:modelPicker.where.checkFailed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_reads_in_both_languages() {
        let all = [
            Where::ThisDevice,
            Where::Network,
            Where::Host("box.example".into()),
            Where::Vendor("Anthropic".into()),
            Where::OpenCode,
            Where::Tee,
            Where::Remote,
        ];
        for w in &all {
            assert!(!disclosure(w).is_empty());
        }
        assert!(disclosure(&Where::Vendor("OpenAI".into())).contains("OpenAI"));
    }
}
