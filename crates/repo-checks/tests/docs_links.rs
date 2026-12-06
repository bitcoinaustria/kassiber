//! Every relative link in a tracked Markdown file resolves: to a tracked
//! file or directory, or to generated test data the lock pins, and a
//! `#fragment` into Markdown names one of its headings. A link to removed
//! code names the archive tag in plain text instead (for example
//! `scripts/x.py` at tag `archive/python-backend`).

use std::collections::{BTreeSet, HashMap};
use std::fs;

use kassiber_repo_checks::{locked_test_data, root, tracked_files};

/// GitHub's heading anchor: rendered text, lowercased, letters, digits,
/// `-` and `_` kept, spaces turned into `-`, everything else dropped.
fn slug(heading: &str) -> String {
    let mut text = String::new();
    let mut rest = heading.trim();
    // `[label](target)` renders as its label.
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find("](").map(|at| open + at) else {
            break;
        };
        let Some(end) = rest[close..].find(')').map(|at| close + at) else {
            break;
        };
        text.push_str(&rest[..open]);
        text.push_str(&rest[open + 1..close]);
        rest = &rest[end + 1..];
    }
    text.push_str(rest);
    let mut slug = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            slug.extend(ch.to_lowercase());
        } else if ch == ' ' {
            slug.push('-');
        }
    }
    slug
}

/// The anchors a Markdown file defines: its headings (with GitHub's `-1`,
/// `-2` suffixes for repeats) and explicit `<a id>`/`<a name>` targets.
fn anchors(text: &str) -> BTreeSet<String> {
    let mut anchors = BTreeSet::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let hashes = line.bytes().take_while(|&byte| byte == b'#').count();
        if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
            let base = slug(&line[hashes..]);
            let count = seen.entry(base.clone()).or_insert(0);
            anchors.insert(if *count == 0 {
                base.clone()
            } else {
                format!("{base}-{count}")
            });
            *count += 1;
        }
        for marker in ["<a id=\"", "<a name=\""] {
            let mut rest = line;
            while let Some(at) = rest.find(marker) {
                rest = &rest[at + marker.len()..];
                if let Some(end) = rest.find('"') {
                    anchors.insert(rest[..end].to_string());
                }
            }
        }
    }
    anchors
}

/// `](target)` links outside fenced code.
fn links(text: &str) -> Vec<(usize, String)> {
    let mut links = Vec::new();
    let mut fenced = false;
    for (number, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut rest = line;
        while let Some(at) = rest.find("](") {
            rest = &rest[at + 2..];
            let end = rest.find([')', ' ']).unwrap_or(rest.len());
            links.push((number + 1, rest[..end].to_string()));
            rest = &rest[end..];
        }
    }
    links
}

/// `base/../x` folded to a root-relative path, or `None` above the root.
fn normalize(base: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        base.split('/').filter(|part| !part.is_empty()).collect()
    };
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

#[test]
fn markdown_links_resolve() {
    let root = root();
    let tracked = tracked_files();
    let mut files: BTreeSet<String> = tracked.iter().cloned().collect();
    files.extend(locked_test_data());
    let directories: BTreeSet<String> = files
        .iter()
        .flat_map(|path| {
            let parts: Vec<&str> = path.split('/').collect();
            (1..parts.len()).map(move |end| parts[..end].join("/"))
        })
        .collect();
    let mut anchor_cache: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut broken = Vec::new();
    for doc in tracked.iter().filter(|path| path.ends_with(".md")) {
        let text = fs::read_to_string(root.join(doc)).expect("read Markdown");
        let dir = doc.rsplit_once('/').map_or("", |(dir, _)| dir);
        for (line, target) in links(&text) {
            if target.is_empty()
                || target.contains("://")
                || target.starts_with("mailto:")
                || target.starts_with('<')
            {
                continue;
            }
            let (path, fragment) = target.split_once('#').unwrap_or((&target, ""));
            let resolved = if path.is_empty() {
                Some(doc.clone())
            } else {
                normalize(dir, path)
            };
            let Some(resolved) = resolved
                .filter(|resolved| files.contains(resolved) || directories.contains(resolved))
            else {
                broken.push(format!(
                    "{doc}:{line}: {target} (no such tracked or locked path)"
                ));
                continue;
            };
            if fragment.is_empty() || !resolved.ends_with(".md") || !tracked.contains(&resolved) {
                continue;
            }
            let anchors = anchor_cache.entry(resolved.clone()).or_insert_with(|| {
                anchors(&fs::read_to_string(root.join(&resolved)).expect("read link target"))
            });
            if !anchors.contains(fragment) {
                broken.push(format!(
                    "{doc}:{line}: {target} (no heading with that anchor)"
                ));
            }
        }
    }
    assert!(
        broken.is_empty(),
        "{} broken Markdown link(s); point them at a tracked path, or name removed code and its archive tag in plain text:\n{}",
        broken.len(),
        broken.join("\n")
    );
}

#[test]
fn the_slug_follows_github() {
    assert_eq!(slug(" Desktop invoke contract"), "desktop-invoke-contract");
    assert_eq!(
        slug(" `wallet_kind` and [links](x.md)"),
        "wallet_kind-and-links"
    );
    assert_eq!(
        slug(" B notes: Touch ID hardware run"),
        "b-notes-touch-id-hardware-run"
    );
    assert_eq!(slug(" Österreich (AT)"), "österreich-at");
    let anchors = anchors("# A\n## A\n```\n# not a heading\n```\n<a id=\"pinned\"></a>\n");
    assert_eq!(
        anchors.into_iter().collect::<Vec<_>>(),
        ["a", "a-1", "pinned"]
    );
}

#[test]
fn the_check_sees_a_broken_link() {
    assert_eq!(
        links("see [x](../a.md#b) and [y](c)"),
        [(1, "../a.md#b".to_string()), (1, "c".to_string())]
    );
    assert_eq!(
        normalize("docs/reference", "../plan/x.md").as_deref(),
        Some("docs/plan/x.md")
    );
    assert_eq!(normalize("docs", "../../x.md"), None);
}
