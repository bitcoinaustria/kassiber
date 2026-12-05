#!/usr/bin/env bash
# Snapshot and restore every local Kassiber book on this Mac.
#
# Used before a differently built app (such as the local build from
# scripts/build-macos-arm64-app.sh) first opens the same books, so an
# upgrade or a backend bug can be rolled back. Snapshots verify that none of
# the snapshotted files changed during the copy, which keeps SQLite/SQLCipher
# databases and their WAL files consistent; encrypted books stay encrypted in
# the copy.
set -euo pipefail

# Snapshots hold whole books: keep everything private to this account.
umask 077

APP_ID="at.bitcoinaustria.kassiber"
SNAPSHOT_ROOT="${KASSIBER_SNAPSHOT_DIR:-$HOME/Library/Application Support/$APP_ID-snapshots}"
RETRY_DELAY="${KASSIBER_SNAPSHOT_RETRY_DELAY:-5}"

usage() {
  cat <<EOF
Usage:
  $0 snapshot [--label TEXT] [--if-changed]
  $0 restore SNAPSHOT_DIR
  $0 list
  $0 check

snapshot     Copy every Kassiber state root (skipping run/ and disposable demo
             copies) and every project directory the project catalogs point to
             into a new timestamped snapshot under
               $SNAPSHOT_ROOT
             Verifies the snapshotted files did not change during the copy
             (retrying up to 3 times; exits 4 if files keep changing).
             --if-changed skips the copy when the fingerprint matches the
             newest complete snapshot.
restore      Put a snapshot back. Current data is renamed aside to
             <path>.before-restore-<timestamp>, never deleted.
list         Show complete snapshots, newest last.
check        Exit 3, naming each process and what started it, while a blocking
             Kassiber process runs.

check and snapshot refuse while the Kassiber app, its daemon, the operator
broker, a non-MCP CLI, or an MCP server with open files under a snapshotted
book is running. Idle 'mcp serve' and provider-broker processes with no open
snapshotted files do not block check or snapshot. restore requires every
Kassiber process to be stopped. Keychain items (remembered unlock, AI provider
keys) are not part of a snapshot.
EOF
}

die() {
  echo "$*" >&2
  exit 1
}

if [ "$(uname -s)" != "Darwin" ]; then
  die "This helper manages the macOS Kassiber data locations and must run on macOS."
fi

# The state roots both backends may use on macOS: the native one and the legacy
# home-directory one (Kassiber migrates it on first use, but it can still hold
# books). Only existing directories are listed.
state_roots() {
  local candidate
  for candidate in \
    "$HOME/Library/Application Support/$APP_ID" \
    "$HOME/.kassiber"; do
    if [ -d "$candidate" ]; then
      printf '%s\n' "$candidate"
    fi
  done
}

is_state_root() {
  local target="$1" root
  while IFS= read -r root; do
    [ "$target" = "$root" ] && return 0
  done < <(state_roots)
  return 1
}

# Project directories that live outside a state root. The catalog stores
# `projects[].path`, optionally starting with `~`. JavaScript for Automation
# parses it on every macOS version, without Python or newer plutil modes.
CATALOG_PATHS_JXA='
function run(argv) {
  ObjC.import("Foundation");
  const text = $.NSString.stringWithContentsOfFileEncodingError(argv[0], $.NSUTF8StringEncoding, null);
  if (text.isNil()) throw new Error("unreadable");
  const projects = JSON.parse(text.js).projects;
  if (!Array.isArray(projects)) throw new Error("no projects list");
  const out = [];
  for (let i = 0; i < projects.length; i++) {
    const project = projects[i];
    if (!project || typeof project.path !== "string" || project.path.length === 0) continue;
    if (project.path.includes("\n") || project.path.includes("\r") || project.path.includes("\t")) {
      throw new Error("unsupported project path containing newline or tab");
    }
    out.push(project.path);
  }
  return out.join("\n");
}'

# Verify manifest.json binds the exact sources list, fingerprint, and verify.tsv digest.
VERIFY_MANIFEST_JXA='
function run(argv) {
  ObjC.import("Foundation");
  const manifestPath = argv[0];
  const verifyPath = argv[1];
  const expectedVerifySha = argv[2];
  const expectedFp = argv[3];
  const mText = $.NSString.stringWithContentsOfFileEncodingError(manifestPath, $.NSUTF8StringEncoding, null);
  if (mText.isNil()) throw new Error("unreadable manifest.json");
  const vText = $.NSString.stringWithContentsOfFileEncodingError(verifyPath, $.NSUTF8StringEncoding, null);
  if (vText.isNil()) throw new Error("unreadable verify.tsv");
  const manifest = JSON.parse(mText.js);
  if (!manifest || typeof manifest !== "object") throw new Error("invalid manifest");
  if (manifest.verify_sha256 !== expectedVerifySha) {
    throw new Error("verify_sha256 mismatch");
  }
  if (expectedFp && manifest.fingerprint_sha256 !== expectedFp) {
    throw new Error("fingerprint_sha256 mismatch");
  }
  if (!Array.isArray(manifest.sources)) throw new Error("missing manifest sources");
  const lines = vText.js.split("\n").filter((l) => l.length > 0);
  if (manifest.sources.length !== lines.length) {
    throw new Error("manifest source count mismatch");
  }
  for (let i = 0; i < lines.length; i++) {
    const parts = lines[i].split("\t");
    if (parts.length !== 3) throw new Error("malformed verify.tsv row");
    const entry = manifest.sources[i];
    if (!entry || entry.name !== parts[0] || entry.path !== parts[1]) {
      throw new Error("manifest source mapping mismatch");
    }
  }
  return "ok";
}'

# Verify `config/demo.json` markers matching crates/kassiber/src/real_store/demo.rs
# (`kassiber_demo === 1`, regular file <= 4096 bytes). Takes candidate demo
# generation directory paths and prints the matching directory basenames.
DEMO_MARKER_JXA='
function run(argv) {
  ObjC.import("Foundation");
  const fm = $.NSFileManager.defaultManager;
  const out = [];
  for (let i = 0; i < argv.length; i++) {
    const dir = argv[i];
    const marker = dir + "/config/demo.json";
    const attrs = fm.attributesOfItemAtPathError(marker, null);
    if (!attrs || attrs.isNil()) continue;
    const size = Number(attrs.objectForKey($.NSFileSize).js);
    if (!Number.isFinite(size) || size > 4096) continue;
    const text = $.NSString.stringWithContentsOfFileEncodingError(marker, $.NSUTF8StringEncoding, null);
    if (text.isNil()) continue;
    try {
      const parsed = JSON.parse(text.js);
      if (parsed && typeof parsed === "object" && parsed.kassiber_demo === 1) {
        const parts = dir.split("/");
        const name = parts[parts.length - 1];
        if (name && !name.includes("\n")) out.push(name);
      }
    } catch (_) {}
  }
  return out.join("\n");
}'

catalog_paths() {
  osascript -l JavaScript -e "$CATALOG_PATHS_JXA" "$1"
}

external_projects() {
  local root catalog paths path
  while IFS= read -r root; do
    catalog="$root/config/projects.json"
    [ -f "$catalog" ] || continue
    if ! paths="$(catalog_paths "$catalog" 2>&1)"; then
      die "Cannot read the project catalog $catalog ($paths); back it up by hand or pass --no-backup to the build."
    fi
    while IFS= read -r path; do
      case "$path" in
        "~") path="$HOME" ;;
        "~/"*) path="$HOME/${path#\~/}" ;;
      esac
      case "$path" in
        /*) ;;
        *) continue ;;
      esac
      [ -d "$path" ] || continue
      inside_state_root "$path" && continue
      printf '%s\n' "$path"
    done <<< "$paths"
  done < <(state_roots)
}

inside_state_root() {
  local root
  while IFS= read -r root; do
    case "$1/" in
      "$root/"*) return 0 ;;
    esac
  done < <(state_roots)
  return 1
}

sources() {
  { state_roots; external_projects; } | awk '!seen[$0]++'
}

# Print NUL-delimited relative paths (`./demo/<name>`) for disposable demo
# copies under a state root. Matches crates/kassiber/src/real_store/demo.rs:
# never follows symlinks, never matches unmarked directories, and skips names
# with find -path glob metacharacters so pruning can never widen.
marked_demo_relpaths() {
  local root="$1"
  local demo_dir="$root/demo"
  [ ! -L "$demo_dir" ] && [ -d "$demo_dir" ] || return 0

  local entry name verified
  local candidates=()
  shopt -s nullglob dotglob
  for entry in "$demo_dir"/*; do
    name="${entry##*/}"
    [ "$name" = "." ] || [ "$name" = ".." ] && continue
    case "$name" in
      *[\*\?\[\\]*) continue ;;
    esac
    [ ! -L "$entry" ] && [ -d "$entry" ] || continue
    if [ ! -L "$entry/.kassiber-demo-partial" ] && [ -f "$entry/.kassiber-demo-partial" ]; then
      printf './demo/%s\0' "$name"
    elif [ ! -L "$entry/config" ] && [ -d "$entry/config" ] \
      && [ ! -L "$entry/config/demo.json" ] && [ -f "$entry/config/demo.json" ]; then
      candidates+=("$entry")
    fi
  done
  shopt -u nullglob dotglob

  if [ "${#candidates[@]}" -gt 0 ]; then
    verified="$(osascript -l JavaScript -e "$DEMO_MARKER_JXA" "${candidates[@]}" 2>/dev/null || true)"
    if [ -n "$verified" ]; then
      while IFS= read -r name; do
        [ -n "$name" ] || continue
        case "$name" in
          *[\*\?\[\\]*) continue ;;
        esac
        printf './demo/%s\0' "$name"
      done <<< "$verified"
    fi
  fi
}

# List all running Kassiber processes for the current user by executable name
# (so Homebrew, checkout binaries, bundled sidecars, and the desktop shell are
# all seen, without matching unrelated shells or dead Python patterns).
# Emits tab-separated: pid \t comm \t full_command
list_kassiber_processes() {
  local my_uid ps_out line pid uid rest comm base command
  my_uid="$(id -u)"
  if ! ps_out="$(ps -axo pid=,uid=,comm=)"; then
    echo "could not inspect running processes with ps" >&2
    return 1
  fi
  [ -n "$ps_out" ] || return 0
  while IFS= read -r line; do
    # Trim leading spaces from ps pid column, then split pid, uid, and comm.
    line="${line#"${line%%[![:space:]]*}"}"
    [ -n "$line" ] || continue
    pid="${line%%[[:space:]]*}"
    rest="${line#"$pid"}"
    rest="${rest#"${rest%%[![:space:]]*}"}"
    uid="${rest%%[[:space:]]*}"
    comm="${rest#"$uid"}"
    comm="${comm#"${comm%%[![:space:]]*}"}"
    case "$pid" in
      ''|*[!0-9]*) continue ;;
    esac
    [ "$uid" = "$my_uid" ] || continue
    [ "$pid" -eq "$$" ] && continue
    base="${comm##*/}"
    case "$base" in
      kassiber|Kassiber|kassiber-ui|kassiber-cli-*-apple-darwin) ;;
      *) continue ;;
    esac
    command="$(ps -ww -o command= -p "$pid" 2>/dev/null || true)"
    if [ -z "$command" ]; then
      if kill -0 "$pid" 2>/dev/null; then
        command="$comm"
      else
        continue
      fi
    fi
    printf '%s\t%s\t%s\n' "$pid" "$comm" "$command"
  done <<< "$ps_out"
}

# Return 0 if a process is an idle-capable MCP or provider-broker command that
# can be tolerated during `check` and `snapshot` when it holds no snapshotted
# file open. Never returns 0 for the desktop GUI, daemon, operator broker, or
# non-MCP CLI commands.
is_idle_mcp_candidate() {
  local comm="$1" command="$2" base args
  base="${comm##*/}"
  if [ "${command#"$comm"}" != "$command" ]; then
    args="${command#"$comm"}"
  else
    args="${command#* }"
    [ "$args" = "$command" ] && args=""
  fi
  args="${args#"${args%%[![:space:]]*}"}"

  if [ "$base" = "kassiber-ui" ]; then
    case "$args" in
      "--cli "*) args="${args#--cli }" ;;
      "cli "*) args="${args#cli }" ;;
      *) return 1 ;;
    esac
    args="${args#"${args%%[![:space:]]*}"}"
  fi

  case " $args " in
    *" --operator-broker-server "*|*" daemon "*|*" mcp call "*)
      return 1
      ;;
  esac

  case "$args" in
    --provider-broker|--provider-broker\ *|--provider-broker-mcp|--provider-broker-mcp\ *)
      return 0
      ;;
    "mcp serve"|"mcp serve "*|-*" mcp serve"|-*" mcp serve "*)
      return 0
      ;;
  esac
  return 1
}

# Check whether an open file path falls under any physical snapshotted source
# root, excluding `<root>/run` and marked disposable demo copies under state
# roots. Uses global arrays PHYS_SOURCES and PHYS_EXCLUDES.
path_is_snapshotted() {
  local open_path="$1" root excl
  local in_source=0
  if [ "${#PHYS_SOURCES[@]}" -gt 0 ]; then
    for root in "${PHYS_SOURCES[@]}"; do
      if [ "$open_path" = "$root" ] || [ "${open_path#"$root/"}" != "$open_path" ]; then
        in_source=1
        break
      fi
    done
  fi
  [ "$in_source" -eq 1 ] || return 1

  if [ "${#PHYS_EXCLUDES[@]}" -gt 0 ]; then
    for excl in "${PHYS_EXCLUDES[@]}"; do
      if [ "$open_path" = "$excl" ] || [ "${open_path#"$excl/"}" != "$open_path" ]; then
        return 1
      fi
    done
  fi
  return 0
}

prepare_physical_roots() {
  local list="$1"
  PHYS_SOURCES=()
  PHYS_EXCLUDES=()
  local path phys demo_rel
  [ -n "$list" ] || return 0
  while IFS= read -r path; do
    [ -d "$path" ] || continue
    phys="$(cd "$path" && pwd -P)" || return 1
    PHYS_SOURCES+=("$phys")
    PHYS_EXCLUDES+=("$phys/run")
    if is_state_root "$path"; then
      while IFS= read -r -d '' demo_rel; do
        PHYS_EXCLUDES+=("$phys/${demo_rel#./}")
      done < <(marked_demo_relpaths "$path")
    fi
  done <<< "$list"
}

# Inspect candidate PIDs individually with targeted lsof so partial output or a
# non-zero lsof exit status for any live candidate ALWAYS fails closed. Prints
# tab-separated lines `pid\treason` for any blocking or uninspectable candidate.
find_active_mcp_pids() {
  local list="$1"
  shift
  [ "$#" -gt 0 ] || return 0
  prepare_physical_roots "$list" || return 1

  local has_lsof=0
  if command -v lsof >/dev/null 2>&1; then
    has_lsof=1
  fi

  local pid lsof_out lsof_rc seen_pid flagged line open_path
  for pid in "$@"; do
    if [ "$has_lsof" -eq 0 ]; then
      if kill -0 "$pid" 2>/dev/null; then
        printf '%s\tcould not inspect open files with lsof\n' "$pid"
      fi
      continue
    fi
    lsof_out=""
    lsof_rc=0
    lsof_out="$(lsof -nP -a -p "$pid" -Fn 2>/dev/null)" || lsof_rc=$?
    seen_pid=0
    flagged=0
    if [ -n "$lsof_out" ]; then
      while IFS= read -r line; do
        case "$line" in
          "p$pid")
            seen_pid=1
            ;;
          n/*)
            open_path="${line#n}"
            if path_is_snapshotted "$open_path"; then
              printf '%s\topen file: %s\n' "$pid" "$open_path"
              flagged=1
              break
            fi
            ;;
        esac
      done <<< "$lsof_out"
    fi
    if [ "$flagged" -eq 1 ]; then
      continue
    fi
    # Fail closed if lsof exited non-zero OR never emitted a header for a still-live PID.
    if [ "$lsof_rc" -ne 0 ] || [ "$seen_pid" -eq 0 ]; then
      if kill -0 "$pid" 2>/dev/null; then
        printf '%s\tcould not inspect open files with lsof\n' "$pid"
      fi
    fi
  done
}

# Name each blocking process and what started it.
# Reads tab-separated lines: pid \t command \t reason
describe_running() {
  local mode="$1"
  local pid command reason parent parent_command mcp=0 broker=0
  while IFS=$'\t' read -r pid command reason; do
    [ -n "$pid" ] || continue
    parent="$(ps -o ppid= -p "$pid" 2>/dev/null | tr -d ' ' || true)"
    parent_command="$(ps -o command= -p "${parent:-0}" 2>/dev/null | cut -c1-120 || true)"
    printf '  pid %s: %s\n' "$pid" "$command"
    printf '    started by pid %s: %s\n' "${parent:-?}" "${parent_command:-unknown}"
    if [ -n "$reason" ]; then
      printf '    reason: %s\n' "$reason"
    fi
    case " $command " in
      *" mcp serve "*) mcp=1 ;;
    esac
    case " $command " in
      *" --operator-broker-server "*) broker=1 ;;
    esac
  done
  if [ "$broker" -eq 1 ]; then
    echo "An operator broker process is running. Stop it with:" >&2
    echo "  kassiber operator lock && kassiber operator stop" >&2
  fi
  if [ "$mcp" -eq 1 ]; then
    echo "An 'mcp serve' process is a Kassiber MCP server started by an AI client from its MCP config." >&2
    if [ "$mode" = "restore" ]; then
      echo "Quit that AI client, or disable its Kassiber MCP server, before restoring." >&2
    else
      echo "Wait for its active call to finish, or quit/disable the server in that client." >&2
    fi
  fi
}

# mode: "check" / "snapshot" (tolerate idle MCP/provider-broker) or "restore" (block all)
require_quiet() {
  local mode="${1:-check}"
  local list="${2-}"
  if [ "$mode" != "restore" ] && [ -z "$list" ]; then
    list="$(sources)"
  fi

  local procs
  if ! procs="$(list_kassiber_processes)"; then
    exit 3
  fi

  local blocking_lines=""
  local cand_pids=()
  local cand_cmds=()
  local pid comm command
  if [ -n "$procs" ]; then
    while IFS=$'\t' read -r pid comm command; do
      [ -n "$pid" ] || continue
      if [ "$mode" != "restore" ] && is_idle_mcp_candidate "$comm" "$command"; then
        cand_pids+=("$pid")
        cand_cmds+=("$command")
      else
        blocking_lines="${blocking_lines}${pid}"$'\t'"${command}"$'\t'$'\n'
      fi
    done <<< "$procs"
  fi

  if [ "${#cand_pids[@]}" -gt 0 ]; then
    local active_out active_pid active_reason idx
    if ! active_out="$(find_active_mcp_pids "$list" "${cand_pids[@]}")"; then
      echo "could not inspect open files for running Kassiber processes" >&2
      exit 3
    fi
    if [ -n "$active_out" ]; then
      while IFS=$'\t' read -r active_pid active_reason; do
        [ -n "$active_pid" ] || continue
        for ((idx = 0; idx < ${#cand_pids[@]}; idx++)); do
          if [ "${cand_pids[$idx]}" = "$active_pid" ]; then
            blocking_lines="${blocking_lines}${active_pid}"$'\t'"${cand_cmds[$idx]}"$'\t'"${active_reason}"$'\n'
            break
          fi
        done
      done <<< "$active_out"
    fi
  fi

  if [ -n "$blocking_lines" ]; then
    if [ "$mode" = "restore" ]; then
      echo "Kassiber is running; quit every Kassiber app, broker, CLI, and MCP server before restoring:" >&2
    else
      echo "Kassiber is running; quit every blocking Kassiber process first:" >&2
    fi
    printf '%s' "$blocking_lines" | describe_running "$mode" >&2
    exit 3
  fi
}

# Print NUL-delimited relative paths under $source, skipping `./run` and (when
# is_state_root=1) marked disposable demo copies under `./demo/`.
walk_source() {
  local source="$1" is_state_root="$2"
  local prune_args=(-path ./run)
  local demo_rel
  if [ "$is_state_root" -eq 1 ]; then
    while IFS= read -r -d '' demo_rel; do
      prune_args+=(-o -path "$demo_rel")
    done < <(marked_demo_relpaths "$source")
  fi
  (cd "$source" && find . \( "${prune_args[@]}" \) -prune -o \( -type d -o -type f -o -type l \) -print0)
}

# Copy directories, regular files, and symlinks. Sockets and FIFOs (a running
# broker's endpoint) are skipped, as are each source's top-level `run/`
# directory and (for state roots) marked disposable demo copies. Propagates
# traversal failures explicitly (never swallows walk_source exit codes) and
# preserves exact symlink targets including trailing newlines.
copy_tree() {
  local source="$1" destination="$2" is_state_root="${3:-0}" relative target manifest_file
  mkdir -p "$destination" || return 1
  manifest_file="$(mktemp "${TMPDIR:-/tmp}/kassiber-walk.XXXXXX")" || return 1
  if ! walk_source "$source" "$is_state_root" > "$manifest_file"; then
    rm -f "$manifest_file"
    return 1
  fi
  local rc=0
  while IFS= read -r -d '' relative; do
    relative="${relative#./}"
    [ "$relative" = "." ] && continue
    if [ -L "$source/$relative" ]; then
      # BSD cp follows symlinks unless copying recursively; keep the exact link
      # target (readlink -n omits the display newline, and `&& printf x` both
      # propagates readlink failure and prevents $() stripping trailing LFs).
      target="$(readlink -n "$source/$relative" && printf x)" || { rc=1; break; }
      target="${target%x}"
      ln -s -- "$target" "$destination/$relative" || { rc=1; break; }
    elif [ -d "$source/$relative" ]; then
      mkdir -p "$destination/$relative" || { rc=1; break; }
    else
      cp -p "$source/$relative" "$destination/$relative" || { rc=1; break; }
    fi
  done < "$manifest_file"
  rm -f "$manifest_file"
  return "$rc"
}

# Compute a deterministic content-and-structure SHA-256 over one tree covering
# exact sorted relative paths, entry types, regular-file contents (SHA-256),
# and exact symlink targets (including trailing newlines). Propagates traversal
# and hashing failures explicitly.
verify_tree_digest() {
  local root="$1" is_state_root="${2:-0}"
  local raw_list sorted_list rel rel_hash target target_hash file_hash
  raw_list="$(mktemp "${TMPDIR:-/tmp}/kassiber-verify-raw.XXXXXX")" || return 1
  sorted_list="$(mktemp "${TMPDIR:-/tmp}/kassiber-verify-sorted.XXXXXX")" || {
    rm -f "$raw_list"
    return 1
  }
  if ! walk_source "$root" "$is_state_root" > "$raw_list"; then
    rm -f "$raw_list" "$sorted_list"
    return 1
  fi
  if ! LC_ALL=C sort -z "$raw_list" > "$sorted_list"; then
    rm -f "$raw_list" "$sorted_list"
    return 1
  fi
  rm -f "$raw_list"

  local manifest
  manifest="$(mktemp "${TMPDIR:-/tmp}/kassiber-verify-manifest.XXXXXX")" || {
    rm -f "$sorted_list"
    return 1
  }
  local rc=0
  while IFS= read -r -d '' rel; do
    [ "$rel" = "." ] && continue
    rel_hash="$(printf '%s' "$rel" | shasum -a 256 | awk '{print $1}')" || { rc=1; break; }
    [ -n "$rel_hash" ] || { rc=1; break; }
    if [ -L "$root/$rel" ]; then
      target="$(readlink -n "$root/$rel" && printf x)" || { rc=1; break; }
      target="${target%x}"
      target_hash="$(printf '%s' "$target" | shasum -a 256 | awk '{print $1}')" || { rc=1; break; }
      [ -n "$target_hash" ] || { rc=1; break; }
      printf 'L\t%s\t%s\n' "$rel_hash" "$target_hash" >> "$manifest" || { rc=1; break; }
    elif [ -d "$root/$rel" ]; then
      printf 'D\t%s\n' "$rel_hash" >> "$manifest" || { rc=1; break; }
    elif [ -f "$root/$rel" ]; then
      file_hash="$(shasum -a 256 -- "$root/$rel" | awk '{print $1}')" || { rc=1; break; }
      [ -n "$file_hash" ] || { rc=1; break; }
      printf 'F\t%s\t%s\n' "$rel_hash" "$file_hash" >> "$manifest" || { rc=1; break; }
    else
      rc=1
      break
    fi
  done < "$sorted_list"
  rm -f "$sorted_list"
  if [ "$rc" -ne 0 ]; then
    rm -f "$manifest"
    return 1
  fi
  local digest
  digest="$(shasum -a 256 -- "$manifest" | awk '{print $1}')" || {
    rm -f "$manifest"
    return 1
  }
  rm -f "$manifest"
  [ -n "$digest" ] || return 1
  printf '%s' "$digest"
}

# Emit deterministic metadata lines for one root. Omits `.` and (for state
# roots) `./demo`'s own directory inode line so creating or pruning disposable
# demo copies does not churn the fingerprint, while unmarked entries inside
# `./demo/` are still fingerprinted and copied.
fingerprint_root() {
  local source="$1" is_state_root="$2"
  local rel
  (
    set -o pipefail
    cd "$source" || exit 1
    walk_source "$source" "$is_state_root" \
      | while IFS= read -r -d '' rel; do
          [ "$rel" = "." ] && continue
          if [ "$is_state_root" -eq 1 ] && [ "$rel" = "./demo" ]; then
            continue
          fi
          printf '%s\0' "$rel"
        done \
      | LC_ALL=C sort -z \
      | xargs -0 stat -f '%HT|%z|%Fm|%Fc|%i|%Y|%N' --
  )
}

fingerprint_sources() {
  local list="$1"
  local path is_state
  (
    set -o pipefail
    {
      while IFS= read -r path; do
        [ -n "$path" ] || continue
        if is_state_root "$path"; then
          is_state=1
        else
          is_state=0
        fi
        printf 'ROOT\t%s\n' "$path"
        fingerprint_root "$path" "$is_state" || exit 1
      done <<< "$list"
    } | shasum -a 256 | awk '{print $1}'
  )
}

report_snapshot_culprits() {
  local list="$1"
  local procs pid comm command
  local all_pids=() all_cmds=()
  if ! procs="$(list_kassiber_processes)"; then
    return 0
  fi
  if [ -n "$procs" ]; then
    while IFS=$'\t' read -r pid comm command; do
      [ -n "$pid" ] || continue
      all_pids+=("$pid")
      all_cmds+=("$command")
    done <<< "$procs"
  fi

  if [ "${#all_pids[@]}" -gt 0 ]; then
    local found_open="" active_out active_pid active_reason idx
    if active_out="$(find_active_mcp_pids "$list" "${all_pids[@]}")" && [ -n "$active_out" ]; then
      while IFS=$'\t' read -r active_pid active_reason; do
        [ -n "$active_pid" ] || continue
        for ((idx = 0; idx < ${#all_pids[@]}; idx++)); do
          if [ "${all_pids[$idx]}" = "$active_pid" ]; then
            found_open="${found_open}${active_pid}"$'\t'"${all_cmds[$idx]}"$'\t'"${active_reason}"$'\n'
            break
          fi
        done
      done <<< "$active_out"
    fi
    if [ -n "$found_open" ]; then
      echo "Processes with open files under snapshotted roots:" >&2
      printf '%s' "$found_open" | describe_running snapshot >&2
    fi
  fi
}

checked_path() {
  case "$1" in
    *$'\n'*|*$'\t'*) die "Refusing a path that contains a tab or newline: $1" ;;
  esac
}

json_string() {
  local text="$1"
  text="${text//\\/\\\\}"
  text="${text//\"/\\\"}"
  printf '"%s"' "$text"
}

latest_snapshot() {
  local newest=""
  local candidate
  [ -d "$SNAPSHOT_ROOT" ] || return 0
  for candidate in "$SNAPSHOT_ROOT"/*/; do
    candidate="${candidate%/}"
    if [ -f "$candidate/COMPLETE" ]; then
      newest="$candidate"
    fi
  done
  printf '%s' "$newest"
}

# Atomically reserve an exclusive destination directory under $SNAPSHOT_ROOT so
# concurrent snapshots in the same second never share or delete each other.
claim_snapshot_dir() {
  local base="$1" candidate suffix
  if mkdir "$base" 2>/dev/null; then
    printf '%s' "$base"
    return 0
  fi
  for suffix in 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
    candidate="${base}-${suffix}"
    if mkdir "$candidate" 2>/dev/null; then
      printf '%s' "$candidate"
      return 0
    fi
  done
  return 1
}

ACTIVE_STAGING=""

cleanup_active_staging() {
  if [ -n "${ACTIVE_STAGING:-}" ] && [ -d "$ACTIVE_STAGING" ]; then
    rm -rf "${ACTIVE_STAGING:?}"
  fi
  ACTIVE_STAGING=""
}

cmd_snapshot() {
  local label="" if_changed=0
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --label) [ "$#" -ge 2 ] || die "--label needs a value"; label="$2"; shift ;;
      --if-changed) if_changed=1 ;;
      *) die "unknown snapshot argument: $1" ;;
    esac
    shift
  done
  case "$label" in
    *[!A-Za-z0-9._-]*) die "--label may only use letters, digits, '.', '_' and '-'" ;;
  esac

  local initial_list
  initial_list="$(sources)"
  require_quiet snapshot "$initial_list"

  if [ -z "$initial_list" ]; then
    echo "No Kassiber data found on this Mac; nothing to back up."
    return 0
  fi

  local previous previous_sources previous_fp current_fp=""
  if [ "$if_changed" -eq 1 ]; then
    previous="$(latest_snapshot)"
    if [ -n "$previous" ] && [ -f "$previous/fingerprint.sha256" ] && [ -f "$previous/sources.tsv" ]; then
      previous_sources="$(cut -f2 "$previous/sources.tsv")"
      if [ "$previous_sources" = "$initial_list" ]; then
        previous_fp="$(cat "$previous/fingerprint.sha256")"
        if current_fp="$(fingerprint_sources "$initial_list" 2>/dev/null)" && [ -n "$current_fp" ] && [ "$current_fp" = "$previous_fp" ]; then
          if ( verify_snapshot_for_restore "$previous" >/dev/null 2>&1 ); then
            echo "Kassiber data is unchanged since the snapshot at:"
            echo "  $previous"
            return 0
          else
            echo "Previous snapshot at $previous failed integrity verification; creating a fresh snapshot." >&2
          fi
        fi
      fi
    fi
  fi

  mkdir -p "$SNAPSHOT_ROOT"
  trap cleanup_active_staging EXIT INT TERM

  local max_attempts=3 attempt stamp staging snapshot index name sources_json path is_state
  local list_before list_after before_fp after_fp src_digest dst_digest copy_ok
  for attempt in 1 2 3; do
    list_before="$(sources)"
    if [ -z "$list_before" ]; then
      echo "No Kassiber data found on this Mac; nothing to back up."
      trap - EXIT INT TERM
      return 0
    fi
    require_quiet snapshot "$list_before"

    before_fp=""
    if ! before_fp="$(fingerprint_sources "$list_before" 2>/dev/null)" || [ -z "$before_fp" ]; then
      if [ "$attempt" -lt "$max_attempts" ]; then
        echo "Snapshot input changed while scanning (attempt $attempt/$max_attempts); retrying in ${RETRY_DELAY}s..." >&2
        [ "$RETRY_DELAY" -gt 0 ] && sleep "$RETRY_DELAY"
        continue
      fi
      echo "Snapshot aborted: Kassiber data changed while scanning after $max_attempts attempts." >&2
      report_snapshot_culprits "$list_before"
      exit 4
    fi

    staging="$(mktemp -d "$SNAPSHOT_ROOT/.staging.XXXXXX")"
    ACTIVE_STAGING="$staging"
    mkdir -p "$staging/roots"
    : > "$staging/sources.tsv"
    : > "$staging/verify.tsv"
    index=0
    sources_json=""
    copy_ok=1

    while IFS= read -r path; do
      checked_path "$path"
      name="source-$index"
      index=$((index + 1))
      if is_state_root "$path"; then
        is_state=1
      else
        is_state=0
      fi
      echo "Copying $path"
      if ! copy_tree "$path" "$staging/roots/$name" "$is_state"; then
        copy_ok=0
        break
      fi
      src_digest=""
      dst_digest=""
      if ! src_digest="$(verify_tree_digest "$path" "$is_state" 2>/dev/null)" \
        || ! dst_digest="$(verify_tree_digest "$staging/roots/$name" 0 2>/dev/null)" \
        || [ -z "$src_digest" ] \
        || [ "$src_digest" != "$dst_digest" ]; then
        copy_ok=0
        break
      fi
      printf '%s\t%s\n' "$name" "$path" >> "$staging/sources.tsv"
      printf '%s\t%s\t%s\n' "$name" "$path" "$dst_digest" >> "$staging/verify.tsv"
      sources_json="$sources_json${sources_json:+,}{\"name\":$(json_string "$name"),\"path\":$(json_string "$path")}"
    done <<< "$list_before"

    list_after=""
    after_fp=""
    if [ "$copy_ok" -eq 1 ]; then
      if ! list_after="$(sources 2>/dev/null)" || [ "$list_before" != "$list_after" ]; then
        copy_ok=0
      elif ! after_fp="$(fingerprint_sources "$list_after" 2>/dev/null)" || [ -z "$after_fp" ]; then
        copy_ok=0
      fi
    fi

    if [ "$copy_ok" -eq 1 ] && [ "$before_fp" = "$after_fp" ]; then
      local verify_sha256=""
      if ! verify_sha256="$(shasum -a 256 -- "$staging/verify.tsv" | awk '{print $1}')" || [ -z "$verify_sha256" ]; then
        cleanup_active_staging
        die "Failed to compute verification manifest digest."
      fi
      stamp="$(date -u +%Y%m%dT%H%M%SZ)"
      if ! snapshot="$(claim_snapshot_dir "$SNAPSHOT_ROOT/$stamp${label:+-$label}")"; then
        cleanup_active_staging
        die "Could not claim an exclusive snapshot directory under $SNAPSHOT_ROOT."
      fi
      printf '%s\n' "$after_fp" > "$staging/fingerprint.sha256"
      printf '{"schema_version":1,"created_at":%s,"label":%s,"fingerprint_sha256":%s,"verify_sha256":%s,"sources":[%s]}\n' \
        "$(json_string "$stamp")" "$(json_string "$label")" "$(json_string "$after_fp")" "$(json_string "$verify_sha256")" "$sources_json" > "$staging/manifest.json"
      if ! mv "$staging/roots" "$staging/sources.tsv" "$staging/verify.tsv" "$staging/fingerprint.sha256" "$staging/manifest.json" "$snapshot/"; then
        cleanup_active_staging
        rm -rf "${snapshot:?}"
        die "Failed to publish verified snapshot to $snapshot."
      fi
      rmdir "$staging" 2>/dev/null || rm -rf "${staging:?}"
      ACTIVE_STAGING=""
      trap - EXIT INT TERM
      # Written last: only a verified, published snapshot carrying COMPLETE is restorable.
      : > "$snapshot/COMPLETE"

      echo
      echo "Snapshot complete ($(du -sh "$snapshot" | cut -f1)):"
      echo "  $snapshot"
      echo "Restore it with:"
      echo "  $0 restore \"$snapshot\""
      return 0
    fi

    cleanup_active_staging
    if [ "$attempt" -lt "$max_attempts" ]; then
      echo "Snapshot input changed during copy (attempt $attempt/$max_attempts); retrying in ${RETRY_DELAY}s..." >&2
      [ "$RETRY_DELAY" -gt 0 ] && sleep "$RETRY_DELAY"
    else
      echo "Snapshot aborted: Kassiber data changed while copying after $max_attempts attempts." >&2
      report_snapshot_culprits "$list_before"
      exit 4
    fi
  done
}

verify_snapshot_for_restore() {
  local snapshot="$1"
  local name path extra v_name v_path expected actual
  local source_count=0 verified_count=0
  local seen_names=() seen_paths=() existing

  # First check every source entry in sources.tsv exists, is well-formed, and
  # has no duplicate source IDs or duplicate destination paths.
  while IFS=$'\t' read -r name path extra; do
    [ -z "${extra:-}" ] || die "Malformed sources.tsv row for $name."
    case "$name" in
      source-[0-9]*) ;;
      *) die "Unexpected snapshot entry: $name" ;;
    esac
    case "$path" in
      /*) ;;
      *) die "Unexpected snapshot path: $path" ;;
    esac
    if [ "${#seen_names[@]}" -gt 0 ]; then
      for existing in "${seen_names[@]}"; do
        [ "$existing" != "$name" ] || die "Duplicate snapshot source entry: $name"
      done
    fi
    if [ "${#seen_paths[@]}" -gt 0 ]; then
      for existing in "${seen_paths[@]}"; do
        [ "$existing" != "$path" ] || die "Duplicate snapshot destination path: $path"
      done
    fi
    seen_names+=("$name")
    seen_paths+=("$path")
    [ -d "$snapshot/roots/$name" ] || die "Snapshot is missing roots/$name."
    source_count=$((source_count + 1))
  done < "$snapshot/sources.tsv"
  [ "$source_count" -gt 0 ] || die "Snapshot has no sources in sources.tsv."

  # Verify the complete (name, destination path, tree digest) mapping and
  # manifest binding BEFORE moving any live data aside.
  if [ -f "$snapshot/verify.tsv" ]; then
    local sources_body verify_mapping verify_sha256 expected_fp=""
    sources_body="$(cat "$snapshot/sources.tsv")"
    verify_mapping="$(cut -f1,2 "$snapshot/verify.tsv")"
    if [ "$sources_body" != "$verify_mapping" ]; then
      die "Snapshot verification manifest does not match sources.tsv."
    fi
    [ -f "$snapshot/manifest.json" ] || die "Snapshot is missing manifest.json; refusing to restore an unverified snapshot."
    if ! verify_sha256="$(shasum -a 256 -- "$snapshot/verify.tsv" | awk '{print $1}')" || [ -z "$verify_sha256" ]; then
      die "Could not hash snapshot verify.tsv."
    fi
    if [ -f "$snapshot/fingerprint.sha256" ]; then
      expected_fp="$(cat "$snapshot/fingerprint.sha256")"
    fi
    if ! osascript -l JavaScript -e "$VERIFY_MANIFEST_JXA" "$snapshot/manifest.json" "$snapshot/verify.tsv" "$verify_sha256" "$expected_fp" >/dev/null 2>&1; then
      die "Snapshot manifest.json does not match verified sources and digests; refusing to restore over live data."
    fi
    while IFS=$'\t' read -r v_name v_path expected extra; do
      [ -n "$v_name" ] || continue
      [ -z "${extra:-}" ] || die "Malformed verify.tsv row for $v_name."
      [ -n "$v_path" ] && [ -n "$expected" ] || die "Incomplete verify.tsv row for $v_name."
      [ -d "$snapshot/roots/$v_name" ] || die "Snapshot verification failed: missing roots/$v_name."
      if ! actual="$(verify_tree_digest "$snapshot/roots/$v_name" 0 2>/dev/null)" || [ "$actual" != "$expected" ]; then
        die "Snapshot verification failed for $v_name; refusing to restore over live data."
      fi
      verified_count=$((verified_count + 1))
    done < "$snapshot/verify.tsv"
    if [ "$verified_count" -ne "$source_count" ]; then
      die "Snapshot verification manifest does not cover every source in sources.tsv."
    fi
  elif [ -f "$snapshot/fingerprint.sha256" ]; then
    die "Snapshot is missing verify.tsv; refusing to restore an unverified snapshot."
  fi
}

cmd_restore() {
  [ "$#" -eq 1 ] || die "restore needs exactly one snapshot directory"
  local snapshot="${1%/}"
  [ -f "$snapshot/COMPLETE" ] || die "$snapshot is not a complete Kassiber snapshot."
  [ -f "$snapshot/sources.tsv" ] || die "$snapshot has no sources.tsv."

  require_quiet restore
  verify_snapshot_for_restore "$snapshot"

  local stamp name path aside
  stamp="$(date -u +%Y%m%dT%H%M%SZ)"
  while IFS=$'\t' read -r name path; do
    if [ -e "$path" ]; then
      aside="$path.before-restore-$stamp"
      echo "Moving current $path aside to $aside"
      mv "$path" "$aside"
    fi
    echo "Restoring $path"
    copy_tree "$snapshot/roots/$name" "$path" 0 || die "Failed to copy $name into $path; original data is at ${aside:-$path}."
  done < "$snapshot/sources.tsv"

  echo
  echo "Restored $snapshot."
  echo "The data it replaced was moved aside with the suffix .before-restore-$stamp;"
  echo "delete those directories yourself once you no longer need them."
}

cmd_list() {
  local candidate found=0
  if [ -d "$SNAPSHOT_ROOT" ]; then
    for candidate in "$SNAPSHOT_ROOT"/*/; do
      candidate="${candidate%/}"
      [ -f "$candidate/COMPLETE" ] || continue
      found=1
      printf '%s  %s\n' "$(du -sh "$candidate" | cut -f1)" "$candidate"
    done
  fi
  [ "$found" -eq 1 ] || echo "No snapshots under $SNAPSHOT_ROOT."
}

[ "$#" -ge 1 ] || { usage >&2; exit 2; }
command="$1"
shift
case "$command" in
  snapshot) cmd_snapshot "$@" ;;
  restore) cmd_restore "$@" ;;
  list) cmd_list "$@" ;;
  check) [ "$#" -eq 0 ] || die "check takes no arguments"; require_quiet check ;;
  -h|--help|help) usage ;;
  *) usage >&2; exit 2 ;;
esac
