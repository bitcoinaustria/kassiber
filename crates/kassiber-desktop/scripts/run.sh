#!/usr/bin/env bash
# Build and open the desktop app against a Kassiber book.
#
#   crates/kassiber-desktop/scripts/run.sh --data-root /path/to/book/data [rune args…]
#   crates/kassiber-desktop/scripts/run.sh --demo [--lang de]
#   crates/kassiber-desktop/scripts/run.sh --demo-signet [--simulate bitbox|trezor] [--lang de]
# Enable Pro in Settings → Experimental in the running app.
# --demo creates a fresh offline copy of the bundled book in a private directory.
# --demo-signet creates a tiny offline book with spendable synthetic observations.
#
# Use a disposable copy of a book (see docs/reference/testing.md): the app runs the real
# daemon, and its buttons (refresh, rate refresh, journal processing, book switching, note
# edits) act on that book. Preference files are isolated in a scratch directory so the
# account's default Kassiber state root is not read or written.
#
# Headless instead of a window: add `--snap out.png --size 1440x900 [--scene <name>]`
# (scenes are listed in src/main.rs), or `--script scripts/<file>.json --video out.mp4`.
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
repo="$(cd "$here/../.." && pwd)"

demo=
signer_scene=
if [[ ${1:-} == --demo || ${1:-} == --demo-signet ]]; then
  demo=$1
  shift
  if [[ $demo == --demo-signet && ${1:-} == --simulate ]]; then
    case "${2:-}" in
      bitbox|trezor) signer_scene="wallets-setup-$2" ;;
      *) echo "--simulate expects bitbox or trezor" >&2; exit 2 ;;
    esac
    shift 2
  fi
  for arg in "$@"; do
    case "$arg" in
      --simulate|--simulate=*)
        echo "use --simulate bitbox or --simulate trezor directly after --demo-signet" >&2
        exit 2 ;;
      --data-root|--data-root=*|--project|--project=*|--kassiber-bin|--kassiber-bin=*|--demo|--demo-signet|--scene|--scene=*|--route|--route=*)
        echo "$demo selects its own book, route and paired daemon" >&2
        exit 2 ;;
    esac
  done
  export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
elif ! printf '%s\n' "$@" | grep -qx -- '--data-root' || printf '%s\n' "$@" | grep -Exq -- '--demo(-signet)?'; then
  echo "usage: $0 --data-root <book data root> [rune args…]" >&2
  echo "       $0 (--demo | --demo-signet) [--lang de]" >&2
  echo "  (pass a disposable copy: the daemon opens and can write that book)" >&2
  exit 2
fi

cd "$here"
cargo_cmd=(cargo)
if ! cargo --version >/dev/null 2>&1 && command -v mise >/dev/null 2>&1; then
  cargo_cmd=(mise exec rust@1.99.1 -- cargo)
elif ! command -v cargo >/dev/null 2>&1; then
  echo "Install Rust with rustup (https://rustup.rs) and restart your terminal." >&2
  exit 1
fi

if [[ -n $demo ]]; then
  export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo/target/demo}"
  # Keep the demo helpers quick to build. Only the desktop runs the frame loop.
  "${cargo_cmd[@]}" build --manifest-path "$repo/Cargo.toml" -p kassiber --locked
  if [[ $demo == --demo-signet ]]; then
    # Only the generator needs the BDK test hook. Keep the full test harness
    # and its separately downloaded fixtures out of a fresh checkout.
    "${cargo_cmd[@]}" build --manifest-path "$repo/Cargo.toml" -p kassiber-wallets --locked \
      --example pro_demo --features pro,test-hooks
  fi
  export KASSIBER_BIN="$CARGO_TARGET_DIR/debug/kassiber"
else
  export KASSIBER_BIN="${KASSIBER_BIN:-$repo/target/release/kassiber}"
fi
if [[ ! -x "$KASSIBER_BIN" ]]; then
  echo "kassiber binary not found at $KASSIBER_BIN; build it with: cargo build --release -p kassiber" >&2
  exit 1
fi

# Exercise the same optimized UI for demos and disposable books, with Rune tooling.
"${cargo_cmd[@]}" build --release --locked
target="${CARGO_TARGET_DIR:-$here/target}"

if [[ -n $demo ]]; then
  # Rustup and Cargo need the user's home for the build. Isolate both app
  # processes afterwards, including macOS settings resolved relative to HOME.
  umask 077
  scratch="$(mktemp -d /tmp/kassiber-demo.XXXXXXXX)"
  scratch="$(cd -P "$scratch" && pwd -P)"
  export HOME="$scratch/home" USERPROFILE="$scratch/home"
  export XDG_DATA_HOME="$scratch/share" XDG_CONFIG_HOME="$scratch/config" XDG_STATE_HOME="$scratch/state" XDG_CACHE_HOME="$scratch/cache"
  export KASSIBER_NO_EGRESS=1 KASSIBER_DISABLE_UPDATE_CHECK=1 KASSIBER_STATE_ROOT="$scratch/state"
  export KASSIBER_DEMO_ROOT="$scratch/books" KASSIBER_DESKTOP_SCRATCH_PREFS="$scratch/prefs"
  unset KASSIBER_OFFLINE_PREFERENCE_FILE KASSIBER_AGENT_ACCESS_FILE KASSIBER_UPDATE_PREFERENCE_FILE
  unset KASSIBER_UPDATE_CACHE_FILE KASSIBER_DEMO_DATA_ROOT KASSIBER_DATA_ROOT KASSIBER_DEV_DATA_ROOT
  export KASSIBER_APPROVED_IMPORT_PROJECTS_FILE="$scratch/prefs/approved-projects.json"
  export KASSIBER_WALLET_BACKEND_LOOKUP_FILE="$scratch/prefs/wallet-backend-lookup.json"
  export KASSIBER_DESKTOP_PREFS_TOOLING=1 KASSIBER_DESKTOP_PREFS_FILE="$scratch/prefs/desktop-ui.json"
  mkdir -p "$HOME" "$KASSIBER_DESKTOP_SCRATCH_PREFS"
  echo "Offline demo: $scratch" >&2
  echo "Desktop (release): $target/release/kassiber-desktop" >&2
  if [[ $demo == --demo-signet ]]; then
    "$target/debug/examples/pro_demo" "$scratch/signet"
    "$KASSIBER_BIN" --data-root "$scratch/signet" journals process >/dev/null
    # This synthetic book has already completed setup. Keep its temporary
    # launch target out of the user's saved books, including on macOS.
    cat > "$KASSIBER_DESKTOP_PREFS_FILE" <<'JSON'
{"schemaVersion":2,"lastRoute":"/connections","ui":{
  "launchBook":{"target":"launch","encrypted":false,"customBackend":false},
  "assistantPanelOpen":false,"assistantClosedBar":"hidden"
}}
JSON
    if [[ -n $signer_scene ]]; then
      set -- --data-root "$scratch/signet" --scene "$signer_scene" "$@"
    else
      set -- --data-root "$scratch/signet" --scene route --route /connections/treasury "$@"
    fi
  else
    # Use the app's own demo session so it marks sample data as such and
    # evaluates coverage at the end of the demo instead of today's date.
    set -- --scene demo-route --route /connections "$@"
  fi
fi

prefs="${KASSIBER_DESKTOP_SCRATCH_PREFS:-${XDG_RUNTIME_DIR:-/tmp}/kassiber-desktop-prefs}"
mkdir -p "$prefs"
export KASSIBER_OFFLINE_PREFERENCE_FILE="${KASSIBER_OFFLINE_PREFERENCE_FILE:-$prefs/offline-mode.json}"
export KASSIBER_AGENT_ACCESS_FILE="${KASSIBER_AGENT_ACCESS_FILE:-$prefs/agent-access.json}"
export KASSIBER_UPDATE_PREFERENCE_FILE="${KASSIBER_UPDATE_PREFERENCE_FILE:-$prefs/update.json}"
export KASSIBER_UPDATE_CACHE_FILE="${KASSIBER_UPDATE_CACHE_FILE:-$prefs/update-cache.json}"
# The inspector treats an explicitly supplied desktop file as the source of the
# Time Machine setting. Never silently give it a previous preview's setting.
inspecting=false
for arg in "$@"; do
  case "${arg%%=*}" in
    --inspect-socket|--inspect-background) inspecting=true ;;
  esac
done
if [[ "$inspecting" == false ]]; then
  export KASSIBER_DESKTOP_PREFS_FILE="${KASSIBER_DESKTOP_PREFS_FILE:-$prefs/desktop-ui.json}"
fi

exec "$target/release/kassiber-desktop" "$@"
