#!/usr/bin/env bash
# Offline release rehearsal. Never use an inherited signing agent or repository.
set -euo pipefail
umask 077
if [[ ${1:-} != --isolated ]]; then
  tool=$(realpath "${1:-target/debug/kassiber-release}")
  test -x "$tool"
  scratch=$(mktemp -d)
  trap 'rm -rf -- "$scratch"' EXIT
  export HOME=$scratch
  unset SSH_AUTH_SOCK SSH_AGENT_PID
  ssh-agent -a "$scratch/agent" bash "$0" --isolated "$tool"
  exit
fi
test "$SSH_AUTH_SOCK" = "$HOME/agent"
tool=$2
snapshot_script=$(realpath "$(dirname "$0")/check-release-snapshot.sh")
d=$HOME
export KASSIBER_REPO_ROOT="$d"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_NO_REPLACE_OBJECTS=1
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_CONFIG_COUNT GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES
cd "$d"
mkdir -p packaging/release src
v=1.0.0-alpha.9
tag=v$v
pub=$d/packaging/release
policy=$pub/signing-policy.json
manifest="release/kassiber-$v-manifest.txt"
notes="release/kassiber-$v-notes.md"
source_file="release/kassiber-$v-source.json"
fail_test() {
  local name=$1
  shift
  if "$@" >"$d/refusal.out" 2>&1; then echo "UNEXPECTED PASS $name"; exit 1; fi
  grep -q '"ok": false' "$d/refusal.out" || { cat "$d/refusal.out"; exit 1; }
  printf 'rejected %s\n' "$name"
}
for key in alpha beta outsider; do
  ssh-keygen -q -t ed25519 -N '' -C "$key" -f "$d/$key"
  ssh-add -q "$d/$key"
  unlink "$d/$key"
  cp "$d/$key.pub" "$pub/$key.pub"
done
for key in alpha beta; do
  printf 'release@kassiber namespaces="kassiber-release" %s\n' "$(cat "$key.pub")" >> "$pub/allowed_signers"
  jq -n --arg name "$key" --arg public_key "$(cut -d' ' -f1,2 "$key.pub")" --arg fp "$(ssh-keygen -lf "$key.pub"|awk '{print $2}')" '{name:$name,public_key:$public_key,fingerprint:$fp,last_version:null}'
done | jq -s '{schema_version:3, enabled:true, namespace:"kassiber-release",principal:"release@kassiber",allowed_signers_path:"packaging/release/allowed_signers",signers:.}' > "$policy"
"$tool" manifest policy --policy "$policy" --require-enabled > /dev/null
jq -r '.signers[]|select(.last_version == null) | "release@kassiber namespaces=\"git\" "+.public_key' "$policy" > "$d/git_signers"
git init -q -b main --object-format=sha1 src
cd src
git config user.name 'Disposable operator'
git config user.email 'release@example.invalid'
git config gpg.format ssh
git config gpg.ssh.allowedSignersFile "$d/git_signers"
printf '## %s\n\n### Upgrade warning\n\n- Back up before opening an older book.\n\n### Breaking changes\n\n- Back up first.\n\n### Fixed\n\n- A test change.\n' "$v" > CHANGELOG.md
git add CHANGELOG.md
git commit -qm 'Synthetic source for verification'
approved=$(git rev-parse HEAD)
sign_tag() { git -c user.signingkey="key::$(cut -d' ' -f1,2 "$d/$1.pub")" tag -s -m "$2" "$3" "$approved"; }
sign_tag alpha "Approve $tag" "$tag"
oid=$(git rev-parse "refs/tags/$tag")
git verify-tag "$oid"
printf 'Tag object is %s, approved commit is %s\n' "$oid" "$approved"

mkdir release
identity=(--version "$v" --commit "$approved" --tag-object "$oid" --policy "$policy")
check_source() { "$tool" manifest source "${identity[@]}" --verify-dir release; }
"$tool" manifest source "${identity[@]}" --write-dir release
"$tool" manifest source "${identity[@]}" --check-dir release
test "$(git hash-object -t tag "release/kassiber-$v-tag.txt")" = "$oid"
test "$(jq -r .tree "$source_file")" = "$(git rev-parse 'HEAD^{tree}')"
"$tool" release-notes --changelog CHANGELOG.md --version "$tag" --channel prerelease --output "$notes"
for file in kassiber-cli-linux-x64.{deb,rpm,tar.gz} kassiber-cli-macos-arm64.tar.gz \
  kassiber-cli-windows-x64.zip kassiber-linux-x64.{AppImage,deb,rpm} \
  kassiber-macos-arm64.{app.zip,dmg} kassiber-proof-programs.tar.gz kassiber-windows-x64.{exe,msi}; do
  printf 'synthetic %s\n' "$file" > "release/$file"
done
generate() { "$tool" manifest generate --release-dir release --version "$v"; }
sign() {
  "$tool" manifest sign --manifest "$manifest" --public-key "$pub/$1.pub" --policy "$policy" \
    --commit "$approved" --tag-object "$oid" --channel prerelease --overwrite
}
generate
sign alpha
args=(--manifest "$manifest" --signature "$manifest.sig" --policy "$policy")
verify_set() { "$tool" manifest verify-release --release-dir release "${args[@]}"; }
readback() { "$tool" manifest check-notes --notes "$1" --version "$v" --policy "$policy" --release-dir release; }
verify_set
check_source
"$tool" manifest announce "${args[@]}" --notes "$notes" --output body.md
readback body.md
sed 's/$/\r/' body.md > crlf.md
readback crlf.md
# Exercise the exact publication readback, including the final remote ref lookup.
# The fake gh only understands this synthetic repository and never calls a network.
mkdir -p packaging
ln -s "$pub" packaging/release
export GITHUB_REPOSITORY=example/disposable RUNNER_TEMP="$d" KASSIBER_RELEASE_TOOL="$tool"
gh() {
  case "$*" in
    "api repos/example/disposable/releases/71") cat "$HOME/remote.json" ;;
    "api repos/example/disposable/git/ref/tags/v1.0.0-alpha.9 --jq .object.sha") cat "$HOME/remote-tag" ;;
    *) return 1 ;;
  esac
}
export -f gh
printf '%s\n' "$oid" > "$d/remote-tag"
for f in release/*; do
  jq -n --arg name "${f##*/}" --arg digest "sha256:$(shasum -a 256 "$f" | awk '{print $1}')" \
    '{name:$name,size:5,digest:$digest}'
done | jq -sc 'sort_by(.name) | to_entries | map({id:(.key+1),name:.value.name,size:.value.size,digest:.value.digest})' > release-assets.json
jq -n --arg tag "$tag" --rawfile body body.md --slurpfile assets release-assets.json \
  '{id:71,tag_name:$tag,draft:true,prerelease:true,body:$body,assets:$assets[0]}' > "$d/remote.json"
before_announce() { bash "$snapshot_script" "$tag" 71 true true before-announce; }
before_announce
cp "$notes" hold
printf 'local drift' >> "$notes"
if before_announce >/dev/null 2>&1; then echo 'accepted local asset drift'; exit 1; fi
echo 'rejected local asset drift'
mv hold "$notes"
snapshot() { bash "$snapshot_script" "$tag" 71 true true; }
snapshot
cp "$d/remote.json" baseline
for mutation in '.id=72' '.assets[0].id=2' '.body+="x"' '.prerelease=false' '.draft=false' '.tag_name="other"'; do
  jq "$mutation" baseline > "$d/remote.json"
  if snapshot >/dev/null 2>&1; then echo "accepted $mutation"; exit 1; fi
  echo "rejected snapshot $mutation"
done
cp baseline "$d/remote.json"
printf '%s\n' "$approved" > "$d/remote-tag"
if snapshot >/dev/null 2>&1; then echo 'accepted remote tag substitution'; exit 1; fi
echo 'rejected remote tag substitution'
printf '%s\n' "$oid" > "$d/remote-tag"
snapshot
if [[ -n ${ALPHA8_TOOL:-} ]]; then
  "$ALPHA8_TOOL" manifest check-notes --notes body.md --version "$v" --public-key "$pub/alpha.pub" \
    --fingerprint "$(jq -r '.signers[0].fingerprint' "$policy")"
fi
sed 's/Back up first/Skip backup/' body.md > edited.md
fail_test altered-notes readback edited.md
sed '/^<details>/a Extra instructions' body.md > wrapper.md
fail_test wrapper readback wrapper.md
# OpenSSH accepts a signature followed by extra text. Publication must not,
# even if the embedded and detached copies have both been edited.
cp "$manifest.sig" original.sig
printf 'Extra instructions\n' >> "$manifest.sig"
sed '/^-----END SSH SIGNATURE-----$/a Extra instructions' body.md > trailing.md
fail_test signature-suffix readback trailing.md
fail_test detached-suffix check_source
mv original.sig "$manifest.sig"
cat body.md body.md > twice.md
fail_test duplicate readback twice.md
printf '\n' >> crlf.md
fail_test extra-newline readback crlf.md
fail_test substituted-draft "$tool" manifest announce "${args[@]}" --notes edited.md --output rejected.md
for f in "$notes" "$source_file" "release/kassiber-$v-tag.txt" release/kassiber-linux-x64.deb release/kassiber-proof-programs.tar.gz; do
 mv "$f" hold
 fail_test "missing-$f" verify_set
 printf 'substitute' > "$f"
 fail_test "changed-$f" verify_set
 mv hold "$f"
done
touch release/unexpected
fail_test unexpected-file verify_set
generate
fail_test listed-extra sign alpha
unlink release/unexpected

mv release/kassiber-windows-x64.msi hold
generate
fail_test incomplete-manifest sign alpha
mv hold release/kassiber-windows-x64.msi
cp "$notes" hold
echo '- Unreviewed edit' >> "$notes"
generate
fail_test unreviewed-notes sign alpha
mv hold "$notes"
cp "$source_file" hold
for field in version repository tag commit tree tag_object schema_version; do
  jq --arg field "$field" '.[$field]="other"' hold > "$source_file"
  generate
  fail_test "wrong-$field" sign alpha
done
mv hold "$source_file"
generate
verify_set
check_source
fail_test wrong-key sign beta
fail_test outsider sign outsider
mv "$manifest.sig" first.sig
ssh-keygen -Y sign -U -f "$pub/beta.pub" -n kassiber-release "$manifest"
verify_set
fail_test different-embedded-pair readback body.md
fail_test different-tag-signer check_source
mv first.sig "$manifest.sig"
git commit -qm 'Other checkout' --allow-empty
mkdir wrong
fail_test wrong-checkout "$tool" manifest source "${identity[@]}" --write-dir wrong
fail_test wrong-commit "$tool" manifest source --commit "$(git rev-parse HEAD)" --version "$v" --tag-object "$oid" --policy "$policy"
git checkout -q --detach "$approved"
check_current() {
  "$tool" manifest source --version "$v" --commit "$approved" --tag-object "$(git rev-parse "refs/tags/$tag")" --policy "$policy" "$@"
}
git update-ref -d "refs/tags/$tag"
git tag -a -m plain "$tag" "$approved"
fail_test unsigned-tag check_current
git update-ref -d "refs/tags/$tag"
sign_tag outsider Unlisted "$tag"
fail_test unauthorized-tag check_current
sign_tag alpha WrongName different
git update-ref "refs/tags/$tag" "$(git rev-parse refs/tags/different)"
fail_test internal-tag-name check_current
for key in alpha beta; do
  git update-ref -d "refs/tags/$tag"
  sign_tag "$key" 'Different annotation, same commit' "$tag"
  git verify-tag "$tag"
  check_current
  fail_test "replaced-tag-$key" check_source
  fail_test "replaced-source-$key" check_current --verify-dir release
done
git update-ref "refs/tags/$tag" "$oid"
check_source
jq '.signers[0].last_version="1.0.0-alpha.8"' "$policy" > retired.json
tail -1 "$pub/allowed_signers" > remaining
cp remaining "$pub/allowed_signers"
cp retired.json "$policy"
"$tool" manifest policy --policy "$policy" --require-enabled >/dev/null
fail_test retired-signer verify_set
grep -q 'retired' "$d/refusal.out"

fail_test retired-tag check_current
jq 'del(.signers[0])' "$policy" > revoked.json
cp revoked.json "$policy"
"$tool" manifest policy --policy "$policy" --require-enabled
fail_test revoked-manifest verify_set
fail_test revoked-tag check_current

# A second active signer can issue a complete, internally consistent release.
git update-ref -d "refs/tags/$tag"
sign_tag beta 'Approve with remaining authorized key' "$tag"
oid=$(git rev-parse "refs/tags/$tag")
mv "$source_file" previous.json
mv "release/kassiber-$v-tag.txt" previous.tag
check_current --write-dir release
generate
sign beta
verify_set
check_current --verify-dir release
"$tool" manifest announce "${args[@]}" --notes "$notes" --output beta.md
readback beta.md > result.json
test "$(jq -r .signer_fingerprint result.json)" = "$(jq -r '.signers[0].fingerprint' "$policy")"
fail_test previous-signer readback body.md
echo 'Release rehearsal passed with disposable keys and synthetic packages.'
