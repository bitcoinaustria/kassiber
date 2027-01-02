# Rust Packaging

[Plan 21](../plan/21-rust-backend.md) stage 7 replaced the PyInstaller sidecar
with the Rust `kassiber` binary in every release artifact; Python itself was
removed under [plan 22](../plan/22-python-removal.md). This reference is
the inventory of those artifacts, what changed for each, how the Linux set was
verified, and what still needs a native macOS or Windows run. The release flow
includes signed tags, drafts, notarization, manifest signing and channels. It
lives in [prerelease binaries](prerelease-binaries.md),
[release signing](release-signing.md), [macOS release](macos-release.md) and
[Linux packaging](linux-packaging.md).

## One binary everywhere

Every leg of `.github/workflows/prerelease-binaries.yml` runs
`scripts/build-rust-cli.sh --target <triple>`: `cargo build --release --locked
-p kassiber --bin kassiber` without the `test-harness` feature (no fake store,
test kinds, probe mode or egress observer). The script then

- takes the product version from `crates/kassiber/Cargo.toml` and refuses a
  `--version` other than `Kassiber <version> (<channel>, commit <12 hex>)`;
- strips symbols (Linux and Windows through Cargo; macOS with Xcode's `strip`,
  see below);
- remaps the checkout and Cargo home out of panic paths and pins
  `SOURCE_DATE_EPOCH` (vendored OpenSSL otherwise embeds its build time);
- refuses a Linux binary that needs a glibc newer than the 2.35 floor or links
  anything besides glibc and `libgcc_s` (`scripts/check-linux-glibc-floor.sh`),
  and a macOS binary that links any non-system dylib.

The workflow smokes that exact file (`scripts/smoke-packaged-cli.sh`), proves
on Linux that it opens no network socket (`scripts/check-packaged-cli-no-egress.sh`),
packages it as the CLI artifact and stages the same bytes as the desktop
sidecar. There is no separate sidecar build and no one-dir payload.

The same packaging job runs a scripted assistant turn against that binary
on each OS. To repeat it against an extracted CLI, point
`KASSIBER_PACKAGED_CLI` at its executable and run
`cargo test --locked -p kassiber-net --features test-support --test packaged_assistant -- --ignored`.
The test uses disposable books with external egress disabled. Its loopback
provider requests a local calculation before and after a signet binding.
It checks the signing rules, device-only wallet legend and single provider
request per turn. The fixture lives in the test runner. The product CLI
contains no test hooks.

The production binary serves the assistant's chat (`ai.chat`, its controls
and history), the `chat`/`chats` leaves and the tool-running `mcp serve`/`mcp
call` leaves; the `native-chat` and `native-mcp` gates are gone
([native chat](rust-native-chat.md)). Desktop kinds the backend does not
serve answer `not_implemented`.

### The proof program

`kassiber-proof` makes and checks [Kassiber Proofs](kassiber-proof.md). It is a
workspace of its own, so the proof system never links into `kassiber`. The
release workflow builds its two programs once on Linux, compares them with
the pinned list and hands them to every platform. `scripts/build-proof.sh`
builds the helper, and the packaging scripts take it with `--proof` (CLI) and
`--proof-bin` (desktop). It lies beside `kassiber` in every package. Without
it a package works and offers no proofs. Making a proof needs no compiler,
download or toolchain on the user's machine.

## Files beside the executable

Everything else the backend needs is compiled in with `include_str!` /
`include_bytes!`: the book schema and migrations, the Typst report template and
its fonts (`crates/pdf/fonts`: DM Sans, JetBrains Mono, Liberation Sans), the
bundled Kraken BTC/EUR and BTC/USD hourly and daily rates
(`crates/rates/data/kraken`, about 15 MB of the binary), the AI skill
references (`crates/ai/skill_references`), the pairing-service catalog, the
OCR prompt, and the WebPKI roots used when the host has no CA bundle. The AI
provider broker is the binary itself (`kassiber --provider-broker`,
[plan 23](../plan/23-rust-provider-broker.md)); no script or runtime ships
beside it. The following files are supplied separately:

| File | Where | Why |
| --- | --- | --- |
| `kassiber-oi` | beside the CLI in macOS packages | The isolated assistant worker needs its own signature. Linux and Windows embed it. |
| `GOOSE-LICENSE` | standalone CLI archives, Debian documentation and RPM license directory | The worker includes Apache-2.0 code. Desktop bundles include the same license in `ThirdPartyNotices.txt`. |
| `BUILD_INFO.json` | beside the executable in archives and sidecar directories | Readable build provenance; `kassiber-release macos sign` refuses to sign an app without one. The binary itself carries channel and commit from compile time. |
| Host CA bundle | the system store | `SSL_CERT_FILE` when set, else the first loadable Linux host bundle, else the embedded WebPKI roots (`TlsTrust::python_default`; [Linux packaging](linux-packaging.md#frozen-tls-trust)). |

## Artifact inventory

Sizes are bytes. "Python" is the published v0.22.78 asset, the last with the
PyInstaller sidecar. "Rust" is the local
Linux build below (host glibc 2.44, so functional evidence only; the release
floor build runs on Ubuntu 22.04 in CI). The Rust sizes were measured while
artifacts still carried the Node provider-broker bundle beside the binary,
which [plan 23](../plan/23-rust-provider-broker.md) removed.

| Artifact | Python sidecar (v0.22.78) | Rust | Python size | Rust size |
| --- | --- | --- | ---: | ---: |
| `kassiber-cli-linux-x64.tar.gz` | one-file PyInstaller `kassiber` + `BUILD_INFO.json` | `kassiber` + `BUILD_INFO.json` | 89,237,493 | 49,102,562 |
| `kassiber-cli-linux-x64.deb` | one-file binary at `/usr/bin/kassiber`; `Depends: libc6 (>= 2.35), zlib1g` | binary at `/usr/bin/kassiber`; `Depends: libc6 (>= 2.35), libgcc-s1` | 86,678,852 | needs dpkg-deb |
| `kassiber-cli-linux-x64.rpm` | same as the deb; `Requires: zlib` | same layout as the deb; zlib dropped (rpmbuild derives `libgcc_s`) | 89,263,758 | needs rpmbuild |
| `kassiber-linux-x64.deb` | Tauri deb; sidecar `/usr/lib/Kassiber/binaries/kassiber-cli-x86_64-unknown-linux-gnu` (one-file) | same path, Rust binary, plus `binaries/BUILD_INFO.json` | 96,342,954 | 57,763,444 |
| `kassiber-linux-x64.rpm` | repacked from the desktop deb | unchanged repack | 96,084,918 | needs rpmbuild |
| `kassiber-linux-x64.AppImage` | Tauri AppImage, same sidecar, bundled GTK/WebKit, host Wayland client | same, Rust sidecar | 174,234,104 | needs linuxdeploy |
| `kassiber-cli-macos-arm64.tar.gz` | final: the notarized app + `kassiber` launcher symlink | unchanged shape; the app carries the Rust sidecar | 79,452,271 | needs native run |
| `kassiber-macos-arm64.app.zip`, `.dmg` | one-dir sidecar `binaries/kassiber-cli/kassiber-cli-aarch64-apple-darwin` + `_internal/` | same path, single Rust Mach-O, no `_internal/`, `BUILD_INFO.json` beside it | 80,701,241 / 103,805,146 | needs native run |
| `kassiber-cli-windows-x64.zip` | one-file `kassiber.exe` + `BUILD_INFO.json` | `kassiber.exe` + `BUILD_INFO.json` | 76,666,370 | needs native run |
| `kassiber-windows-x64.msi`, `.exe` | `binaries/kassiber-cli-x86_64-pc-windows-msvc.exe` + `bin/kassiber.exe` (PATH copy) | same, Rust | 82,616,320 / 79,044,700 | needs native run |
| `kassiber-<version>-source.json`, `-tag.txt`, `-notes.md` | approved revision, signed Git tag and changelog | signed manifest entries | — | release only |
| `kassiber-<version>-manifest.txt` (+ `.sig`) | SHA-256 of every asset; OpenSSH signature | unchanged | — | generated locally, unsigned |

The desktop rows describe the Tauri bundles of that comparison. Releases now
package the Rune app (`crates/kassiber-desktop`) under the same file names and
sidecar paths; see [prerelease binaries](prerelease-binaries.md).

No release artifact carries an SBOM today; the Rust build does not add one.
Channel renderers consume these assets: AUR (`kassiber-release render-aur`) and Nix
(`kassiber-release render-nix`) install the binary as `/usr/bin/kassiber`
(`$out/bin/kassiber` in Nix) and depend on `gcc-libs` / `stdenv.cc.cc.lib`
instead of zlib; Homebrew is unchanged.

Bundled sidecar names keep the Rust target triples, so the desktop app's
supervisor (`bundled_sidecar` in `crates/kassiber-desktop/src/daemon.rs`), the
macOS bundle launcher (`crates/kassiber-desktop/packaging/macos/kassiber-launcher`),
the Linux `/usr/bin/kassiber` forwarder and the Windows PATH copy find the Rust
binary unchanged.

## Linux x86_64

`scripts/build-linux-x64-rust-artifacts.sh` runs the CI Linux packaging steps
locally and writes `dist/linux-x64/`. It builds on the host, not in the release
container, so its binaries follow the host's glibc and toolchain; use
`scripts/reproduce.sh` to rebuild release bytes. It preflights `dpkg-deb`, `rpmbuild`/`rpm2cpio`/`cpio`,
`appimagetool` and an AppImage runtime file (`--appimage-runtime`) and stops
unless `--allow-partial` is given. `--proof-programs` names the folder with the
[proof programs](kassiber-proof.md#building), because every package carries
`kassiber-proof`. It never downloads anything itself, and the
desktop packaging script hands appimagetool the runtime file so it does not
either.

### glibc floor and crypto linkage

Release builds run on `ubuntu-22.04` (glibc 2.35), the floor the deb and rpm
metadata declare. The floor check reads the non-weak version needs
(`readelf -V`; weak needs such as Rust's `pidfd_spawnp@GLIBC_2.39` do not stop
the loader) and prints the `objdump -T` maximum for the record. A build on a
newer host fails it; on this machine (glibc 2.44) the binary needs
`__isoc23_strtol@GLIBC_2.38` (C code compiled against glibc 2.38+ headers) and
`atan2f`/`log10f`/`acosf@GLIBC_2.43`. The desktop job runs the same check on
`kassiber-ui` and on the sidecar before packaging the deb and the AppImage.

SQLCipher links vendored OpenSSL statically on Linux and Windows
(`bundled-sqlcipher-vendored-openssl`) and CommonCrypto on macOS
(`bundled-sqlcipher`). The Linux binary therefore links only `libc.so.6`,
`libm.so.6`, `libgcc_s.so.1` and the loader. On macOS, a set `OPENSSL_DIR`
(or `OPENSSL_LIB_DIR`/`OPENSSL_INCLUDE_DIR`/`OPENSSL_STATIC`) would make
`libsqlite3-sys` link that OpenSSL, typically Homebrew's `libcrypto`, which
loads on the build Mac only. `build-rust-cli.sh` unsets those variables for the
macOS build and its `otool -L` check refuses any non-system dylib.

### Reproducibility

You can check the Linux x86-64 binaries for releases built with the pinned
container. Use a clean Git checkout of the exact release tag. Tags before
this workflow (including `v1.0.0-alpha.6`) used a different build environment.
Download `kassiber-cli-linux-x64.tar.gz` and `kassiber-linux-x64.deb` from
the same release into one directory. Before comparing, [authenticate both
downloads against the signed manifest](release-signing.md#user-verification)
using a trusted installation of Kassiber or OpenSSH. Stop if either check
fails. Replace `DIR` with that directory and run

```sh
scripts/reproduce.sh --compare DIR
```

Use Bash, Git and a local Docker or Podman engine with access to the checkout
and downloads. The build downloads tools and dependencies. Linux x86-64 is
the tested host. Apple Silicon needs `linux/amd64` emulation, which can be
slow and has not been verified here. Hashing and extraction run inside the
container. A remote Docker context would resolve bind mounts on the remote host.
Use real directories for both Cargo targets and `target/reproduce`. Each run uses fresh
Cargo build directories to avoid reusing OpenSSL with a previous tag's build
timestamp. Each run prints and retains its own directory under
`target/reproduce/` so concurrent runs compare their own binaries. You can
remove that directory after checking the hashes. The registry cache is shared.

The script rebuilds two executables, prints SHA-256 hashes and compares three
files byte for byte. The CLI must match both the standalone copy in the tarball
and the backend bundled in the desktop deb. The UI must match
`/usr/bin/kassiber-ui` in the same deb. All three comparisons must report
`identical` and the script must exit successfully. Package metadata, scripts and
other files are outside this check. The comparison runs offline in a read-only
container with a 512 MiB temporary filesystem for the three extracted files.
If they exceed this limit, extraction fails and the comparison stops.

Pass `--channel` if the release was not built as `prerelease`
(`kassiber --version` shows the channel; CI builds tags as `prerelease` and
pull requests as `dev`).

Release CI and `scripts/reproduce.sh` build the same way: through
`scripts/release-container.sh`, in the image `packaging/reproducible/Dockerfile`
describes. The following build inputs are fixed:

- the base image by digest (Ubuntu 22.04, the glibc floor), and the C
  compiler and system libraries by an Ubuntu archive snapshot. Before installing
  TLS roots, the image checks Ubuntu's signatures and the pinned SHA-256 of
  each suite's `InRelease` file. Both package installs use these same indexes;
- rustup by version and checksum, and the toolchain by `rust-toolchain.toml`;
- the paths: the checkout is always `/kassiber`, Cargo's registry `/cargo`,
  and the target directories are the defaults under the checkout. A fixed
  path is the only fix for two inputs Rust flags cannot reach: vendored
  OpenSSL's `ENGINESDIR`/`MODULESDIR` point into Cargo's `OUT_DIR`
  (`openssl-src` offers no override), and Cargo hashes the absolute path of
  the desktop's out-of-workspace `crates/extension-sdk` and `crates/qr-frames` into their
  crate metadata;
- the commit inputs, which come from the host because the image has no Git:
  `SOURCE_DATE_EPOCH` is the commit time (vendored OpenSSL embeds a `built on:`
  stamp otherwise), and `KASSIBER_COMMIT`, the desktop's commit stamp, is
  exactly seven characters (`git rev-parse --short` grows in a clone where
  seven are ambiguous).

`scripts/build-rust-cli.sh` and `scripts/build-desktop-release.sh` add what
holds on every platform: `--remap-path-prefix` maps the checkout to
`/kassiber` and Cargo's home to `/cargo` (in `CARGO_ENCODED_RUSTFLAGS`, so
paths with spaces stay intact; a caller's own `RUSTFLAGS` or
`CARGO_ENCODED_RUSTFLAGS` join them and become a rebuild input, and the
container passes none), and the binaries carry no debug info and,
outside macOS, no symbols. The desktop's release profile keeps line tables
for local runs; the script turns them off. Its fallback to a checkout-built
CLI, the only runtime use of its build path, exists in agent-tooling builds
only (`daemon::BUILD_CRATE_DIR`), and the Kraken seed path `crates/rates`
reports is checkout-relative.

For [PR #1043, commit `62d2d5ee3`](https://github.com/bitcoinaustria/kassiber/actions/runs/49790222587),
a fresh local build matched the standalone CLI and desktop UI in the `dev`
CI artifacts. That comparison predates the bundled CLI check. Each release
can be checked independently.

Checked on 2026-12-16: two clean clones at different host paths built in the
container gave identical CLI and desktop binaries. Before the container, the
same check on the host (2026-12-15) gave identical files only at the same
path. A 2026-12-16 test also built both binaries for `x86_64-pc-windows-gnu`
with mingw-w64 in a container, identically from two host paths, once
`crates/secrets` linked `kernel32` in lower case; Windows releases still build
with MSVC on a Windows runner.

Not reproducible yet:

- the packages around the binaries: the deb, rpm and AppImage, and the CLI
  archive's `BUILD_INFO.json`, which records the CI run id. The archive itself
  is deterministic for a given `BUILD_INFO.json` (GNU tar with sorted names,
  fixed owner, `--mtime` from `SOURCE_DATE_EPOCH`, and `gzip -n`);
- macOS and Windows downloads. They build natively on their runners, and
  their signatures differ on every signing; a comparison has to remove the
  signature first.

No CI job rebuilds a release to check it yet.

### Verification on this machine

Run on 2026-11-07, commit `dc9b62a48`, glibc floor overridden to the host's
2.44 (so these artifacts are not publishable):

- `scripts/smoke-packaged-cli.sh` passed: `--version`/`--help`, status before
  and after `init` (plaintext book), daemon handshake, bundled Kraken import
  (255,181 rows), `secrets init` (book header no longer `SQLite format 3`; a
  passphrase-less status refused with `interaction_required`) and status with
  `--db-passphrase-fd`, the Austrian moving-average journal and E1kv XLSX
  export, descriptor derivation.
- The packaged no-egress check (then `tests/test_packaged_cli_no_egress.py`,
  now `scripts/check-packaged-cli-no-egress.sh`) passed against the packaged binary:
  launch, fresh status, status with saved `.invalid` Esplora and loopback
  Electrum backends, SQLCipher status, and a daemon answering display reads
  and then idling 8 s, under a seccomp filter that kills the process on any
  IPv4/IPv6/packet socket (loopback included) or `io_uring_setup`, with libc's
  resolver calls recorded by an `LD_PRELOAD` shim. Its controls show both
  watchers fire, and a user-triggered `wallets sync` of the packaged binary
  against a loopback Esplora dies on its first socket.
- The CLI archive and the Tauri desktop deb were built (the deb natively by
  Tauri's bundler). The deb's sidecar is byte-identical to the smoked CLI
  binary, the broker and `BUILD_INFO.json` sit beside it, and `kassiber-ui`
  itself needs no glibc newer than 2.34 even from this host. Rebuilding the
  archive from the same inputs gave the same SHA-256.
- The stripped binary is 125,047,552 bytes (156 MB unstripped); the CLI
  archive shrinks 45% and the desktop deb 40% against the Python artifacts.
  About 15 MB of the binary is the embedded Kraken rate history.

### Missing tools (not downloaded)

| Tool | Needed for | Source |
| --- | --- | --- |
| `dpkg-deb` (`dpkg`) | CLI `.deb`; desktop `.rpm` (repacked from the deb) | Arch `dpkg` package / Ubuntu base |
| `rpmbuild`, `rpm2cpio` (`rpm-tools`) | CLI and desktop `.rpm` | Arch `rpm-tools` |
| `appimagetool` and the AppImage type-2 runtime | AppImage | the GitHub releases the prerelease workflow pins by SHA-256 (`APPIMAGETOOL_*`, `APPIMAGE_RUNTIME_*`) |
| Ubuntu 22.04 build environment (docker group membership or an `ubuntu:22.04` image with Rust 1.99.1 and `pkg-config libfontconfig1-dev libwayland-dev libxkbcommon-dev libudev-dev`) | a floor-compliant local build | CI's `ubuntu-22.04` runner already provides it |

## Signing

Local test builds remain unsigned. For Alpha.9 and later follow the
[two release approvals](release-signing.md#creating-a-signed-release).
The release matrix pins the reviewed commit and tree. The final v1 manifest
covers the packages, proof archive, changelog, source JSON and archived Git
tag. This establishes source attribution. The scoped rebuild checks above
are a separate test.

## macOS arm64 (needs a native run)

The desktop builds for macOS 13.0 or later, the minimum for Rune's native Metal renderer.
The desktop workspace sets `MACOSX_DEPLOYMENT_TARGET` in `.cargo/config.toml`. The app
bundle declares the same minimum in `LSMinimumSystemVersion`. This also applies to the
packaged CLI, which uses the signed desktop executable for Touch ID. Ordinary
CLI commands run the sidecar directly.

The sidecar keeps the earlier Python sidecar's file name, location and signing
identifier: `Contents/Resources/binaries/kassiber-cli/kassiber-cli-aarch64-apple-darwin`,
identifier `kassiber-cli-aarch64-apple-darwin`, Bitcoin Austria's team. The
Touch ID helper's code requirement pins exactly that identifier and team, and
Keychain items the signed Python sidecar wrote stay readable without a prompt
only for the same pair. `kassiber-release macos sign` already signs every
Mach-O under its file name; `verify` now also refuses an app whose sidecar is
missing from that location or signed under another identifier.
`build-rust-cli.sh` ad-hoc signs the binary under that identifier after
stripping, and the desktop packaging (`crates/kassiber-desktop/packaging/macos/build-app.sh`)
re-signs it under the same identifier after its own `strip -x`, then seals the bundle.

On macOS `scripts/build-rust-cli.sh` sets `KASSIBER_BUNDLED_OI=1` at build
time and builds `crates/oi-worker` separately with its locked dependencies.
Keep `kassiber-oi` beside the CLI in the preview archive and the app.
The app packager checks its architecture, linkage and minimum OS, signs it
ad hoc and runs a sandboxed calculation. The release signer requires it
in the Mach-O inventory and signs it with hardened runtime and no entitlements.
The installed CLI and desktop daemon both use that copy. Ordinary Cargo
builds embed the worker for development.

Rust's own Mach-O stripping goes through rustup's `rust-objcopy`, which in a
minimal toolchain cannot load `libLLVM.dylib` and only warns. The build
therefore links unstripped and runs Xcode's `strip -x`, then re-signs. (Adding
the `llvm-tools` rustup component would also fix `rust-objcopy`.)

The release and local app scripts call `scripts/build-macos-fido.sh`. Install
CMake and pkg-config alongside Xcode command line tools and rustup. At build
time the helper downloads SHA-256-pinned libfido2, libcbor and the same
openssl-src archive locked in Cargo. It builds static archives for USB
support, with PC/SC, NFC and OpenSSL socket and dynamic module support
disabled. The daemon links them with `kassiber-store/macos-static-fido`.
SQLCipher continues to use CommonCrypto. The app needs no separate runtime
installation and keeps hardened library validation.

On an Apple Silicon Mac, build and check the app with

```bash
./scripts/build-macos-arm64-app.sh --no-backup          # local "Kassiber Dev" app
codesign -d --verbose=2 "dist/macos-arm64/Kassiber Dev.app/Contents/Resources/binaries/kassiber-cli/kassiber-cli-aarch64-apple-darwin"
# Identifier=kassiber-cli-aarch64-apple-darwin
```

The release path is the CI macOS leg plus the [macOS release runbook](macos-release.md)
(`kassiber-release macos prepare`, `macos sign`, `notarize`, `verify
--smoke`). Still to prove natively: the strip/re-sign step, the bundled
sidecar's identifier after packaging, Touch ID unlock against a Developer ID
signed Rust sidecar, and Keychain continuity for items the Python sidecar wrote.

## Windows x86_64 (needs a native run)

`scripts/build-windows-x64-rust-app.sh` mirrors the CI Windows legs in Git
Bash (MSVC build tools, rustup, `jq` for the smoke's JSON assertions, 7-Zip,
WiX Toolset v3 and NSIS):

```bash
./scripts/build-windows-x64-rust-app.sh --proof-programs ../proof-programs
```

It builds and smokes `kassiber.exe` (operator unlock included), writes the CLI
zip, builds the Rune app and runs
`crates/kassiber-desktop/packaging/windows/build-installers.sh`, which stages
the sidecar and the PATH copy `bin/kassiber.exe` and builds the MSI and NSIS
setup into `dist/windows-x64/`.
The Rune app links an 8 MB main-thread stack on Windows
(`crates/kassiber-desktop/build.rs`), matching macOS and Linux. Windows'
1 MB default crashed 1.0.0-alpha.3 before its first frame (#1009). A macOS
release build run under `ulimit -s 1024` reproduces that budget, since macOS
sizes the main thread from the stack limit.
Nothing on Windows has been run for this change: the build, the SQLCipher
open, the keyring formats and the installers all need that run. The
OS-level no-egress check is Linux-only.

## CI changes

- `build-cli` writes `BUILD_INFO.json` with the release tool
  (`kassiber-release build-info`), takes the product version from the
  backend crate, and builds, smokes and packages the Rust binary. Linux runs
  the no-egress check. The smoke's JSON assertions use `jq`, and the no-egress
  check is shell plus a compiled seccomp watcher and resolver shim; nothing in
  the job needs Python.
- `build-desktop` refuses a staged `_internal/` payload, requires
  `BUILD_INFO.json` beside the sidecar, builds the Rune app without agent
  tooling and runs the packaging scripts under
  `crates/kassiber-desktop/packaging/`; on Linux they run the glibc floor check
  on the app and on the sidecar.
- Path filters follow the Rust inputs (`crates/**`, embedded data, skill
  references and the build scripts).
