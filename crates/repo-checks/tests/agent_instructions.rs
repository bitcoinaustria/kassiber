//! The agent instruction files: AGENTS.md files, their CLAUDE.md adapters,
//! skills and `.claude/commands`. Rules that a check can hold live in
//! tests like these, not in that prose.

use std::collections::BTreeSet;
use std::fs;

use kassiber_repo_checks::{locked_test_data, root, tracked_files};

fn agent_files(tracked: &[String]) -> Vec<&String> {
    tracked
        .iter()
        .filter(|path| {
            path.ends_with("AGENTS.md")
                || path.ends_with("CLAUDE.md")
                || (path.starts_with("skills/") && path.ends_with(".md"))
                || path.starts_with(".claude/commands/")
        })
        .collect()
}

#[test]
fn nested_agents_files_have_a_claude_adapter() {
    // Codex reads AGENTS.md; Claude Code reads the root AGENTS.md but needs a
    // CLAUDE.md beside a nested one, which loads when it works in that tree.
    let tracked = tracked_files();
    let set: BTreeSet<&str> = tracked.iter().map(String::as_str).collect();
    for path in &tracked {
        let Some(dir) = path
            .strip_suffix("AGENTS.md")
            .or_else(|| path.strip_suffix("CLAUDE.md"))
        else {
            continue;
        };
        if dir.is_empty() {
            continue;
        }
        let adapter = format!("{dir}CLAUDE.md");
        let agents = format!("{dir}AGENTS.md");
        assert!(
            set.contains(adapter.as_str()),
            "{agents} needs {adapter} containing `@AGENTS.md`"
        );
        assert!(
            set.contains(agents.as_str()),
            "{adapter} adapts a missing {agents}"
        );
        let text = fs::read_to_string(root().join(&adapter)).expect("adapter");
        assert_eq!(
            text.trim(),
            "@AGENTS.md",
            "{adapter} only imports AGENTS.md"
        );
    }
}

/// Top-level directories a backticked repository path starts with, plus the
/// crate- and skill-relative `src/` and `references/`.
const PATH_PREFIXES: [&str; 13] = [
    "crates/",
    "docs/",
    "scripts/",
    "tests/",
    "skills/",
    "dev/",
    "tax-engine/",
    "packaging/",
    "assets/",
    ".github/",
    "examples/",
    "src/",
    "references/",
];

/// Collapses `a/./b` and `a/x/../b`.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

#[test]
fn agent_files_name_paths_that_exist() {
    let tracked = tracked_files();
    let mut known: BTreeSet<String> = tracked.iter().cloned().collect();
    known.extend(locked_test_data());
    let directories: BTreeSet<String> = known
        .iter()
        .flat_map(|path| {
            let parts: Vec<&str> = path.split('/').collect();
            (1..parts.len()).map(move |end| parts[..end].join("/"))
        })
        .collect();
    let mut stale = Vec::new();
    for doc in agent_files(&tracked) {
        let text = fs::read_to_string(root().join(doc)).expect("read agent file");
        let dir = doc.rsplit_once('/').map_or("", |(dir, _)| dir);
        let mut fenced = false;
        for line in text.lines() {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
                continue;
            }
            if fenced {
                continue;
            }
            for (index, span) in line.split('`').enumerate() {
                let Some(token) = span.split_whitespace().next().filter(|_| index % 2 == 1) else {
                    continue;
                };
                if !PATH_PREFIXES.iter().any(|prefix| token.starts_with(prefix))
                    || token.contains(['*', '<', '>', '{', '}', '$'])
                    || token.contains("...")
                {
                    continue;
                }
                let path = token
                    .split(['#', ':'])
                    .next()
                    .unwrap()
                    .trim_end_matches('/');
                let found = [path.to_string(), normalize(&format!("{dir}/{path}"))]
                    .iter()
                    .any(|candidate| known.contains(candidate) || directories.contains(candidate));
                if !found {
                    stale.push(format!("{doc}: `{span}`"));
                }
            }
        }
    }
    assert!(
        stale.is_empty(),
        "agent instructions name paths that don't exist (give the full path from the repository root, \
         or drop the reference):\n{}",
        stale.join("\n")
    );
}
