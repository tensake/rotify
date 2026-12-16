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
if [[ $# -lt 2 ]]; then
    exec cargo build "${args[@]}"
fi
[[ $# == 2 && $2 == --profile ]] || { echo "Expected --profile" >&2; exit 2; }
export ROTIFY_QEMU
ROTIFY_QEMU=$(command -v "qemu-$arch" || command -v "qemu-$arch-static") || {
    echo "Install qemu-user to profile $arch" >&2; exit 1;
}
# Include the workload in Cargo's fingerprint; rustc doesn't track linker edits.
profile=$(sha256sum scripts/profile-link.py tests/smoke.py tests/rich.py | sha256sum)
exec cargo rustc "${args[@]}" -- -C "metadata=${profile%% *}" \
    -C linker-flavor=ld.lld -C "linker=$PWD/scripts/profile-link.py"
