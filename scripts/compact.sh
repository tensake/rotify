#!/usr/bin/env bash
# Static Linux builds with the same toolchain on the host and cross builds.
set -eu
arch=${1:-$(uname -m)}
case "$arch" in
    x86_64|aarch64) ;;
    *) echo "Usage: $0 [x86_64|aarch64]" >&2; exit 2 ;;
esac
export "CC_${arch}_unknown_linux_musl=$PWD/scripts/zig-cc $arch"
export "AR_${arch}_unknown_linux_musl=zig ar"
export "CARGO_TARGET_${arch^^}_UNKNOWN_LINUX_MUSL_LINKER=rust-lld"
exec cargo build --locked --release --features bundled --target "$arch-unknown-linux-musl"
