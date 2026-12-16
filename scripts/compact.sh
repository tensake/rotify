#!/usr/bin/env bash
# Static Linux builds with the same toolchain on the host and cross builds.
set -eu
arch=${1:-$(uname -m)}
case "$arch" in
    x86_64|aarch64) ;;
    *) echo "Usage: $0 [x86_64|aarch64] [--profile]" >&2; exit 2 ;;
esac
export "CC_${arch}_unknown_linux_musl=$PWD/scripts/zig-cc $arch"
export "AR_${arch}_unknown_linux_musl=zig ar"
export "CARGO_TARGET_${arch^^}_UNKNOWN_LINUX_MUSL_LINKER=rust-lld"
# Rotify uses one connection, JSON and ordinary indexes. Keep WAL, foreign
# keys, threadsafety and API armor; omit unused extensions and limit the
# lookaside pool to 16 KiB (larger statements fall back to normal allocation).
export LIBSQLITE3_FLAGS='-USQLITE_ENABLE_FTS3 -USQLITE_ENABLE_FTS3_PARENTHESIS
    -USQLITE_ENABLE_FTS5 -USQLITE_ENABLE_DBSTAT_VTAB -USQLITE_ENABLE_RTREE
    -USQLITE_ENABLE_STAT4 -USQLITE_SOUNDEX -USQLITE_ENABLE_COLUMN_METADATA
    -USQLITE_ENABLE_LOAD_EXTENSION SQLITE_OMIT_LOAD_EXTENSION SQLITE_OMIT_DEPRECATED
    SQLITE_OMIT_SHARED_CACHE SQLITE_DEFAULT_MEMSTATUS=0 SQLITE_DEFAULT_LOOKASIDE=512,32'
args=(--locked --release --features bundled --target "$arch-unknown-linux-musl")
layout=()
case "${ROTIFY_EXPERIMENT_COLD_WEB:-0}" in
    0) ;;
    1)
        [[ $arch == x86_64 && $# == 2 && $2 == --profile ]] || {
            echo "The cold web layout experiment requires x86_64 --profile" >&2; exit 2;
        }
        layout+=(--cfg rotify_cold_web -C "link-arg=--script=$PWD/scripts/cold-web-assets.ld")
        ;;
    *) echo "Expected ROTIFY_EXPERIMENT_COLD_WEB=0 or 1" >&2; exit 2 ;;
esac
if [[ $# -lt 2 ]]; then
    exec cargo build "${args[@]}"
fi
[[ $# == 2 && $2 == --profile ]] || { echo "Expected --profile" >&2; exit 2; }
export ROTIFY_QEMU
ROTIFY_QEMU=$(command -v "qemu-$arch" || command -v "qemu-$arch-static") || {
    echo "Install qemu-user to profile $arch" >&2; exit 1;
}
# Include the workload in Cargo's fingerprint; rustc doesn't track linker edits.
linker=scripts/profile-link.py
profile_inputs=(scripts/profile-link.py tests/smoke.py tests/rich.py)
if [[ ${ROTIFY_DESKTOP_LAYOUT_STAGE:-0} == 1 ]]; then
    # The separate experimental entry point prepares this offline scratch build.
    [[ $arch == x86_64 && ${ROTIFY_EXPERIMENT_COLD_WEB:-0} == 1 \
        && -f .cargo/config.toml && -f .layout/webpki-roots/src/lib.rs ]] || {
        echo "Use scripts/compact-desktop.sh for the x86_64 layout experiment" >&2; exit 2;
    }
    layout+=(-C "link-arg=--script=$PWD/scripts/cold-tls-roots.ld")
    linker=scripts/profile-desktop.py
    profile_inputs+=("$linker" scripts/cold-tls-roots.ld)
fi
if (( ${#layout[@]} )); then
    profile_inputs+=(scripts/cold-web-assets.ld)
fi
profile=$(sha256sum "${profile_inputs[@]}" | sha256sum)
exec cargo rustc "${args[@]}" -- -C "metadata=${profile%% *}" \
    -C linker-flavor=ld.lld -C "linker=$PWD/$linker" "${layout[@]}"
