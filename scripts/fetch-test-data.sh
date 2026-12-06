#!/usr/bin/env bash
# Put the generated test data that tests/test-data.lock pins in place.
#
# Recorded and generated fixtures (Python-produced vectors, oracle outputs,
# recordings) live on the data branch named in the lock, not in this tree.
# This script fetches the pinned commit from the same repository with git
# alone, writes each locked file at its path (all of them are ignored), and
# checks every file against the hash the lock records. Tests read the data
# only from there. See docs/reference/testing.md#generated-test-data.
#
#   scripts/fetch-test-data.sh [--only PREFIX]... [--exclude PREFIX]...
#       fetch and verify (the default; optional prefix filters select a subset)
#   scripts/fetch-test-data.sh --check    verify only; fail if anything is off
#   scripts/fetch-test-data.sh --publish [new-path...]
#       commit the locked files as they are now (plus any new paths) to the
#       data branch locally, rewrite the lock and the .gitignore block; push
#       the branch, then commit both with the change that regenerated the data.
#   scripts/fetch-test-data.sh --ignore   rewrite the .gitignore block from the lock
#
# KASSIBER_TEST_DATA_REMOTE names the remote to fetch from (default origin).
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
lock=tests/test-data.lock
stamp_dir=.test-data
remote=${KASSIBER_TEST_DATA_REMOTE:-origin}
mode=fetch
only_prefixes=()
exclude_prefixes=()
only_count=0
exclude_count=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --check) mode=check; shift ;;
    --publish) mode=publish; shift; break ;;
    --ignore) mode=ignore; shift ;;
    --only)
      [ "$#" -ge 2 ] || { echo "--only requires a prefix" >&2; exit 2; }
      only_prefixes+=("${2%/}")
      only_count=$((only_count + 1))
      shift 2
      ;;
    --exclude)
      [ "$#" -ge 2 ] || { echo "--exclude requires a prefix" >&2; exit 2; }
      exclude_prefixes+=("${2%/}")
      exclude_count=$((exclude_count + 1))
      shift 2
      ;;
    -h|--help) sed -n '2,23p' "$0"; exit 0 ;;
    *) echo "unknown option: $1 (see --help)" >&2; exit 2 ;;
  esac
done

[ -f "$lock" ] || { echo "$lock is missing" >&2; exit 1; }
branch=$(sed -n 's/^branch //p' "$lock")
commit=$(sed -n 's/^commit //p' "$lock")
[ -n "$branch" ] && [ -n "$commit" ] || { echo "$lock names no branch or commit" >&2; exit 1; }
all_entries=$(grep -E '^[0-9a-f]{40} ' "$lock" || true)

filter_entries() {
  local line path keep prefix
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    path=${line#* }
    if [ "$only_count" -gt 0 ]; then
      keep=0
      for prefix in "${only_prefixes[@]}"; do
        case "$path" in
          "$prefix"|"$prefix"/*) keep=1; break ;;
        esac
      done
      [ "$keep" -eq 1 ] || continue
    fi
    if [ "$exclude_count" -gt 0 ]; then
      keep=1
      for prefix in "${exclude_prefixes[@]}"; do
        case "$path" in
          "$prefix"|"$prefix"/*) keep=0; break ;;
        esac
      done
      [ "$keep" -eq 1 ] || continue
    fi
    printf '%s\n' "$line"
  done <<< "$all_entries"
}

filtered=0
if [ "$only_count" -gt 0 ] || [ "$exclude_count" -gt 0 ]; then
  filtered=1
  entries=$(filter_entries)
else
  entries="$all_entries"
fi

stale() {
  # Print every locked path that is missing or differs from its recorded hash.
  [ -n "$entries" ] || return 0
  local paths hashes
  paths=$(printf '%s\n' "$entries" | cut -d' ' -f2-)
  hashes=$(printf '%s\n' "$paths" | while IFS= read -r path; do
    if [ -f "$path" ]; then printf '%s\n' "$path"; else printf '%s\n' /dev/null; fi
  done | git hash-object --stdin-paths)
  paste -d' ' <(printf '%s\n' "$entries") <(printf '%s\n' "$hashes") |
    awk '$1 != $3 { print $2 }'
}

write_ignore() {
  # Every locked path is ignored, so fetched or regenerated data is never
  # committed to this tree by accident.
  local begin='# >>> generated test data: tests/test-data.lock (scripts/fetch-test-data.sh --ignore)'
  local end='# <<< generated test data'
  {
    [ -f .gitignore ] && awk -v b="$begin" -v e="$end" '$0==b{skip=1} !skip{print} $0==e{skip=0}' .gitignore
    printf '%s\n/.test-data/\n' "$begin"
    printf '%s\n' "$entries" | sed '/^$/d' | cut -d' ' -f2- | sed 's|^|/|'
    printf '%s\n' "$end"
  } > .gitignore.new
  mv .gitignore.new .gitignore
}

write_stamp() {
  mkdir -p "$stamp_dir"
  printf 'commit %s\nlock %s\n' "$commit" "$(git hash-object "$lock")" > "$stamp_dir/stamp"
}

if [ "$mode" = ignore ]; then
  [ "$filtered" -eq 0 ] || { echo "--only/--exclude cannot be combined with --ignore" >&2; exit 2; }
  write_ignore
  exit 0
fi

if [ "$mode" = check ]; then
  bad=$(stale)
  if [ -n "$bad" ]; then
    printf 'Generated test data is missing or differs from %s:\n' "$lock" >&2
    printf '%s\n' "$bad" | head -20 | sed 's/^/  /' >&2
    echo "Run scripts/fetch-test-data.sh" >&2
    exit 1
  fi
  if [ "$filtered" -eq 0 ]; then
    write_stamp
  fi
  echo "Test data matches $lock ($commit)"
  exit 0
fi

if [ "$mode" = publish ]; then
  [ "$filtered" -eq 0 ] || { echo "--only/--exclude cannot be combined with --publish" >&2; exit 2; }
  parent=$(git rev-parse -q --verify "refs/heads/$branch^{commit}" || git rev-parse -q --verify "$commit^{commit}" || true)
  index=$(mktemp)
  trap 'rm -f "$index"' EXIT
  if [ -n "$parent" ]; then GIT_INDEX_FILE=$index git read-tree "$parent"; else GIT_INDEX_FILE=$index git read-tree --empty; fi
  { printf '%s\n' "$entries" | cut -d' ' -f2-; printf '%s\n' ${@+"$@"}; } | sed '/^$/d' | LC_ALL=C sort -u > "$index.paths"
  while IFS= read -r path; do
    [ -f "$path" ] || { echo "cannot publish $path: no such file" >&2; exit 1; }
    blob=$(git hash-object -w "$path")
    GIT_INDEX_FILE=$index git update-index --add --cacheinfo 100644 "$blob" "$path"
  done < "$index.paths"
  tree=$(GIT_INDEX_FILE=$index git write-tree)
  new=$(git commit-tree "$tree" ${parent:+-p "$parent"} -m "Update generated test data")
  git update-ref "refs/heads/$branch" "$new"
  {
    sed -n '1,/^commit /p' "$lock" | sed "s/^commit .*/commit $new/"
    while IFS= read -r path; do
      printf '%s %s\n' "$(git rev-parse "$new:$path")" "$path"
    done < "$index.paths"
  } > "$lock.new"
  mv "$lock.new" "$lock"
  rm -f "$index.paths"
  write_ignore
  write_stamp
  echo "Committed $new to $branch and rewrote $lock and .gitignore."
  echo "Push the data with: git push $remote $branch; then commit $lock and .gitignore."
  exit 0
fi

if ! git cat-file -e "$commit^{commit}" 2>/dev/null; then
  # A shallow clone (CI's checkout) takes only the pinned commit: without
  # --depth, git fetches the data branch's whole history, gigabytes of older
  # archives, which outgrew the frontend job's time limit. A full clone keeps
  # fetching normally so it never becomes shallow.
  depth=
  [ "$(git rev-parse --is-shallow-repository)" = true ] && depth=--depth=1
  git fetch --no-tags --quiet $depth "$remote" "$commit" 2>/dev/null ||
    git fetch --no-tags --quiet "$remote" "refs/heads/$branch:refs/remotes/$remote/$branch" ||
    true
fi
git cat-file -e "$commit^{commit}" 2>/dev/null ||
  { echo "cannot fetch test data commit $commit (branch $branch) from $remote" >&2; exit 1; }

missing=$(stale)
if [ -n "$missing" ]; then
  # Verify every missing path's blob hash in the pinned commit once, then
  # unpack all of them via `git archive` instead of spawning git per file.
  tree_index=$(git ls-tree -r --full-tree "$commit" | awk '{print $3 " " $4}')
  mismatch=$(awk '
    NR==FNR { tree[$2] = $1; next }
    { want = $1; path = $2; if (tree[path] != want) print path " (want " want ", tree " (tree[path] ? tree[path] : "missing") ")" }
  ' <(printf '%s\n' "$tree_index") <(printf '%s\n' "$entries"))
  if [ -n "$mismatch" ]; then
    printf 'Lock mismatch against %s:\n%s\n' "$commit" "$mismatch" >&2
    exit 1
  fi
  paths=()
  total=0
  while IFS= read -r path; do
    if [ -n "$path" ]; then
      paths+=("$path")
      total=$((total + 1))
    fi
  done <<< "$missing"
  # Chunk pathspec arguments so Windows MSYS2 command-line limits stay safe.
  i=0
  while [ "$i" -lt "$total" ]; do
    git -c core.autocrlf=false archive --format=tar "$commit" -- "${paths[@]:i:100}" | tar -xf -
    i=$((i + 100))
  done
fi
bad=$(stale)
[ -z "$bad" ] || { printf 'Test data still differs after fetching:\n%s\n' "$bad" >&2; exit 1; }
if [ "$filtered" -eq 0 ]; then
  write_stamp
fi
echo "Test data at $commit ($(printf '%s\n' "$entries" | grep -c . || true) files)"
