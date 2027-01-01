# Prerelease Binaries

Kassiber is still in early development. Version tags stage draft release
artifacts, while pull requests that touch packaging inputs run the same build
matrix without publishing. New public releases must complete the
[local signing / CI notarization runbook](macos-release.md) and SSH
[tag and manifest signing](release-signing.md#creating-a-signed-release).
Older releases keep their original history and signatures.

## What Runs Automatically

- Pull requests run `.github/workflows/ci.yml`. Pull requests that touch the
  release workflow, packaging scripts/metadata, the Rust backend crates and
  the data they embed (including the desktop app and its packaging under
  `crates/kassiber-desktop/`), the Rust tax engine, or the pinned Rust toolchain also run
  `.github/workflows/prerelease-binaries.yml` without publishing.
- Pushes to `main` run `.github/workflows/ci.yml` only.
- Pushes of tags matching `v*` run `.github/workflows/prerelease-binaries.yml`
  and stage the resulting artifacts in a GitHub draft. The draft includes the
  reviewed changelog section and instructions for an optional
  [Linux x86-64 rebuild check](rust-packaging.md#reproducibility)
  for the standalone CLI, desktop UI and bundled CLI. The same text ships
  as `kassiber-<version>-notes.md` in the signed artifact set. Only
  `finalize-signed-release.yml` publishes after verification.

The read-only job `proof-programs` also runs on a requested `ci-full` packaging
check. It rebuilds the two programs of [Kassiber Proof](kassiber-proof.md),
compares them with the pinned list and uploads `kassiber-proof-programs` right
away so proof tests and platform builds overlap instead of waiting serially. A
run that publishes also needs the
[signature](release-signing.md#approving-the-proof-programs) of that list.
`proof-exports` runs both the program proof suite and the black-box report
export proof tests against that artifact without compiling `kassiber-proof`
twice. Each OS builds `kassiber-proof` in `build-proof` in parallel with
`build-cli` (`kassiber`) and `build-desktop` (Rune); `build-cli` waits for its
matching `kassiber-proof` binary before smoking, offline-proving, packaging and
staging the desktop sidecar. The release carries the programs, the list and its
signature as `kassiber-proof-programs.tar.gz`.

Keep the packaging workflow's pull-request path filter narrow. For one-off
branch artifacts outside those paths, use a manual workflow run instead.

## Manual Runs

For a tester build from a branch or PR branch, run the workflow manually against
that ref and do not publish a release:

```bash
gh workflow run prerelease-binaries.yml \
  --repo bitcoinaustria/kassiber \
  --ref <branch-name> \
  -f publish_release=false
```

Then find and download the artifacts from the workflow run:

```bash
gh run list \
  --repo bitcoinaustria/kassiber \
  --workflow prerelease-binaries.yml \
  --branch <branch-name> \
  --limit 1

gh run download <run-id> \
  --repo bitcoinaustria/kassiber \
  --dir /tmp/kassiber-prerelease-artifacts
```

Starting with Alpha.9, sign the annotated tag for the reviewed full commit
and record its object ID. Protect `v*` creation, replacement and deletion.
The read-only source job checks the SSH signature with the policy from main,
requires main ancestry and pins the same commit and tree in all six checkouts.
The draft includes the raw signed tag (`kassiber-<version>-tag.txt`) and
canonical source identity (`kassiber-<version>-source.json`). A new annotation
changes the tag object ID even when the target commit stays the same.

Pushing the tag stages a draft automatically. To stage a missing draft for
an existing signed tag, use the protected workflow on main.

```bash
gh workflow run prerelease-binaries.yml \
  --repo bitcoinaustria/kassiber \
  --ref main \
  -f publish_release=true \
  -f tag_name=<tag-name>
```

The build requires an enabled release policy and always leaves a draft,
regardless of `draft_release`. Follow the
[macOS release runbook](macos-release.md) to sign locally, notarize in CI, and
verify the final artifacts **before** signing their manifest with the SSH
release key. Only `finalize-signed-release.yml` on `main` can publish after
authenticating the exact asset set against the enabled, code-reviewed signing
policy and checking the sealed macOS distributions.
It then updates Homebrew from the authenticated hashes. A failed tap push can
be retried without replacing release assets. The documented authorization
model supports one maintainer; a second operator is not silently required.

Only use `publish_release=true` for real prerelease tags. PR and branch tester
builds should stay workflow artifacts, not GitHub Releases.

The publish job intentionally waits for every CLI and desktop matrix leg. A
failed macOS, Linux, or Windows leg blocks the prerelease instead of shipping a
partial artifact set. Re-run the failed workflow/job after fixing runner or
packaging failures; do not create a partial release unless the user explicitly
asks for one. Intermediate proof-binary and desktop-sidecar artifacts expire
after 7 days, so retrying a failed CLI or desktop leg after that retention
window requires starting a fresh workflow run on the intended ref.

## Artifact Set

The workflow currently builds:

- Unsigned CLI build inputs: the Rust `kassiber` binary for macOS arm64 and
  Linux x86_64 as `.tar.gz` archives, Windows x86_64 as a `.zip`, and Linux
  x86_64 additionally as GUI-free `kassiber-cli` `.deb` and binary `.rpm`
  packages. The extracted
  executable is named `kassiber` (`kassiber.exe` on Windows), with
  `BUILD_INFO.json` beside it; the binary also serves the AI provider broker
  (`kassiber --provider-broker`). These artifacts do not require the desktop
  app. Linux is built on
  Ubuntu 22.04 to keep the glibc floor aligned with the AppImage build, and
  the build refuses a binary above that floor.
- Desktop previews: a macOS arm64 `.app` zip plus `.dmg`, Linux `.AppImage`,
  `.deb`, and binary `.rpm`, and Windows `.msi` plus
  NSIS setup `.exe`, published with short user-facing filenames. Every preview
  carries the exact binary the matching CLI-only matrix leg built and smoked,
  under its target-triple sidecar name; macOS keeps it under
  `binaries/kassiber-cli/`, the location and signing identifier the earlier
  Python one-dir sidecar used. See [Rust packaging](rust-packaging.md).

The final verified macOS CLI archive replaces the unsigned input with
the complete notarized `Kassiber.app` runtime and its terminal launcher. The
formula installs it under `libexec`, not Applications; CLI calls do not launch
the GUI. Final DMG, app ZIP, and CLI archive share the same signed app payload;
stapled-ticket metadata inside the DMG may differ.

The macOS app and its packaged CLI require Apple Silicon and macOS 13 (Ventura) or later.
Intel macOS builds were dropped deliberately:
the Python builds could not ship the pinned `lwk` wheel (no macOS x86_64 wheel
existed), so they silently downgraded Liquid observation to the compatibility
route, and half-capable builds are worse than an explicit platform floor.
Intel Mac users can build from source.

Tag pushes stage drafts marked as prereleases. A manual workflow run can select
`release_channel=release` to stage a stable-release draft instead; finalization
must use the matching channel. The embedded `BUILD_INFO.json` reports
the selected `prerelease` or `release` channel.

Tag and publishing runs fail before building when the tag without its leading
`v` does not exactly match the product version (`crates/kassiber/Cargo.toml`). This prevents a release
tag, Debian/RPM package metadata, Homebrew definition, and embedded build
identity from advertising different versions.

A SemVer pre-release such as `1.0.0-alpha.0` is a valid product version. The
package formats that cannot carry it verbatim map it so the stable release
still upgrades it: Debian and RPM write `1.0.0~alpha.0`; the Windows MSI takes
the numeric core `1.0.0` and allows same-version upgrades; macOS keeps the full
version in `CFBundleShortVersionString` and the core in `CFBundleVersion`. The
NSIS setup, Homebrew and `BUILD_INFO.json` keep the full version. The AUR and
Nix renderers (manual channel publishing) do not accept a pre-release yet.

Pull requests that change the release workflow, backend crate inputs, or the
desktop app and its packaging run the same cross-platform CLI and desktop build matrix without
publishing. These CI artifacts identify themselves as `dev`; tag and manual
publishes remain `prerelease` or `release`.

Public release filenames intentionally omit the release version because the
GitHub release tag already supplies it:

```text
kassiber-cli-linux-x64.tar.gz
kassiber-cli-linux-x64.deb
kassiber-cli-linux-x64.rpm
kassiber-cli-macos-arm64.tar.gz
kassiber-cli-windows-x64.zip
kassiber-linux-x64.deb
kassiber-linux-x64.rpm
kassiber-linux-x64.AppImage
kassiber-macos-arm64.app.zip
kassiber-macos-arm64.dmg
kassiber-windows-x64.exe
kassiber-windows-x64.msi
kassiber-proof-programs.tar.gz
kassiber-<version>-notes.md
kassiber-<version>-source.json
kassiber-<version>-tag.txt
kassiber-<version>-manifest.txt
```

The versioned manifest uses Sparrow's `sha256sum` shape plus comment headers
that bind its format revision and semantic version; standard `sha256sum
--check` ignores those headers and remains compatible.
Signed releases also carry `kassiber-<version>-manifest.txt.sig`, a detached
OpenSSH signature from one of the
[Kassiber release signers](release-signing.md#release-signers). The manifest signature
authenticates every artifact hash without requiring a separate signature for
every package. See [Release signing](release-signing.md).

When the repository secret `HOMEBREW_TAP_TOKEN` is configured, successful
release publishes also update `bitcoinaustria/homebrew-kassiber` with a cask
for `kassiber-macos-arm64.dmg` and a `kassiber-cli` formula for the
CLI-only archives. See [Homebrew](homebrew.md) for the tap setup and
immutability requirements.

Use `x64` for public filenames instead of `x86_64`. Bundled sidecar resource
filenames are internal to the desktop package and use Rust target triples such
as `kassiber-cli-aarch64-apple-darwin`; those raw sidecars are not release
assets.

The desktop legs build the Rune app (`crates/kassiber-desktop`) with
`scripts/build-desktop-release.sh`: `cargo build --release --locked
--no-default-features`, so the shipped app refuses Rune's agent tooling, with
remapped build paths, no debug info and, outside macOS, no symbols. Linux
builds it, like the CLI, in the pinned container
(`scripts/release-container.sh`), so `scripts/reproduce.sh` can rebuild both
binaries byte for byte ([reproducibility](rust-packaging.md#reproducibility)).
Because compiling the desktop app does not need the CLI sidecar, `build-desktop`
starts alongside `build-cli`, compiles Rune first, and polls only for its own
OS's per-attempt `kassiber-desktop-sidecar-<triple>-attempt-<N>` artifact right
before packaging. They package it around that exact sidecar:

- macOS (`macos-latest`, arm64 only): `crates/kassiber-desktop/packaging/macos/build-app.sh`
  places the separately signed `kassiber-oi` worker beside the CLI and
  writes `Kassiber.app` and `kassiber-macos-arm64.app.zip`. The DMG is a plain
  `hdiutil` image of that app.
- Linux (`ubuntu-22.04`, the glibc floor): `crates/kassiber-desktop/packaging/linux/build-packages.sh`
  writes the deb and the AppImage; `scripts/package-desktop-rpm.sh` repacks the
  deb as the rpm. appimagetool and its type-2 runtime are downloaded at the
  versions the workflow pins (`APPIMAGETOOL_*`, `APPIMAGE_RUNTIME_*`) and
  checked by SHA-256; the script refuses to build an AppImage without an
  explicit runtime file, so appimagetool never fetches one itself. Nothing
  display- or GPU-related is bundled: the Wayland client, xkbcommon and the
  Vulkan loader come from the host.
- Windows (`windows-2022`, which has WiX v3 and NSIS; `windows-2025` lacks
  NSIS): `crates/kassiber-desktop/packaging/windows/build-installers.sh`
  writes the MSI and the NSIS setup. The MSI keeps the Tauri MSI's upgrade
  code, so it replaces an installed Tauri build. Both installers give the
  Start menu shortcut the running app's `at.bitcoinaustria.kassiber`
  identity. The Windows packaging job installs the NSIS build on the
  disposable runner and reads this property back from the shortcut.

Artifact names are unchanged from the earlier Tauri bundles.

The Rust binary links BDK and LWK natively on every packaged platform (macOS
arm64, Linux x86_64, Windows x86_64), so packaged builds never fall back to a
compatibility observer.

### Local Apple Silicon build

For a local Apple Silicon build without Rosetta, use the arm64-only helper:

```bash
./scripts/build-macos-arm64-app.sh
# also install it to ~/Applications with its terminal command:
./scripts/build-macos-arm64-app.sh --install
# skip the DMG if you only want the .app:
BUNDLES=app ./scripts/build-macos-arm64-app.sh
```

It builds the production `kassiber` binary and packages the Rune desktop app
around it as the sidecar; the details are under
[Local Apple Silicon build details](#local-apple-silicon-build-details).
The result is an ad-hoc-signed desktop app and DMG, copied to `dist/macos-arm64/`.
Intel Macs are not a build target; see above.
The package version comes from `crates/kassiber/Cargo.toml`; the desktop
crate's own `0.0.0` is never shipped.

#### First launch on macOS

The build ad-hoc signs both binaries (required for arm64 to launch at all), but
ad-hoc is not a Developer ID, so Gatekeeper will challenge the first launch.
The good news for a local build: nothing downloaded it, so there is no
`com.apple.quarantine` xattr — Gatekeeper is on its softer path.

```bash
open "dist/macos-arm64/Kassiber Dev.app"
```

Expected dialogs and how to clear them:

- **"Kassiber.app" cannot be opened because the developer cannot be
  verified.** — the typical local-build case. Either:
  - Finder → right-click the .app → **Open** → **Open** to record a
    one-time override (macOS remembers the path), or
  - System Settings → Privacy & Security → scroll to the blocked-app
    notice → **Open Anyway**.
- **"Kassiber.app" is damaged and can't be opened.** — only if a quarantine
  xattr was attached (e.g. you zipped/unzipped the bundle through a tool
  that adds the flag). Strip it:
  ```bash
  xattr -dr com.apple.quarantine "dist/macos-arm64/Kassiber Dev.app"
  ```

Subsequent launches from the same path go through silently. If you rebuild
over the same path, macOS usually keeps the override; if it doesn't, repeat
the right-click → Open dance once.

For day-to-day desktop iteration, skip the .app bundle entirely and use
`crates/kassiber-desktop/scripts/run.sh` on a disposable book: it runs the app
against the checkout's `target/{release,debug}/kassiber` daemon, with no
bundle, no DMG and no Gatekeeper dialog.
Use the full build script when you specifically need a real installable
`.app` to test packaging, the bundled CLI sidecar, file associations, or
to hand a build to someone else on Apple Silicon.

Desktop artifacts are unsigned previews, but normal daemon calls use the
bundled Rust sidecar and do not require a source checkout.
Settings -> Desktop -> Terminal command can install a user-local `kassiber`
launcher without administrator privileges for direct-DMG and portable builds.
It also maintains one marked shell-profile PATH block when needed. The launcher
forwards to the installed desktop executable with `--cli`, so the desktop
bundle's sidecar is used from a normal terminal. Native installers integrate
the command themselves: Homebrew links the app resource launcher, Linux `.deb`
installs `/usr/bin/kassiber`, and Windows MSI/NSIS packages add their bundled
`bin` directory to PATH. Installer upgrades retain the stable command path and
uninstall removes only the installer-owned PATH entry. Nothing autostarts.

The GUI executable also forwards `--cli ...` directly, for example:

```bash
./kassiber-linux-x64.AppImage --cli status
/Applications/Kassiber.app/Contents/MacOS/kassiber-ui --cli status
Kassiber.exe --cli status
```

If the GUI executable is symlinked with the exact stem `kassiber`, plain CLI
arguments are also forwarded. Use the Settings-managed launcher, or pass
`--cli ...` for any other executable name.

macOS `.app` bundles also include `Contents/Resources/bin/kassiber`, a stable
launcher that the Homebrew cask links directly with its `binary` stanza. A
`kassiber-cli` formula covers CLI-only installs; see [Homebrew](homebrew.md).

`KASSIBER_BIN` is the intentional debug override for daemon startup and
installed-app CLI forwarding.

CLI-only archives are intentionally portable: extract them and place the
`kassiber` executable in an existing PATH directory, or invoke it by path.
They do not edit PATH or require a GUI. Linux users can instead install the
CLI-only Debian or RPM package; it owns `/usr/bin/kassiber`, conflicts cleanly
with the matching desktop package, and has no GUI library dependency. The
update checker treats these packages as manual installs and shows the GitHub
release link; see [Linux packaging](linux-packaging.md) for why no `apt`/`dnf`
command is offered.

### Local Apple Silicon build details

`scripts/build-macos-arm64-app.sh` builds the local app:

```bash
./scripts/build-macos-arm64-app.sh [--install] [--no-backup]
```

The helper builds the production `kassiber` binary (no `test-harness`
feature) for `aarch64-apple-darwin` through `scripts/build-rust-cli.sh`, which
strips it with Xcode's `strip`, ad-hoc signs it under the identifier
`kassiber-cli-aarch64-apple-darwin`, and refuses it unless it is an arm64
Mach-O that links only macOS system libraries and reports
`Kassiber <version> (dev, commit <12 hex>)`. It then runs the packaged-binary
smoke CI runs. It then packages the Rune app (built without agent tooling)
with `crates/kassiber-desktop/packaging/macos/build-app.sh --identity dev`,
which places the binary at the sidecar location,
`Resources/binaries/kassiber-cli/kassiber-cli-aarch64-apple-darwin`, so the
supervisor, the bundled CLI launcher and the Touch ID helper's identity check
find it unchanged, signs the Mach-Os and then the bundle ad hoc under their
release identifiers, and checks that both terminal entry points reach the
sidecar. The DMG is a plain `hdiutil` image of the sealed app. It probes the
freshly built bundles and only reads installed apps' build records, never
executes them. The app is named **Kassiber Dev** (`at.bitcoinaustria.kassiber.dev`)
and shows the build label `dev`. Finished apps and DMGs are copied to
`dist/macos-arm64/`. `--install` then replaces the installed Kassiber Dev,
in `/Applications` or `~/Applications` (two bundles with one identifier let
macOS open either), or copies the app to `~/Applications` when there is none;
it refuses while that app runs. It installs the terminal command with
`scripts/install-macos-desktop-cli.sh`; a `kassiber` that Homebrew or another
installer manages is left in place.

This app and an installed Kassiber app use the same books. The data location
does not depend on the bundle identifier, and ownership locks let only one
desktop app hold a book at a time; the other reports that another desktop app
owns the project. A newer build may upgrade a book, which an older build then
refuses, so switch back and forth only between apps built from the same
commit. The helper warns when an installed Kassiber Dev or Kassiber app
reports another commit.

Before finishing (and before `--install` replaces an installed app), the helper
snapshots every local book with `scripts/macos-kassiber-data.sh snapshot
--if-changed`, unless `--no-backup` is given; if the snapshot fails, the build
exits non-zero and skips `--install`. A snapshot copies both state roots
(`~/Library/Application Support/at.bitcoinaustria.kassiber` and a legacy
`~/.kassiber`) and every project directory their catalogs point to, into
`~/Library/Application Support/at.bitcoinaustria.kassiber-snapshots/`. The
copy is private to the account and skips live lock/socket files (`run/`) and
marked disposable demo copies (`demo/<gen>` carrying `config/demo.json` with
`"kassiber_demo": 1` or `.kassiber-demo-partial`). Encrypted books stay
encrypted.

Each snapshot stages into a private temporary directory, re-enumerates its
sources and fingerprints the snapshotted files (`stat` type, size, mtime,
ctime, inode, symlink target) before and after copying, and verifies every
copied root's paths, types, regular-file SHA-256 contents, and exact symlink
targets (`verify.tsv`) before publishing exclusively and writing `COMPLETE`; it
retries up to three times if anything changed during the copy and exits `4`
instead of writing an inconsistent backup. `--if-changed` compares against the
newest complete snapshot's `fingerprint.sha256` (taking a fresh fingerprinted
snapshot if an older snapshot lacks one). `restore` verifies `verify.tsv` before
moving any live data aside. `check` and `snapshot` refuse while the
Kassiber app, its daemon, the operator broker, a non-MCP CLI, or an MCP server
with an open file under a snapshotted book runs, naming each process and its
parent. Idle `kassiber mcp serve` (including `kassiber-ui --cli mcp serve`) and
provider-broker processes with no open snapshotted files do not block builds,
snapshots, or `--install`; after `--install`, the builder warns if any
background process is still executing from the replaced bundle's `Contents/`.
`restore` requires every Kassiber process (including MCP servers) to be stopped.
Keychain items are not included. To roll back:

```bash
./scripts/macos-kassiber-data.sh list
./scripts/macos-kassiber-data.sh restore "<snapshot directory>"
```

Restore renames the current data to `<path>.before-restore-<timestamp>` and
never deletes it.

## Commit Identity

The Rust binary compiles the channel and commit in (`KASSIBER_BUILD_CHANNEL`,
`KASSIBER_BUILD_COMMIT`), and every CLI-only archive and desktop sidecar
directory carries `BUILD_INFO.json` beside the executable; the macOS signer
refuses an app without it. `kassiber --version` prints the package version plus
the channel and abbreviated commit without opening the database. The desktop
uses that exact executable as its sidecar, while its footer keeps the existing
version/commit display. The build record contains:

```json
{
  "commit": "<full pinned checkout commit>",
  "ref": "<release tag or build ref>",
  "run_id": "${GITHUB_RUN_ID}",
  "built_at": "<UTC timestamp>",
  "channel": "prerelease",
  "version": "<package version>"
}
```

`kassiber-release build-info` honors `SOURCE_DATE_EPOCH`; CI and the local macOS
builder derive it from the source commit timestamp. This removes wall-clock
drift from `built_at` while retaining the run id as explicit provenance.
`scripts/build-rust-cli.sh` passes the same epoch to the compiler so vendored
OpenSSL's build stamp is fixed too; see
[Rust packaging](rust-packaging.md#reproducibility).

## Release tool

The release workflows run `kassiber-release` (`crates/release`), built by the
`.github/actions/release-tool` composite action with
`cargo build --locked --release -p kassiber-release --no-default-features`
(no network stack or SQLCipher) and exported as `KASSIBER_RELEASE_TOOL`. Its
subcommands include
`manifest source|generate|sign|verify-artifacts|verify-release|policy|announce|check-notes`,
`render-aur`, `render-nix`, `render-homebrew`, `release-notes`, `build-info`
and `macos sign|notarize|verify|prepare`. `crates/release/tests/tool.rs`
checks legacy outputs against the scripts’ frozen results. Release signatures are
verified in process, as `kassiber verify-download` does; only `manifest sign`
runs `ssh-keygen -Y sign` against the SSH agent. The source command and
operator signing step use local Git plumbing with lazy fetch disabled.
Run the [offline rehearsal](release-signing.md#creating-a-signed-release)
after changing the release path.

Full-history checkouts used to verify `origin/main` ancestry in
`prerelease-binaries.yml`, `notarize-macos.yml`, `finalize-signed-release.yml`,
and `publish-linux-channels.yml` pass `filter: blob:none` alongside
`fetch-depth: 0` so Git fetches commit history without pulling historical file
blobs from unrelated branches. Release builds continue to take no Cargo cache
([testing](testing.md#pull-request-ci)).

## Verification When Editing This Workflow

Before pushing changes to prerelease packaging, run:

```bash
ruby -e 'require "psych"; Psych.load_file(".github/workflows/prerelease-binaries.yml")'
git diff --check
./scripts/quality-gate.sh
```

If desktop packaging changes, also run the relevant local packaging build when
the host OS supports it: `./scripts/build-macos-arm64-app.sh` on Apple Silicon,
`scripts/build-linux-x64-rust-artifacts.sh` on Linux x86_64 (it builds the deb
and, given `--appimage-runtime`, the AppImage) or
`scripts/build-windows-x64-rust-app.sh` in Git Bash on Windows.
`crates/kassiber-desktop/packaging/linux/build-packages.sh --stage-only` checks
the deb tree with dummy binaries on any host.
