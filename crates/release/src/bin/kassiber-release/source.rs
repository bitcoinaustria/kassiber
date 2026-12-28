//! Local Git plumbing for operators and CI. Never invoked by an update check.
use kassiber_release::provenance::{invalid, oid, Source, MAX_TAG};
use kassiber_release::signers::TrustedKeys;
use kassiber_release::Result;
use std::process::Command;

fn git(args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args(args)
        .output()
        .map_err(|_| invalid("Cannot run Git"))?;
    if !output.status.success() {
        return Err(invalid(
            "Release Git object missing or invalid in the local checkout",
        ));
    }
    Ok(output.stdout)
}
fn line(args: &[&str]) -> Result<String> {
    String::from_utf8(git(args)?)
        .map(|s| s.trim_end_matches(['\r', '\n']).to_owned())
        .map_err(|_| invalid("Invalid Git output"))
}

pub fn read(
    version: &str,
    commit: &str,
    tag_object: &str,
    keys: &TrustedKeys,
    build: bool,
) -> Result<Source> {
    oid(commit)?;
    oid(tag_object)?;
    let version = version.strip_prefix('v').unwrap_or(version);
    if version.starts_with('v') || kassiber_release::version::parse_version(version).is_none() {
        return Err(invalid("Invalid release version"));
    }
    let tag = format!("refs/tags/v{version}");
    if line(&["rev-parse", "--verify", &tag])? != tag_object
        || line(&["cat-file", "-t", tag_object])? != "tag"
        || line(&["cat-file", "-t", commit])? != "commit"
        || line(&["cat-file", "-s", tag_object])?
            .parse::<u64>()
            .unwrap_or(u64::MAX)
            > MAX_TAG
        || (build && line(&["rev-parse", "--verify", "HEAD"])? != commit)
    {
        return Err(invalid(
            "Tag object or build checkout differs from the approved full IDs",
        ));
    }
    let tree = line(&["rev-parse", "--verify", &format!("{commit}^{{tree}}")])?;
    let raw = git(&["cat-file", "tag", tag_object])?;
    Source::from_git(version, commit, tag_object, &tree, raw, keys)
}

pub fn reviewed_notes(source: &Source, channel: &str) -> Result<String> {
    let changelog = line(&[
        "cat-file",
        "blob",
        &format!("{}:CHANGELOG.md", source.commit),
    ])?;
    let body = crate::notes::extract_notes(&changelog.replace("\r\n", "\n"), &source.version)
        .map_err(|e| invalid(&e))?;
    crate::notes::distribution_notes(&body, &source.version, channel).map_err(|e| invalid(&e))
}
