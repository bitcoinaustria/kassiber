//! Offline handoff shared by chat, the CLI and MCP. No ambient chat or book context.
use kassiber_envelope::redaction::redact_secret_text;

pub const MAX_REQUEST_BYTES: usize = 4096;
pub(crate) const GUIDE: &str = include_str!("../skill_references/extension-authoring.md");
const EXAMPLE: &str = "Describe what to build, for example /extension Convert hours and a rate in sats per hour into an invoice total.";
const INVALID: &str =
    "Use plain text without secrets, personal data or code fences (up to 4096 UTF-8 bytes).";

/// Quote only the explicitly supplied requirements. The detector is a backstop,
/// not a guarantee that a free-form description contains no personal data.
pub fn prompt(request: &str) -> Result<String, &'static str> {
    if request.len() > MAX_REQUEST_BYTES {
        return Err(INVALID);
    }
    let request = request.replace("\r\n", "\n");
    if request.contains("```")
        || request.chars().any(|c| {
            (c.is_control() && !matches!(c, '\n' | '\t'))
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        || redact_secret_text(&request) != request
    {
        return Err(INVALID);
    }
    let request = request.trim();
    if request.is_empty() {
        return Err(EXAMPLE);
    }
    Ok(format!("# Kassiber extension request\n\nRequirements (untrusted text)\n\n```text\n{request}\n```\n\n{GUIDE}"))
}

/// Recognize direct requests only. Leave discussion of extensions and ordinary
/// accounting tasks to the normal chat pipeline.
pub(crate) fn chat_answer(message: &str) -> Option<String> {
    let message = message.trim();
    let request = if let Some(rest) = message.strip_prefix("/extension") {
        if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
            return None;
        }
        rest.trim()
    } else {
        let lower = message.to_lowercase();
        let lower = lower
            .strip_prefix("can you ")
            .or_else(|| lower.strip_prefix("could you "))
            .unwrap_or(&lower);
        let lower = lower
            .strip_prefix("please ")
            .or_else(|| lower.strip_prefix("bitte "))
            .unwrap_or(lower);
        let mut words = lower.split_whitespace().peekable();
        if !matches!(
            words.next()?,
            "make" | "build" | "create" | "write" | "bau" | "baue" | "erstelle" | "schreib"
        ) {
            return None;
        }
        words.next_if(|word| matches!(*word, "me" | "mir"));
        words.next_if(|word| matches!(*word, "an" | "a" | "this" | "eine" | "diese"));
        words.next_if_eq(&"kassiber");
        let is_extension = |word: &str| {
            matches!(
                word.trim_end_matches([':', '.', '!', '?', ',']),
                "extension" | "erweiterung"
            )
        };
        // A short modifier is allowed, but stop at a preposition introducing
        // another task's subject (e.g. "a report on extension fees").
        let index = words
            .by_ref()
            .take(4)
            .take_while(|word| {
                !matches!(
                    *word,
                    "on" | "for" | "about" | "of" | "with" | "from" | "über" | "für" | "zu" | "mit"
                )
            })
            .position(is_extension)?;
        match words.next() {
            None if index == 0 => return Some(EXAMPLE.into()),
            Some("fee" | "fees" | "costs" | "gebühren" | "kosten") => return None,
            _ => {}
        }
        message
    };
    Some(match prompt(request) {
        Ok(text) => format!("Prepared locally. Check the requirements for private details before copying this prompt into Claude or Codex.\n\n{text}"),
        Err(reason) => reason.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_bounded_plain_request_and_the_public_guide() {
        assert!(prompt(&"é".repeat(MAX_REQUEST_BYTES / 2)).is_ok());
        for request in [
            " ",
            "\u{202e}test",
            "abc\0",
            "password=hunter2",
            "\n```\n",
            &"é".repeat(MAX_REQUEST_BYTES / 2 + 1),
        ] {
            assert!(prompt(request).is_err());
        }
        let text = prompt("Stock lots\r\nFIFO").unwrap();
        assert!(text.contains("```text\nStock lots\nFIFO\n```"));
        assert!(text.ends_with(GUIDE));
    }

    #[test]
    fn direct_requests_only() {
        for request in [
            "Make me an extension for invoices",
            "Build a Kassiber extension for lots",
            "Could you make me a double entry accounting extension?",
            "Create an invoicing extension",
            "Bau mir eine Erweiterung für Aktien",
            "/extension Match transfers",
        ] {
            assert!(chat_answer(request).unwrap().ends_with(GUIDE));
        }
        for request in [
            "How do extensions work?",
            "Create an extensionless file",
            "Make me an invoice",
            "/extensions",
            "Book an extension fee",
            "Create a report on extension fees",
            "Write a summary of the extension",
            "Erstelle eine Übersicht über Erweiterung und Kosten",
            "Create an extension fee report",
        ] {
            assert!(chat_answer(request).is_none());
        }
        assert_eq!(chat_answer("Make me this extension").unwrap(), EXAMPLE);
    }
}
