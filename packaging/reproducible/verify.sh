#!/usr/bin/env bash
# Inside the Linux image: verify.sh REBUILT_DIR [DOWNLOAD_DIR]
set -euo pipefail
[ "$#" -eq 1 ] || [ "$#" -eq 2 ] || exit 2
out="$1"
echo "Rebuilt ($out):"
(cd "$out" && sha256sum kassiber kassiber-ui)
[ "$#" -eq 1 ] && exit 0

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cli=kassiber-cli-linux-x64/kassiber
ui=usr/bin/kassiber-ui
sidecar=usr/lib/Kassiber/binaries/kassiber-cli-x86_64-unknown-linux-gnu
tar -xzf "$2/kassiber-cli-linux-x64.tar.gz" -C "$work" "$cli"
dpkg-deb --fsys-tarfile "$2/kassiber-linux-x64.deb" |
  tar -xf - -C "$work" "./$ui" "./$sidecar"

status=0
compare() {
  local published="$work/$1"
  if [ -L "$published" ] || [ ! -f "$published" ]; then
    echo "$1 in the downloads is not a regular file" >&2
    exit 1
  fi
  (cd "$work" && sha256sum "$1")
  if cmp -s "$published" "$out/$2"; then
    echo "$1: identical"
  else
    echo "$1: DIFFERS" >&2
    status=1
  fi
}
echo "Published:"
compare "$cli" kassiber
compare "$ui" kassiber-ui
compare "$sidecar" kassiber
exit "$status"
