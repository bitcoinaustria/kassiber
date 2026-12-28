#!/usr/bin/env bash
# The CLI captures helper stderr. Forward only the two aggregate counters
# to the terminal, keeping the helper protocol and the timed output intact.
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd)
cli=${1:?release kassiber binary}
checker=${2:?unmodified release kassiber-proof binary}
control=${3:?CPU control}
candidate=${4:?Jolt CUDA helper}
device=${5:-0}
[[ $device =~ ^[0-9]+$ ]] || { echo "Expected a CUDA ordinal" >&2; exit 1; }
lab=$(mktemp -d)
trap 'rm -rf -- "$lab"' EXIT
wrap() {
    {
        printf '#!/usr/bin/env bash\nhelper=%q\n' "$(realpath "$1")"
        printf 'export CUDA_VISIBLE_DEVICES=%s\n' "$device"
        cat <<'WRAPPER'
if [[ $1 == prove ]]; then
    exec "$helper" "$@" 2> >(tee >(grep -Ex 'CUDA kernels [0-9]+, declines [0-9]+' >&3) >&2)
fi
exec "$helper" "$@"
WRAPPER
    } > "$2"
    chmod 700 "$2"
}
wrap "$control" "$lab/control"
wrap "$candidate" "$lab/candidate"
"$here/../pdf.sh" "$cli" "$checker" "$lab/control" "$lab/candidate" 3>&2
