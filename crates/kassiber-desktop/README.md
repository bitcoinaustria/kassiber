# Kassiber desktop

Kassiber's desktop app: a native Rust UI built with [Rune](https://github.com/anomalyco/rune),
Anomaly's GPU-rendered UI framework. It runs the bundled `kassiber` binary as its daemon and
speaks the same JSONL protocol the CLI's other front ends use, so every accounting decision
stays in the backend crates. The UI is in English and Austrian German.

This crate is its own Cargo workspace with its own `Cargo.lock`. The root workspace excludes it,
so Rune and its graphics stack never enter the backend's dependency tree. Rune is pinned by git
revision (`Cargo.toml`) and supplies the graph compositor's GPU API directly. It builds
with the repository's toolchain (`rust-toolchain.toml` at the root).

Read from the repository root:

| Path | What |
| --- | --- |
| `assets/i18n/locales/{en,de}/*.json` | the i18next bundles, embedded at build time (`src/i18n.rs`) |
| `assets/logos/integrations/` | connection and rail logos (`src/logos.rs`, `src/overview/catalog.rs`) |

The fonts (`assets/fonts/`, DM Sans and JetBrains Mono) and the app icons
(`packaging/icons/`) are this crate's own. The icon is the wordmark's K standing on the
dawn's planet rim, the same art as the website's `kassiber-icon.svg`; `icon.svg` is its
source, and the PNG, `.icns` and `.ico` files are rasters of it (the `-dark` files are the
same image). The `.icns` sits the tile on macOS's 824 px icon grid inside the 1024 canvas, so
it matches other apps in the Dock; the other formats fill the canvas.

## Run it

For an [offline Pro demo](../../docs/reference/kassiber-pro.md#try-the-offline-demos),
run either command at the repository root. Both create isolated temporary
books, build the paired binaries and block network requests in the app.
Both launch the optimized release desktop with Rune tooling. The demo daemon
and Signet generator use the dev profile to keep rebuilds quick.

```bash
bash crates/kassiber-desktop/scripts/run.sh --demo-signet --lang de  # Single-sig and 2-of-2, PSBT drafts, RBF and CPFP
bash crates/kassiber-desktop/scripts/run.sh --demo --lang de         # The full sample book and history
```

Open **Settings → Experimental → Kassiber Pro** to turn on
[external Bitcoin signing, PSBT exchange and explicit broadcast](../../docs/reference/kassiber-pro.md).
Use test funds only. Each demo starts in watch-only mode with fresh preferences.
**Device sync** enables **Sync & devices** independently of Pro. **Share
transactions** adds local PSBT exchange in Pro. The offline demos cannot connect.
Both modes support public account import using Rust USB drivers and QR codes.
You can [group Bitcoin accounts](../../docs/reference/kassiber-pro.md#group-accounts-under-a-wallet)
and inspect [local signature history](../../docs/reference/kassiber-pro.md#signers-and-history)
from an outgoing transaction. All Linux desktop builds
need libudev and libusb development files (Debian `libudev-dev` and
`libusb-1.0-0-dev`), libclang and Linux headers for V4L2 capture (Debian
`libclang-dev` and `linux-libc-dev`). USB permissions depend on the vendor's udev rules.
The launcher and packaged app use the same opt-in setting.

```bash
cargo build --release -p kassiber              # from the repository root: the daemon
cp -a <a disposable book>/ /tmp/rune-try/       # see docs/reference/testing.md
crates/kassiber-desktop/scripts/run.sh --data-root /tmp/rune-try/data
```

`scripts/run.sh` builds the app (`cargo build --release`, with agent tooling) and starts it on
that book, with every preference file in a scratch directory
(`$KASSIBER_DESKTOP_SCRATCH_PREFS`, default `/tmp/kassiber-desktop-prefs`), so the account's
own Kassiber state root is neither read nor written. The daemon opens the book you pass and its
buttons act on it: use a copy. Turn offline mode on (`kassiber offline on` with the same
preference file) or set `KASSIBER_NO_EGRESS=1` when you want no network at all.

With `--inspect-socket`, the launcher skips the automatic desktop preferences file.
On macOS, set `KASSIBER_DESKTOP_PREFS_FILE` explicitly to the absolute path of a
saved preview preferences file to test Time Machine exclusions on the disposable
book. Otherwise the inspector leaves exclusions unchanged.

On launch the app makes only local reads. Network actions (book refresh, rate refresh,
connection tests, graph lookups) run when you press them, or under the narrowly scoped
exceptions in [privacy and security](../../docs/reference/privacy-and-security.md).

macOS builds require macOS 13 (Ventura) or later for Rune's native Metal renderer.

Linux builds need `pkg-config`, fontconfig and the Wayland client headers
(`libfontconfig1-dev libwayland-dev libxkbcommon-dev`), the USB and camera
build dependencies above, and Vulkan, libusb 1.0 and libudev at run time.
Reading a hardware wallet needs the vendor’s udev rules.

## Checks

```bash
packaging/ci/rune-checks.sh --skip-scenes                     # fmt, clippy (both feature sets), tests
packaging/ci/rune-checks.sh --kassiber-bin ../../target/debug/kassiber   # + the scene check
```

- `cargo fmt --check`, then `cargo clippy --all-targets -- -D warnings` with default features
  (agent tooling) and with `--no-default-features --features pro` (the shipped configuration).
- `cargo test --release`: the unit tests. They use disposable roots and make no network calls. The redaction test reads the backend's scanner corpus, locked test data that `scripts/fetch-test-data.sh` (repository root) puts in place.
- The scene check (`src/checks.rs`, `#[ignore]`d in plain test runs) renders the scenes
  headless against a disposable book and fails on accessibility-tree problems and missing
  translations. It runs offline with `KASSIBER_NO_EGRESS=1` in a temporary `HOME`. The
  long-value and fee acceleration scenes (`wallets::scene_page`) only count when they draw the wallets
  list, or the demo wallet's page they open. The default empty book has neither a wallet nor a
  book identity, so the launcher marks it (`KASSIBER_SCENE_CHECK_DEFAULT_BOOK=1`) and those
  scenes are skipped there by name. With `--book <data root>` they must draw their page: a book
  without the wallet, or a render of Welcome or another page, fails the check. Pass the regtest
  demo or the render seed to cover them.

`scripts/quality-gate.sh` runs the first form; CI's "Desktop app" job runs it on macOS, Linux
and Windows. The scene check is not in CI yet: on an empty book every Transactions scene waits
out its 30 s load deadline, so a full run takes hours (see `TODO.md`). `RUNE_CHECK_SCENES=a,b`
limits it to named scenes, and each render is logged as `scene check: <name> (<lang>)`.

## Headless tooling

Builds with the `tooling` feature (the default) take Rune's agent
arguments; shipped builds (`--no-default-features --features pro`) refuse them.

```bash
bin=target/release/kassiber-desktop
$bin --data-root … --snap out.png --size 1440x900 --scene transactions
$bin --data-root … --tree tree.json --scene detail-tax          # the accessibility tree
$bin --data-root … --script scripts/txs-sort.json --out frames/ --trace run.jsonl
$bin --data-root … --lang de --snap de.png --scene transactions
```

- **Scenes** are named states for snapshots and the parity harness. Each area lists its own in
  a `SCENES` table (`crate::app::Scene`); `all_scenes` in `src/main.rs` collects them. Scenes
  marked `SYNTHETIC` inject sample state the demo book can't reach; nothing they inject is
  written to the book unless the scene name says so.
- On a disposable Signet demo, the tooling scenes `wallets-setup-bitbox`
  and `wallets-setup-trezor` let you simulate reading account 0. Each uses
  distinct public test accounts for all seven script types. For a 2-of-2
  simulation, choose Multisig, reduce the signer count to two and select
  USB for the second slot to read the other simulated device. Launch with
  `bash crates/kassiber-desktop/scripts/run.sh --demo-signet --simulate bitbox`
  or replace `bitbox` with `trezor`. The regular daemon checks the account and
  derives the addresses. USB access and wallet creation are disabled in
  these scenes. Append `-review` to open the result directly. Use
  `wallets-import-sparrow` and `wallets-import-review` for the file import
  form and its local review.
- **Scripts** (`scripts/*.json`, `scripts/a11y/`) are recorded input sequences: clicks, keys,
  waits and captures.
- **Fixtures** (`parity/fixtures.json`, read by `src/fixtures.rs`) name the demo-book rows
  scenes use, so a scene asks for `{fx:full}` instead of hardcoding an id, and define named
  book variants that a scene builds on a temporary copy of the book (`fixtures::use_book`).
  `tools/demo-fixtures.py resolve <book>` rewrites the ids for a new demo book.

## Parity harness

`parity/` drove this app and the removed Tauri app into the same state on identical copies of
the regtest demo book, captured each scene and diffed pixels, text layout, controls and
containers. It still runs against a separate checkout of the last commit with `ui-tauri/`
(`PARITY_TAURI_CHECKOUT`); setup and usage are in [parity/README.md](parity/README.md), the
last measured results in [docs/parity.md](docs/parity.md).

## Packaging

| Script | Output |
| --- | --- |
| `packaging/macos/build-app.sh` | `Kassiber.app` (arm64), the shape `kassiber-release macos sign/notarize/verify` takes |
| `packaging/linux/build-packages.sh` | the `kassiber` .deb and an AppImage |
| `packaging/windows/build-installers.sh` | the MSI and NSIS installers |

Each installs the app, built with `--no-default-features --features pro`, as `kassiber-ui` beside the
`kassiber` sidecar and terminal launcher; the macOS and Windows scripts also check that the
binary refuses headless arguments. `packaging/licenses/inventory.sh` lists every locked package with its licence from
local data only. See [Rust packaging](../../docs/reference/rust-packaging.md) and
[macOS release](../../docs/reference/macos-release.md).

## Layout

| Path | What |
| --- | --- |
| `src/main.rs`, `src/app.rs` | entry point, fonts, scene table; app state, request tags, cached reads, navigation |
| `src/daemon.rs`, `src/kinds.rs` | the daemon child process and its JSONL protocol; the desktop kind allowlist |
| `src/i18n.rs`, `src/format.rs`, `src/theme.rs` | i18next subset over the shared bundles; `Intl`-compatible formatting; design tokens |
| `src/shell/`, `src/ui/`, `src/ui.rs` | sidebar, title bar, search, popovers, overlays; shared widgets |
| `src/overview/`, `src/chart/` | Overview and the BTC activity chart |
| `src/transactions/`, `src/txdetail/` | Transactions workbench; the transaction detail panel and graph |
| `src/wallets/`, `src/review/`, `src/custody/`, `src/provenance/`, `src/reports/` | the other screens |
| `src/settings/`, `src/assistant/`, `src/onboarding/` | Settings, the AI assistant, first run and unlock |
| `src/native/`, `src/secrets/`, `src/osleaks/` | OS integration: deep links, notifications, CLI forwarding, updates, credential store, backup exclusion |
| `src/checks.rs` | the scene accessibility and translation check |
| `tools/` | developer tools: the icon generator, logo bounds, click-through and glass checks (stdlib `python3 -I` or Node; not part of the gate) |
| `docs/` | the button rules and inventory (`buttons.md`), parity results; `docs/history/` keeps the November 2026 evaluation records |
