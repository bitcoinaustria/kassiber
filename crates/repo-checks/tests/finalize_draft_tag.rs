//! The finalizer's two writes to a release, run for real against a local `gh`
//! that keeps one release and, like GitHub, turns a draft into an untagged one
//! when a write does not name its tag (alpha.5 and alpha.7 stopped there).
#![cfg(unix)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_yaml::Value;

const TAG: &str = "v1.2.3";

const GH: &str = r#"#!/bin/bash
set -euo pipefail
shift # api
patch='{}' method=GET filter=.
while [ $# -gt 0 ]; do
  case "$1" in
    -X) method="$2"; shift ;;
    --jq) filter="$2"; shift ;;
    --input) patch="$(cat)"; shift ;;
    -f) patch="$(jq --arg v "${2#*=}" ". + {\"${2%%=*}\": \$v}" <<< "$patch")"; shift ;;
    -F) patch="$(jq --argjson v "${2#*=}" ". + {\"${2%%=*}\": \$v}" <<< "$patch")"; shift ;;
  esac
  shift
done
if [ "$method" = PATCH ]; then
  jq --argjson patch "$patch" \
    'if .draft and ($patch | has("tag_name") | not) then .tag_name = "untagged-0" else . end | . + $patch' \
    "$RELEASE" > "$RELEASE.new"
  mv "$RELEASE.new" "$RELEASE"
fi
jq -r "$filter" "$RELEASE"
"#;

const RELEASE_TOOL: &str = r#"#!/bin/bash
set -euo pipefail
[ "$2" = announce ] || exit 0
while [ $# -gt 0 ]; do
  case "$1" in --notes) notes="$2" ;; --output) output="$2" ;; esac
  shift
done
{ grep -v '^signed$' "$notes" || true; echo signed; } > "$output"
"#;

fn run_step(dir: &Path, name: &str) -> Output {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.github/workflows/finalize-signed-release.yml");
    let workflow: Value = serde_yaml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let step = workflow["jobs"]["finalize"]["steps"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|step| step["name"].as_str() == Some(name))
        .unwrap_or_else(|| panic!("no step {name}"))
        .clone();
    let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
    let mut command = Command::new("/bin/bash");
    command
        .args(["-e", "-c", step["run"].as_str().unwrap()])
        .current_dir(dir)
        .env("PATH", path)
        .env("RELEASE", dir.join("release.json"))
        .env("RUNNER_TEMP", dir)
        .env("KASSIBER_RELEASE_TOOL", dir.join("release-tool"))
        .env("GITHUB_REPOSITORY", "owner/repo");
    // Only what the step itself declares, so a missing variable fails here too.
    for key in step["env"].as_mapping().unwrap().keys() {
        let key = key.as_str().unwrap();
        let value = match key {
            "RELEASE_TAG_NAME" => TAG,
            "RELEASE_IS_PRERELEASE" => "true",
            _ => "1",
        };
        command.env(key, value);
    }
    command.output().unwrap()
}

fn release(dir: &Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(dir.join("release.json")).unwrap()).unwrap()
}

#[test]
fn a_signed_draft_is_published_under_its_tag() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    for (name, script) in [("gh", GH), ("release-tool", RELEASE_TOOL)] {
        kassiber_test_support::write_executable(&dir.join(name), script).unwrap();
    }
    let state = |tag: &str| {
        let release = serde_json::json!({
            "tag_name": tag, "draft": true, "prerelease": true, "body": "notes\n"
        });
        fs::write(dir.join("release.json"), release.to_string()).unwrap();
    };

    state(TAG);
    let written = run_step(dir, "Attach the signed manifest to the release notes");
    assert!(written.status.success(), "{written:?}");
    assert_eq!(release(dir)["body"], "notes\nsigned\n");
    assert_eq!(release(dir)["tag_name"], TAG);
    let published = run_step(dir, "Publish the verified draft");
    assert!(published.status.success(), "{published:?}");
    assert_eq!(release(dir)["draft"], false);
    assert_eq!(release(dir)["tag_name"], TAG);

    // A draft that lost its tag stays a draft and says why.
    state("untagged-0");
    let refused = run_step(dir, "Publish the verified draft");
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("no longer carries v1.2.3"));
    assert_eq!(release(dir)["draft"], true);
}
