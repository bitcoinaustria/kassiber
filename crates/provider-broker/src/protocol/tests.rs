//! Ports of the protocol cases in `broker.test.ts`, `fast-mode.test.ts`,
//! `sensitive.test.ts` and `stateless.test.ts`.

use super::*;
use serde_json::json;

fn chat(provider: ProviderId, options: Value) -> ChatRequest {
    ChatRequest::new(
        provider,
        "default",
        vec![ChatMessage::new("user", "synthetic prompt")],
    )
    .with_options(options)
}

fn tool() -> BrokerToolDefinition {
    BrokerToolDefinition::new(
        "status",
        "Return the Kassiber book status.",
        r#"{"type":"object","properties":{},"additionalProperties":false}"#,
    )
    .unwrap()
}

#[test]
fn stamps_the_remote_tools_disabled_invariants_on_every_provider_status() {
    let status = provider_status(ProviderId::Claude, "Claude", ProviderState::Ready, "Ready.");
    assert_eq!(
        serde_json::to_string(&status).unwrap(),
        r#"{"provider":"claude","display_name":"Claude","privacy_posture":"remote","native_tools":"disabled","models":[],"state":"ready","message":"Ready."}"#
    );
    let named = status
        .with_executable("/Users/alice/.local/bin/claude")
        .with_version("2.1.0");
    assert_eq!(named.executable(), Some("claude"));
    let value = serde_json::to_value(&named).unwrap();
    assert_eq!(value["executable"], "claude");
    assert_eq!(value["version"], "2.1.0");
    // Windows separators too; a path ending in a separator keeps itself.
    let windows = provider_status(
        ProviderId::Copilot,
        "GitHub Copilot",
        ProviderState::Error,
        "x",
    )
    .with_executable(r"C:\Users\bob\bin\copilot.exe");
    assert_eq!(windows.executable(), Some("copilot.exe"));
    let trailing = provider_status(ProviderId::Codex, "Codex", ProviderState::Error, "x")
        .with_executable("/odd/");
    assert_eq!(trailing.executable(), Some("/odd/"));
}

#[test]
fn redacts_the_secret_itself_not_merely_its_label() {
    for (input, secrets) in [
        ("authorization: Bearer sk-secret-123", vec!["sk-secret-123"]),
        (r#"{"apiKey":"sk-live-abcdefgh"}"#, vec!["sk-live-abcdefgh"]),
        (
            "connect https://user:pa55word@example.com/v1 failed",
            vec!["pa55word"],
        ),
        (
            "token=ghp_abcdefghijklmnop rejected",
            vec!["ghp_abcdefghijklmnop"],
        ),
        (
            "cannot read /Users/alice/.config/opencode/auth.json",
            vec!["alice"],
        ),
    ] {
        let safe = safe_error_message(input);
        for secret in secrets {
            assert!(!safe.contains(secret), "{input} -> {safe}");
        }
    }
}

/// Every combination of label spelling, separator, scheme and quoting, with
/// text before and a JSON key after, keeps the credential out. The secret
/// has no vendor shape, so only the label and scheme rules can catch it.
#[test]
fn no_labelled_credential_survives_any_scheme_or_quoting() {
    let secret = "synthetic-credential-value";
    let labels = [
        "token",
        "\"token\"",
        "'apiKey'",
        "API_KEY",
        "authorization",
        "Authorization",
        "password",
        "secret",
        "passphrase",
        "bearer",
    ];
    let separators = [":", ": ", "=", " = ", ":\t"];
    let schemes = ["", "Bearer ", "bearer  ", "Basic ", "BASIC\t"];
    let quotes = [("", ""), ("\"", "\""), ("'", "'"), ("\"", ""), ("'", "")];
    let tails = [
        "",
        " end",
        ",\"password\": \"x\"}",
        "; next=1",
        " and more text",
    ];
    let mut checked = 0;
    for label in labels {
        for separator in separators {
            for scheme in schemes {
                for (open, close) in quotes {
                    for tail in tails {
                        // A quote around the scheme too: `"Bearer secret"`.
                        for wrapped in [false, true] {
                            let value = if wrapped {
                                format!("{open}{scheme}{secret}{close}")
                            } else {
                                format!("{scheme}{open}{secret}{close}")
                            };
                            let input = format!("failed: {{{label}{separator}{value}{tail}");
                            let safe = safe_error_message(&input);
                            assert!(!safe.contains(secret), "{input} -> {safe}");
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(checked, 10 * 5 * 5 * 5 * 5 * 2);
}

/// A scheme with no label before it, quoted or not.
#[test]
fn no_bare_scheme_credential_survives() {
    let secret = "synthetic-credential-value";
    for input in [
        format!("Bearer {secret}"),
        format!("got Basic {secret} back"),
        format!("bearer \"{secret}\""),
        format!("BEARER\t'{secret}',\"password\": \"x\""),
    ] {
        let safe = safe_error_message(&input);
        assert!(!safe.contains(secret), "{input} -> {safe}");
    }
}

#[test]
fn redaction_caps_the_message_at_400_utf16_units() {
    assert_eq!(safe_error_message(&"x".repeat(1000)).len(), 400);
    // 399 units, then a pair the cut would split: the pair goes (TypeScript
    // keeps its lone high surrogate, which Rust strings cannot hold).
    let text = format!("{}\u{1F600}tail", "y".repeat(399));
    assert_eq!(safe_error_message(&text), "y".repeat(399));
}

#[test]
fn error_events_hide_authentication_detail_behind_a_fixed_hint() {
    let line =
        |failure: &str| serde_json::to_string(&error_event(&BrokerFailure::new(failure))).unwrap();
    assert_eq!(
        line("Run `claude login` first: token=abc"),
        r#"{"type":"error","code":"authentication_required","message":"The provider requires authentication.","hint":"Run the provider's normal login command outside Kassiber."}"#
    );
    assert_eq!(
        line("Claude is not installed."),
        r#"{"type":"error","code":"missing_executable","message":"Claude is not installed."}"#
    );
    assert_eq!(
        line("boom at /home/carol/x"),
        r#"{"type":"error","code":"provider_error","message":"boom at ~/x"}"#
    );
}

#[test]
fn refuses_a_session_cursor_that_could_be_read_as_a_cli_flag() {
    for hostile in [
        json!("--dangerously-skip-permissions"),
        json!("-r"),
        json!("--mcp-config=/tmp/evil.json"),
        json!("--debug-file=/tmp/x"),
        json!("id with space"),
        json!("id;rm -rf /"),
        json!(""),
        json!("  "),
        json!("a".repeat(201)),
        json!(null),
        json!(42),
    ] {
        assert_eq!(safe_session_cursor(Some(&hostile)), None, "{hostile}");
    }
    assert_eq!(safe_session_cursor(None), None);
    assert_eq!(
        safe_session_cursor(Some(&json!("3146c223-ddaa-4e7a-b1ed-6940080a5a26"))).as_deref(),
        Some("3146c223-ddaa-4e7a-b1ed-6940080a5a26")
    );
    assert_eq!(
        safe_session_cursor(Some(&json!("  ses_01ABC.def:ghi-jkl  "))).as_deref(),
        Some("ses_01ABC.def:ghi-jkl")
    );
    assert_eq!(
        safe_session_cursor(Some(&json!("a".repeat(200)))).map(|cursor| cursor.len()),
        Some(200)
    );
}

#[test]
fn starts_only_the_requested_runtimes_and_refuses_unknown_names() {
    let scope = |request: Value| status_scope(request.as_object().unwrap());
    use ProviderId::*;
    assert_eq!(
        scope(json!({"command": "status"})).unwrap(),
        [Codex, Claude, OpenCode, Copilot]
    );
    assert_eq!(
        scope(json!({"command": "status", "provider": "copilot"})).unwrap(),
        [Copilot]
    );
    assert_eq!(
        scope(json!({"command": "status", "providers": ["claude", "opencode", "claude"]})).unwrap(),
        [Claude, OpenCode]
    );
    assert_eq!(
        scope(json!({"command": "status", "providers": []})).unwrap(),
        []
    );
    for bad in [
        json!({"command": "status", "providers": ["claude", "gemini"]}),
        json!({"command": "status", "providers": "codex"}),
        json!({"command": "status", "provider": "gemini"}),
        // A present null is given, and unknown.
        json!({"command": "status", "provider": null}),
        json!({"command": "status", "providers": null}),
        // `provider` wins even when `providers` is valid.
        json!({"command": "status", "provider": "x", "providers": ["codex"]}),
    ] {
        assert_eq!(scope(bad).unwrap_err().message(), "Unknown provider.");
    }
}

#[test]
fn sensitive_context_rejects_session_continuation_tools_and_malformed_options() {
    let selected = || {
        chat(
            ProviderId::Claude,
            json!({"sensitive_context": true, "reasoning_effort": "high"}),
        )
    };
    assert!(sensitive_context(&selected()).unwrap());
    assert!(!sensitive_context(&chat(ProviderId::Claude, json!({}))).unwrap());
    let resumed = chat(
        ProviderId::Claude,
        json!({"sensitive_context": true, "provider_session_id": "prior"}),
    );
    assert!(sensitive_context(&resumed).is_err());
    let mut with_tools = selected();
    with_tools.tools = vec![tool()];
    assert!(sensitive_context(&with_tools).is_err());
    assert_eq!(
        sensitive_context(&chat(
            ProviderId::Claude,
            json!({"sensitive_context": "true"})
        ))
        .unwrap_err()
        .message(),
        "Invalid sensitive context mode."
    );
    // An empty cursor is not a session to resume.
    let empty = chat(
        ProviderId::Claude,
        json!({"sensitive_context": true, "provider_session_id": ""}),
    );
    assert!(sensitive_context(&empty).unwrap());
}

#[test]
fn stateless_session_accepts_only_booleans_and_never_a_session_to_resume() {
    assert!(
        stateless_session(&chat(ProviderId::Codex, json!({"stateless_session": true}))).unwrap()
    );
    assert!(!stateless_session(&chat(ProviderId::Codex, json!({}))).unwrap());
    assert!(stateless_session(&chat(
        ProviderId::Codex,
        json!({"stateless_session": "yes"})
    ))
    .is_err());
    let resumed = chat(
        ProviderId::Codex,
        json!({"stateless_session": true, "provider_session_id": "prior"}),
    );
    assert!(stateless_session(&resumed)
        .unwrap_err()
        .message()
        .contains("cannot resume"));
    // Tools stay allowed.
    let mut with_tools = chat(ProviderId::Codex, json!({"stateless_session": true}));
    with_tools.tools = vec![tool()];
    assert!(stateless_session(&with_tools).unwrap());
}

#[test]
fn chat_requests_parse_as_the_daemon_writes_them() {
    let line = r#"{"command": "chat", "request_id": "daemon-chat", "provider": "claude", "model": "default", "messages": [{"role": "user", "content": "hi", "images": []}], "instructions": null, "tools": [{"name": "ui_reports_summary", "description": "Summary", "parameters": {"type": "object", "properties": {"z": {}, "a": {}}}, "read_only": true, "destructive": false}], "options": {"reasoning_effort": "high"}}"#;
    let request: ChatRequest = serde_json::from_str(line).unwrap();
    assert_eq!(request.provider, ProviderId::Claude);
    assert_eq!(request.instructions(), None);
    assert_eq!(request.option("reasoning_effort"), Some(&json!("high")));
    assert_eq!(request.option("missing"), None);
    assert_eq!(request.tools.len(), 1);
    // The schema keeps the daemon's key order.
    assert_eq!(
        serde_json::to_string(&request.tools).unwrap(),
        r#"[{"name":"ui_reports_summary","description":"Summary","parameters":{"type": "object", "properties": {"z": {}, "a": {}}},"read_only":true,"destructive":false}]"#
    );
    let without: ChatRequest = serde_json::from_str(
        r#"{"provider": "codex", "model": "m", "messages": [], "tools": null}"#,
    )
    .unwrap();
    assert!(without.tools.is_empty());
    assert!(serde_json::from_str::<ChatRequest>(
        r#"{"provider": "gemini", "model": "m", "messages": []}"#
    )
    .is_err());
}
