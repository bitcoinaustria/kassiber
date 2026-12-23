# Sourced by the two native packaging scripts from the checkout root.
# Developer builds can omit the guest. The release matrix supplies it explicitly.
proof_args=()
if [ -z "${KASSIBER_LEDGER_ELF+x}" ]; then
  if [ "${channel:-dev}" != dev ]; then
    echo "A release build requires KASSIBER_LEDGER_ELF" >&2
    exit 1
  fi
  return
fi
if [ ! -f "$KASSIBER_LEDGER_ELF" ] || [ ! -s "$KASSIBER_LEDGER_ELF" ]; then
  echo "Missing or empty calculation program: $KASSIBER_LEDGER_ELF" >&2
  exit 1
fi
guest_dir=$(cd "$(dirname "$KASSIBER_LEDGER_ELF")" && pwd -P)
KASSIBER_LEDGER_ELF=$(native_path "$guest_dir/$(basename "$KASSIBER_LEDGER_ELF")")
export KASSIBER_LEDGER_ELF
proof_args=(--features ledger-proof)
if command -v cygpath >/dev/null 2>&1; then
  # The CPU prover is portable, but its unused actor client imports UnixStream.
  # Use a private, checksum-verified source override, never edit Cargo's cache.
  mkdir -p "$ROOT/target"
  win_src="$(mktemp -d "$ROOT/target/prover-win.XXXXXXXX")"
  trap 'rm -rf "$win_src"' EXIT
  cargo fetch --locked --target x86_64-pc-windows-msvc --manifest-path dev/report-proof/prover/Cargo.toml
  bash dev/report-proof/windows-source.sh "$win_src"
  proof_args+=(--config "paths=[\"$(cygpath -am "$win_src/risc0-zkvm-3.2.0")\"]")
  # Include the MSVC runtime, including the C++ standard library. Only pass
  # this to target crates, never to the host's procedural macros.
  rustflags+="$sep-Ctarget-feature=+crt-static"
  # MSVC requires C++20 for the generated kernels' designated initializers.
  # cc appends CXXFLAGS after risc0-build-kernel's /std:c++17. Last flag wins.
  export CXXFLAGS_x86_64_pc_windows_msvc="${CXXFLAGS_x86_64_pc_windows_msvc:-} -EHsc -bigobj -DNOMINMAX -std:c++20"
fi
