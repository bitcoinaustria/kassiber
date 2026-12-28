# Release Signing

For local Apple signing and automated notarization, follow the
[macOS release runbook](macos-release.md). Build workflows stage drafts;
final publication requires both macOS validation and the SSH signature policy
below.

Kassiber follows Sparrow's release-verification shape: one versioned SHA-256
manifest covers every downloadable artifact, and one detached signature
authenticates that manifest. The signature is an OpenSSH signature
(`ssh-keygen -Y sign`) in the `kassiber-release` namespace. The signed manifest
header also binds the semantic version because Kassiber's installer
filenames deliberately omit it, so an old signed manifest cannot be renamed
into a newer release.

Kassiber verifies the announcement and release notes before displaying them.
It checks the package against the same manifest after a download.
Apple notarization and Windows
Authenticode satisfy their operating systems' execution policies.

It is also separate from the Linux archive key. PR #465's APT/DNF publisher
keeps a time-bounded OpenPGP archive signing key in the protected packaging
environment because package managers require OpenPGP there. That key never
authenticates a release manifest: the verifier accepts only the pinned SSH keys.
The channel workflow also refuses an archive key if any primary key or subkey
that GnuPG can export in SSH form is the same key material as a release key,
retired ones included.

## Release signers

From Alpha.9, every active policy key may sign both an annotated Git tag
(namespace `git`) and a manifest (namespace `kassiber-release`). One operator
makes both approvals with the same key. The verifier compares the actual
signing fingerprints. The key must already be trusted by the previous client.
Use the original key for Alpha.9 so Alpha.8 clients can verify it. Each
operator keeps their own key.

| Signer | Fingerprint | Public key | Signs releases |
| --- | --- | --- | --- |
| `kassiber-release` | `SHA256:UzYeHzOEIbanmYDAylIaGhI6dGFvhNOkszPXwUgzo9M` | [`kassiber-release.pub`](../../packaging/release/kassiber-release.pub) | all since the first signed one |
| `hasch` | `SHA256:ZsFuh9NJvT4wFU8QI2rRi05MspaPE404dJvgqQEyxjg` | [`hasch.pub`](../../packaging/release/hasch.pub) | after the first release that ships this key |

All keys are Ed25519 (`ssh-ed25519`) or hardware-backed Ed25519
(`sk-ssh-ed25519@openssh.com`), used with principal `release@kassiber` and
namespace `kassiber-release`. [`allowed_signers`](../../packaging/release/allowed_signers)
lists the active keys in OpenSSH's format.

The full SHA256 fingerprint is the root of trust. A key comment, email
address, short fingerprint, or key file shipped with a download is not.
Compare the fingerprint in this repository with the Kassiber website and at
least one independently controlled Bitcoin Austria channel before trusting it.

[`packaging/release/signing-policy.json`](../../packaging/release/signing-policy.json)
is the code-reviewed policy. The publication workflows load it, and every
build carries the same file, so the update check, `verify-download` and the
workflows trust the same keys. It lists each signer's `name`, `public_key`,
`fingerprint` and `last_version` (`null` while active). The loader rejects the
policy unless every key hashes to its fingerprint, `<name>.pub` holds the same
key, and `allowed_signers` lists exactly the active keys in the policy's order,
each with only `namespaces="kassiber-release"` and no other options.

## Key custody

`kassiber-release` is a dedicated Ed25519 key held in the owner's Bitwarden
vault and used only through the Bitwarden SSH agent, which asks for approval on
every signature. The private key never exists as a file on disk. Never export
it, and never give it to CI, a workflow secret, or another agent. Release
workflows receive only the public key.

Every other signer keeps a key of their own the same way, or on a FIDO2
security key (preferred). Any one key can sign a release that users accept, so
the least protected key sets the security of all releases: add only signers who
need to publish.

### Accepted residual risk (owner decision, 2026-09-30)

The owner accepted this custody model on 2026-09-30 instead of an offline
OpenPGP primary key. The key is not offline. Anyone who controls the unlocked
vault account, or the unlocked workstation while the agent is running, can
sign a manifest that users and the finalizer will accept as a genuine release.
The mitigations are:

- per-use approval in the Bitwarden SSH agent;
- a short vault timeout;
- a hardware second factor on the vault account.

The draft-only publication path, exact asset-set checks, and Developer ID
checks still limit what a forged manifest can publish through Kassiber's own
workflows. They do not help users who verify a forged manifest obtained
elsewhere. Moving to a hardware-backed key (below) removes the dependence on
vault and workstation integrity.

## Approving the proof programs

The `kassiber-release` key, and no other signer, also approves the programs of
[Kassiber Proof](kassiber-proof.md#who-approved-it), before a release is built:
the signature is built into every package. It has a namespace of its own,
`kassiber-proof`, so it cannot stand in for a release manifest or the other way
round.

A new signature is needed only when the list
`crates/kassiber-verify/data/programs-v1.txt` changes. First
[rebuild the programs](kassiber-proof.md#building) and compare them with the
list. Then sign it on the signing workstation and commit the result:

```bash
ssh-keygen -Y sign -n kassiber-proof -U -f ~/.ssh/kassiber-release.pub \
  crates/kassiber-verify/data/programs-v1.txt
crates/kassiber-proof/guests/check-signature.sh
```

The packaging workflow publishes nothing without it. Approval covers the
programs and the known blocks for good: proofs made with them stay approved in
later releases. It says nothing about which application made a particular
report, or about its private data.

## Creating a signed release

Two Bitwarden approvals cover a normal release. Platform signing and
notarization remain separate. Use the reviewed release tool and policy from
protected main. Work in a full, clean Git clone. Check the version and
changelog at the approved commit. Keep the two full IDs below in your release
record outside the draft. Never recover the expected IDs from the draft when
signing. A new annotation changes the tag object even at the same commit.

### 1. Approve the revision

Set `commit` to the independently reviewed 40-character commit ID on main.
The following example assumes a prerelease and the original public key.
Git uses per-command SSH settings and the public key in the agent.
Ordinary commits, development branches and historical tags need no changes.

```bash
set -euo pipefail
export SSH_AUTH_SOCK="$HOME/.bitwarden-ssh-agent.sock"
ssh-add -l -E sha256
cargo build --locked --release -p kassiber-release --no-default-features
tool=target/release/kassiber-release
policy=packaging/release/signing-policy.json
key=packaging/release/kassiber-release.pub
tag=v1.0.0-alpha.9
version=${tag#v}
git merge-base --is-ancestor "$commit" origin/main
git -c gpg.format=ssh -c user.signingkey="key::$(cut -d' ' -f1,2 "$key")" \
  tag -s -m "Kassiber $tag" "$tag" "$commit"
object=$(git rev-parse "refs/tags/$tag")
"$tool" manifest source --policy "$policy" --version "$version" \
  --commit "$commit" --tag-object "$object"
printf '%s %s %s\n' "$tag" "$commit" "$object"
```

Record and check the output before `git push origin "refs/tags/$tag"`.
A tag push builds a prerelease draft. The build jobs pin the verified commit
and tree. Keep the two source assets and notes with the packages during
[macOS notarization](macos-release.md#each-release).

### 2. Approve the final files

After notarization, use an empty private directory. Compare artifact identities
and hashes with the trusted build and notarization outputs. Inspect the
packages, proof archive and release text. Hashing a draft alone cannot show
that a builder is trustworthy. Use the saved `commit` and `object` values
from approval one. For a stable build use `--channel release`.

```bash
dir=$(mktemp -d)
gh release download "$tag" --dir "$dir"
manifest="$dir/kassiber-$version-manifest.txt"
"$tool" manifest sign --manifest "$manifest" --public-key "$key" \
  --policy "$policy" --channel prerelease --commit "$commit" --tag-object "$object"
"$tool" manifest verify-release --release-dir "$dir" --manifest "$manifest" \
  --signature "$manifest.sig" --policy "$policy"
"$tool" manifest source --version "$version" --commit "$commit" \
  --tag-object "$object" --policy "$policy" --verify-dir "$dir"
gh release upload "$tag" "$manifest.sig"
```

Check every command's exit status. Approve only the intended prompts.
The helper reconstructs the reviewed notes from the tagged changelog and
deterministic appendix, verifies the source assets and exact package list,
and hashes all 16 files before asking `ssh-keygen -Y sign -U` to use the
agent. It verifies the returned signature before saving it. Keep public keys
and signer policy independent of release downloads. Rehearse offline with
`bash scripts/rehearse-release.sh target/release/kassiber-release` on Linux
with Git, OpenSSH, jq and shasum. This uses a separate temporary agent and
mock files. To exercise backwards compatibility too, set `ALPHA8_TOOL` to
the absolute path of a trusted verifier built from the Alpha.8 release crate.
The rehearsal gives it only the disposable public key and fingerprint.

For production releases, build into a GitHub draft. The release operator (or,
when available, an independent second operator) runs
`finalize-signed-release.yml` on main. Supply the saved `approved_commit`
and `approved_tag_object` again, including on retries. Only already published
historical versions may omit them. The workflow downloads the existing assets, verifies the
signature and every manifest entry, rejects missing or unexpected assets,
renders Homebrew hashes from that authenticated manifest, and publishes the
existing draft. It never rebuilds or replaces an artifact. The Linux channel
workflow independently authenticates the same manifest before deriving APT,
DNF, AUR, or Nix inputs. Both workflows require OpenSSH 8.1 or newer on the
runner.

Both production workflows must be dispatched from protected `main`. Before
executing code from the tag, they reject release tags whose commits are not in
`origin/main` history. Also protect creation, update, and deletion of `v*` tags
with a repository ruleset restricted to the release maintainers. The ancestry
check complements protected tag administration. The finalizer compares the
remote raw tag ID, release ID, channel, asset IDs, sizes, digests and complete
description immediately before publication and again afterward. It requires a
GitHub SHA-256 digest matching each locally authenticated draft file, including
the manifest and detached signature. It stops
promotion on drift. GitHub has no atomic transaction across these resources.
Use immutable releases when available. A failed post-publication check needs
an operator to investigate what became public.

## Holding a release back

Put `[hold]` anywhere in the release's title on GitHub, for example
`v1.0.0-alpha.10 [hold]`. The update check then passes over that release and
offers the next highest of the 20 newest ones. Set it on the draft to publish
without offering the release, or later when a release turns out to be bad. Remove
it to offer the release. Nothing is built or signed again: the title is outside the signed notes.

To test the real update first, start Kassiber with the tester variable. The
release must still be signed.

```bash
KASSIBER_UPDATE_INCLUDE_HELD=1 kassiber update --once
KASSIBER_UPDATE_INCLUDE_HELD=1 /Applications/Kassiber.app/Contents/MacOS/kassiber-ui
```

- Only builds that contain this check follow it. Older ones, up to
  1.0.0-alpha.8, still offer the release.
- A hold does not uninstall anything, and anyone can still download the release
  from GitHub and verify it.
- Stable builds see only the release GitHub labels **Latest**. When you hold back
  a stable release, also give that label to the previous one. A stable build
  then cannot see the held release, even with the tester variable. Test before
  you move the label.
- The workflows refuse to send a held release to Homebrew or the Linux
  repositories. Turn off `publish_homebrew` when you finalize it, and run the
  finalizer again with it on once the hold is gone. Holding a release that
  already went to a package manager does not take it back from there.

## Signed release notes

The build saves the Markdown used for the draft as
`kassiber-<version>-notes.md` before generating the manifest. The ordinary
file entry binds the text to the release version and signer without changing
the manifest format. New drafts require this asset. The finalizer authenticates
the complete set, including the notes, before publication.

Finalization appends the authenticated manifest and its signature to the
release notes (`kassiber-release manifest announce`), between
`<!-- kassiber-signed-manifest:begin -->` and `:end -->` markers, in two
`text` code blocks inside a folded `<details>` section. For a new draft the input must be the exact signed notes or the exact
completed announcement. The notes asset is UTF-8 with LF line endings and
one final LF. For GitHub text only, replace CRLF with LF. Append one more LF
and the exact output of `render_block` in `crates/release/src/signed.rs`,
including its one final LF. New tag and manifest signatures require a single
OpenSSH armor with LF-separated base64 lines and no trailing prose.
Nothing else is trimmed, unfolded or removed.
Read the body using `jq -j` to avoid an extra newline. The finalizer compares
both embedded files byte for byte with the downloaded manifest and signature,
including on retries. Additional text anywhere in the wrapper, extra blocks,
suffixes or a different valid signature fail this check. Public historical
releases without a notes asset retain manifest verification only.
Correct a draft by restoring the signed text. Changing the reviewed file
requires generating and signing a new manifest.

Every build carries the signing policy (`crates/release/src/signers.rs`). The
update check reads the block from the notes it already fetches, converts CRLF
to LF, and believes a newer release only if the signature verifies with one of
those keys and the signed version matches the tag, as Sparrow believes only a
version file signed by its pinned key. It keeps the verified manifest for
`verify-download`. A build knows only the keys that were in the policy when it
was built, so a new key must first [ship in a release an older key
signed](#adding-a-signer).

`kassiber update` reports `signature_status` (`verified`, `missing` or
`invalid`) and `newer_release_unverified`; `update_available` is true only for
a verified newer release. `verify-download` without every input also reports
`file` (the name on disk), `version`, `manifest_source` (`files` or
`update_check`), `built_in_key` and `newer_than_running`. `update --once` is
left out of `kassiber update --help`'s usage.

For a verified newer release, the JSON result can include a `verified_changelog`
array of up to 48 plain-text entries from that tag's GitHub notes. Each
entry has a `section` (`breaking`, `added`, `fixed` or `other`) and `text`.
Only text matching the signed digest reaches the excerpt parser. If the
notes change or a legacy manifest lacks the file, the update check omits
the excerpt and still offers independently authenticated packages.

Use a standalone `### Breaking changes` or `### Backup required` heading
for a localized explanation of automatic restore points before database migrations
(`upgrade_warning` is `backup`). For a specific
critical instruction use exactly one `### Upgrade warning` section with a
single plain bullet of at most 96 UTF-8 bytes. Use letters, numbers,
spaces and simple punctuation. Reserve this for an actual prerequisite.
For example, the following would apply only to an upgrade with that prerequisite.

```markdown
### Upgrade warning

- Install Alpha.8 before this update.
```

This overrides the generic explanation. The complete signed instruction appears
on the offer in its original language (`upgrade_warning.notice`). It is never
truncated. The checker scans the whole authenticated text before limiting
the list. `unavailable` means that signed notes could not be verified and
triggers a local caution. Legacy releases without signed notes omit the field.

## Verify the source independently

Use independently authenticated public keys and signer policy. Obtain the
Git objects for the release in a separate clone and the complete distribution
in `$dir`. Run the following in a trusted checkout containing those objects.
Set `tool`, `policy`, `tag`, `version` and `manifest` as above. Authenticate
the manifest and all files **before** reading the source metadata.

```bash
set -euo pipefail
export GIT_NO_REPLACE_OBJECTS=1
"$tool" manifest verify-release --policy "$policy" --release-dir "$dir" \
  --manifest "$manifest" --signature "$manifest.sig"
source_file="$dir/kassiber-$version-source.json"
commit=$(jq -er .commit "$source_file")
object=$(jq -er .tag_object "$source_file")
test "$(git hash-object -t tag "$dir/kassiber-$version-tag.txt")" = "$object"
"$tool" manifest source --policy "$policy" --version "$version" \
  --commit "$commit" --tag-object "$object" --verify-dir "$dir"
git show --no-patch --format='%H %T' "$commit"
```

Compare the printed signer fingerprint with your independently trusted
fingerprint. The verifier checks the SSH signature on the Git object,
internal tag name, direct commit target, tree, repository, version, raw tag
and canonical schema-1 source JSON. It also checks that the same key signed
the manifest. The archived tag preserves the signed bytes if a ref moves.
To inspect them independently use `git hash-object -w -t tag` in a disposable
clone, then `git verify-tag` on that object with a trusted Git allowed-signers
file using namespace `git`. A moved remote ref must still fail the full check.
GitHub's badge plays no role. This establishes approved source attribution.
It cannot prove reproducibility, builder integrity or what an OS installer
ultimately writes. GitHub-generated source archives are outside the manifest.

## User verification

A signed `kassiber update` result includes an `offer_id` derived from the
manifest and signature. The desktop keeps that identifier with the offer.
**Download & verify** refreshes GitHub metadata and requires the same
authenticated announcement before requesting the package. It checks the
download against that in-memory manifest using the built-in signer policy
and requires the SHA-256 for the exact filename. A mismatch stops the
transfer and discards the file. The signed manifest and signature stay
beside a verified download for an independent check. Opening the installer
requires a separate click and a fresh local check. The signer fingerprint,
version, artifact and digest must all match the first verification. The system
opens a separately hashed temporary copy under the signed filename.

With Kassiber installed, put the manifest and its `.sig` from the release
page next to the download (or check for updates first) and run:

```bash
kassiber verify-download kassiber-macos-arm64.dmg
```

It uses the release keys built into Kassiber, finds the signed manifests in the
download's folder (newest first) or the one the last update check kept, and
matches the file by its SHA-256, so a browser's renamed copy
(`kassiber-macos-arm64 (1).dmg`) still verifies and the output names the
release file it is. The desktop's **Verify download** runs the same check
on a file you pick or drop. For this platform's installer of a newer release
it offers **Install**: it checks the file once more and hands it to the
system (on macOS and Windows Kassiber then quits so the installer can replace
it). **Check it yourself** shows the commands below for macOS, Windows and
Linux with the keys and the expected answers filled in.

To trust a key you obtained yourself instead, obtain the signer's `.pub` from
this repository or the Kassiber website, and compare its fingerprint with
a second independent channel. This also lets an older Kassiber check a release
signed by a key it does not know yet. `kassiber verify-download` needs no external
program; verifying without Kassiber needs OpenSSH 8.1 or newer (`ssh -V`).

With every input named, the check is the original one:

```bash
kassiber verify-download kassiber-macos-arm64.dmg \
  --manifest kassiber-0.23.0-manifest.txt \
  --signature kassiber-0.23.0-manifest.txt.sig \
  --public-key kassiber-release.pub \
  --fingerprint 'SHA256:UzYeHzOEIbanmYDAylIaGhI6dGFvhNOkszPXwUgzo9M'
```

Verification is local and makes no network request. Kassiber reads bounded
copies of the manifest, signature, and key, then hashes the key and requires
the pinned fingerprint. It checks the SSHSIG signature in process
(`crates/release/src/verify.rs`), with the same rules as `ssh-keygen -Y
verify` given one allowed-signers entry for that key, principal
`release@kassiber` and namespace `kassiber-release`. It accepts the signature
only if it is a good signature from that exact key over the manifest snapshot.
It then requires the signed version to match the manifest filename, and only
then compares the artifact's SHA-256 hash. A version, signature, fingerprint,
or hash mismatch is a hard failure: do not install or run the file.

Without Kassiber, save [`allowed_signers`](../../packaging/release/allowed_signers)
from this repository (never from a release) next to the download. On macOS or
Linux:

```bash
ssh-keygen -Y verify -f allowed_signers -I release@kassiber \
  -n kassiber-release -s kassiber-0.23.0-manifest.txt.sig \
  < kassiber-0.23.0-manifest.txt
# must print: Good "kassiber-release" signature for release@kassiber with ED25519 key SHA256:...
# and that fingerprint must be one of the release signers above
sha256sum --check --ignore-missing kassiber-0.23.0-manifest.txt          # Linux
shasum -a 256 --check --ignore-missing kassiber-0.23.0-manifest.txt      # macOS
```

A hardware-backed key prints `ED25519-SK` and needs OpenSSH 8.2 or newer.
`allowed_signers` holds only active keys; for a release a retired signer signed,
write the line from their `.pub`:
`release@kassiber namespaces="kassiber-release" <key type> <key>`.
`ssh-keygen` does not know when a key was retired. Compare the version in the
manifest with the last version the table above gives for that signer, and refuse
a later one. Never add a key that was revoked as compromised, and delete it from
any `allowed_signers` copy you kept.

On Windows, use the OpenSSH client (Windows Settings → Optional features, or a
current Win32-OpenSSH release if `ssh -V` reports older than 8.1). Run the
signature check through `cmd` so the manifest bytes reach `ssh-keygen`
unchanged. PowerShell pipelines can re-encode text.

```powershell
cmd /c "ssh-keygen -Y verify -f allowed_signers -I release@kassiber -n kassiber-release -s kassiber-0.23.0-manifest.txt.sig < kassiber-0.23.0-manifest.txt"
Get-FileHash -Algorithm SHA256 kassiber-windows-x64.msi   # compare with the manifest line
```

Packaged builds embed the release keys for the update check and for
`verify-download` without `--public-key`; the manifest and signature format
did not change. The owner approved embedding on 2026-12-07 for a
Sparrow-like update and download check.

## Adding a signer

1. The new signer creates their own key and sends only the `.pub`:
   - on a FIDO2 security key: `ssh-keygen -t ed25519-sk -f ~/.ssh/kassiber-release-NAME`
     (keep a copy of the key file; the security key is useless without it, and
     load it with `ssh-add` before signing), or
   - a new Ed25519 SSH key in their Bitwarden vault, used through its agent.
2. Compare the fingerprint (`ssh-keygen -lf FILE.pub`) in person or on a call.
3. In one reviewed commit, add the signer to `signing-policy.json` and
   `allowed_signers` (same order), add `packaging/release/<name>.pub`, and add a
   row to the table above. `cargo test -p kassiber-release` checks that they
   agree. The `verify_download_discovery` transcript lists the trusted
   fingerprints; rewrite it with `KASSIBER_BLESS=1`.
4. **Ship that commit in a release signed by a key that is already published.**
   Only then may the new key sign, starting with the release after. The tools
   do not enforce this: a release signed too early passes every workflow, but
   installed builds that lack the key report it as unverified and send users to
   the release page. Users who skip the transition release see the same until
   they install a newer build by hand.
5. Publish the new fingerprint through the same channels as the others.

## Retiring or revoking a signer

To retire a key that is still trustworthy, set `last_version` to the last
release it signed, take its line out of `allowed_signers`, and keep its `.pub`
and table row with that version. Newer builds then accept its signature up to
that version and refuse it for later ones.

If a key or its vault is compromised, delete the signer from the policy and from
`allowed_signers` in the same commit instead (the policy loader refuses files that
disagree): whoever holds the key can sign a manifest for any version, so
`last_version` does not contain it. If it was the only active signer, add its
replacement in that commit too. Publish a revocation notice through all
independent channels, stop finalization, name every release that could be
affected, and publish a new release signed by another key. Installed builds
keep trusting a removed key until they are updated; there is no remote
revocation.

To replace a key, add the new one first, then retire the old one once the
transition release is out. When only one signer exists, also publish a short
statement naming both fingerprints and the first release the new key signs,
signed with the old key in the `kassiber-key-transition` namespace:

```bash
ssh-keygen -Y sign -n kassiber-key-transition -U -f ~/.ssh/kassiber-release.pub transition.txt
```

## Signed-release checklist

- The annotated SSH tag names the reviewed commit directly. Both saved IDs
  match and the same authorized key signed the tag and manifest.
- Artifact matrix is complete; no raw sidecars or unexpected filenames exist.
- Manifest was generated after all artifacts and contains each artifact once.
- The `.sig` validates against an independently published SHA256 fingerprint.
- The signing key was already in the previous published release's policy.
- The operator verifies the final artifacts with `kassiber verify-download`;
  use an independent second operator when one is available. Do not describe
  single-maintainer verification as independent human review.
- Release notes identify the manifest, signature, and fingerprint locations,
  and carry the signed manifest block (finalization adds it).
- The owner said whether to offer this release to everyone now. An agent asks
  before running the finalizer. If not, [hold it back](#holding-a-release-back):
  put `[hold]` in the draft's title and turn off `publish_homebrew`.
- Draft is published only after all checks pass.
- Homebrew and Linux channel hashes came from the authenticated manifest.
- The SSH release keys and the CI-held OpenPGP Linux archive key are distinct.
- Platform signing/notarization state is stated separately and accurately.
