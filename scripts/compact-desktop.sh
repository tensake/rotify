#!/usr/bin/env bash
# Opt-in: native x86_64 Linux only. No release/ARM/default-build changes.
set -euo pipefail
umask 077
if [[ $# != 0 || $(uname -s) != Linux || $(uname -m) != x86_64 ]]; then
    printf '%s\n' 'Usage on x86_64 Linux: scripts/compact-desktop.sh' >&2
    exit 2
fi
root=$(cd -- "$(dirname -- "$0")/.." && pwd)
target=${ROTIFY_DESKTOP_LAYOUT_TARGET_DIR:-"$root/target/desktop-layout"}
if [[ $target != /* ]]; then
    printf '%s\n' 'ROTIFY_DESKTOP_LAYOUT_TARGET_DIR must be an absolute path' >&2
    exit 2
fi
stage=$(mktemp -d "${TMPDIR:-/tmp}/rotify-desktop-layout.XXXXXXXX")
trap 'rm -r -- "$stage"' EXIT
mkdir -- "$stage/scripts" "$stage/tests"
cp -- "$root"/{Cargo.toml,Cargo.lock} "$stage/"
cp -R -- "$root"/{src,web} "$stage/"
cp -- "$root"/scripts/{compact.sh,zig-cc,profile-link.py,profile-desktop.py,cold-web-assets.ld,cold-tls-roots.ld} "$stage/scripts/"
cp -- "$root"/tests/{smoke.py,rich.py} "$stage/tests/"
# Fail closed on trust/archive mismatch before invoking Cargo or QEMU.
python3 -B "$root/scripts/prepare-desktop-layout.py" "$stage"
(
    cd -- "$stage"
    export CARGO_NET_OFFLINE=true CARGO_TARGET_DIR="$target" PYTHONDONTWRITEBYTECODE=1
    export ROTIFY_EXPERIMENT_COLD_WEB=1 ROTIFY_DESKTOP_LAYOUT_STAGE=1
    scripts/compact.sh x86_64 --profile
)
printf 'Experimental executable: %s\n' "$target/x86_64-unknown-linux-musl/release/rotify"
