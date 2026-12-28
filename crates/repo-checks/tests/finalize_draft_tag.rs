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
if [[ $1 == */git/ref/tags/* ]]; then cat "$RUNNER_TEMP/remote-tag"; exit; fi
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
    kassiber_test_support::write_executable(
        &dir.join("git"),
        "#!/bin/bash\nset -eu\ntest \"$*\" = 'rev-parse refs/tags/v1.2.3'\necho approved\n",
    )
    .unwrap();
    fs::write(dir.join("remote-tag"), "approved\n").unwrap();
    fs::create_dir(dir.join("scripts")).unwrap();
    fs::write(
        dir.join("scripts/check-release-snapshot.sh"),
        include_str!("../../../scripts/check-release-snapshot.sh"),
    )
    .unwrap();
    fs::create_dir(dir.join("release")).unwrap();
    fs::write(dir.join("release/asset"), b"abc").unwrap();
    // The workflow records a compact jq snapshot in this exact field order.
    let snapshot = r#"[{"id":2,"name":"asset","size":3,"digest":"sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"}]"#;
    let assets: serde_json::Value = serde_json::from_str(snapshot).unwrap();
    fs::write(dir.join("release-assets.json"), format!("{snapshot}\n")).unwrap();
    let state = |tag: &str| {
        let release = serde_json::json!({
            "id":1, "assets":assets, "tag_name": tag, "draft": true, "prerelease": true, "body": "notes\n"
        });
        fs::write(dir.join("release.json"), release.to_string()).unwrap();
    };

    state(TAG);
    let written = run_step(dir, "Attach the signed manifest to the verified draft");
    assert!(written.status.success(), "{written:?}");
    assert_eq!(release(dir)["body"], "notes\nsigned\n");
    assert_eq!(release(dir)["tag_name"], TAG);
    // Even if the tag name and release ID are unchanged, the ref cannot move.
    fs::write(dir.join("remote-tag"), "replacement\n").unwrap();
    let replaced = run_step(dir, "Publish the verified draft");
    assert!(!replaced.status.success());
    assert_eq!(release(dir)["draft"], true);
    fs::write(dir.join("remote-tag"), "approved\n").unwrap();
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

/// Package managers do not ask the app what is on hold. Each publishing step
/// comes right after its own check, because a job can wait for approval while
/// the release is put on hold. The finalizer's macOS runner has Bash 3.2.
#[test]
fn a_release_on_hold_is_not_sent_to_package_managers() {
    const CHECK: &str = "Refuse a release on hold";
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let gh = "#!/bin/bash\njq -r \"${!#}\" \"$RELEASE\"\n";
    kassiber_test_support::write_executable(&dir.join("gh"), gh).unwrap();
    let mut scripts = Vec::new();
    for (workflow, guarded) in [
        (
            "finalize-signed-release.yml",
            &[
                "Inspect and download existing release assets",
                "Commit Homebrew tap update",
            ][..],
        ),
        (
            "publish-linux-channels.yml",
            &[
                "Download and verify release inputs",
                "Publish signed repository metadata in fail-closed order",
                "Commit and push both AUR packages",
                "Lock, validate, and push the flake",
            ][..],
        ),
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.github/workflows")
            .join(workflow);
        let parsed: Value = serde_yaml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        let mut found = Vec::new();
        for job in parsed["jobs"].as_mapping().unwrap().values() {
            for pair in job["steps"].as_sequence().unwrap().windows(2) {
                if pair[0]["name"].as_str() == Some(CHECK) {
                    found.push(pair[1]["name"].as_str().unwrap().to_owned());
                    scripts.push(pair[0]["run"].as_str().unwrap().to_owned());
                }
            }
        }
        assert_eq!(found, guarded, "{workflow}");
    }
    scripts.dedup();
    let [script] = &scripts[..] else {
        panic!("the checks differ: {scripts:?}")
    };
    for bash4 in [",,}", "^^}"] {
        assert!(!script.contains(bash4));
    }
    for (release, held) in [
        (r#"{"name":"v1.2.3 [Hold]"}"#, true),
        (r#"{"name":"v1.2.3"}"#, false),
        (r#"{"name":null}"#, false),
        // An answer that cannot be read does not count as "not on hold".
        ("[]", true),
    ] {
        fs::write(dir.join("release.json"), release).unwrap();
        let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
        let output = Command::new("/bin/bash")
            .args(["-e", "-c", script])
            .env("PATH", path)
            .env("RELEASE", dir.join("release.json"))
            .env("GITHUB_REPOSITORY", "owner/repo")
            .env("TAG", TAG)
            .output()
            .unwrap();
        assert_eq!(!output.status.success(), held, "{release}: {output:?}");
    }
}
