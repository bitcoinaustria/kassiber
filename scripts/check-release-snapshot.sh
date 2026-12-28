#!/usr/bin/env bash
# Called immediately before publication and again before downstream promotion.
set -euo pipefail
tag=$1
release_id=$2
draft=$3
prerelease=$4
# During the first check the draft can still be plain reviewed notes.
# Bind GitHub's exact asset list to the bytes verified locally, including
# the manifest and detached signature. Subsequent checks compare the list.
if [ "${5:-}" = before-announce ]; then
  test "$draft" = true
  assets=(release/*)
  test "$(jq length release-assets.json)" = "${#assets[@]}"
  for file in "${assets[@]}"; do
    hash=$(shasum -a 256 "$file" | awk '{print $1}')
    jq -e --arg name "${file##*/}" --arg digest "sha256:$hash" \
      '[.[] | select(.name == $name and .digest == $digest)] | length == 1' release-assets.json >/dev/null
  done
fi
snapshot=$RUNNER_TEMP/release-snapshot.json
gh api "repos/$GITHUB_REPOSITORY/releases/$release_id" > "$snapshot"
jq -e --arg tag "$tag" --arg id "$release_id" --argjson draft "$draft" --argjson pre "$prerelease" \
  '.tag_name == $tag and (.id|tostring) == $id and .draft == $draft and .prerelease == $pre' "$snapshot" >/dev/null || {
  echo "Release $release_id no longer carries $tag with the expected publication state." >&2
  exit 1
}
jq -c '[.assets[] | {id, name, size, digest}] | sort_by(.name)' "$snapshot" > current-assets.json
cmp release-assets.json current-assets.json
jq -j '.body // ""' "$snapshot" > "$RUNNER_TEMP/notes-published.md"
if [ "${5:-}" != before-announce ]; then
  "$KASSIBER_RELEASE_TOOL" manifest check-notes --release-dir release \
    --notes "$RUNNER_TEMP/notes-published.md" --version "$tag" --policy packaging/release/signing-policy.json
fi
test "$(gh api "repos/$GITHUB_REPOSITORY/git/ref/tags/$tag" --jq .object.sha)" = "$(git rev-parse "refs/tags/$tag")"
