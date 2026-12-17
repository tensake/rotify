# Experimental desktop compact layout

This opt-in build changes where immutable data sits in the **x86-64 Linux musl** executable. It keeps the regular compact build's routes, features, auth, TLS verification, SQLite settings, and rich linker-training workload. It does not change default builds, CI releases, or Raspberry Pi builds.

Prerequisites: Bash, Python 3.11+, Zig 0.14.1, QEMU user mode (`qemu-x86_64`), and Rust with the `x86_64-unknown-linux-musl` target. The tested toolchain used Rust 1.99.0. The locked crates must already be in the Cargo cache. If needed, populate it first with `cargo fetch --locked --target x86_64-unknown-linux-musl`.

On a native x86-64 Linux machine, from this repository:

```bash
scripts/compact-desktop.sh
```

The binary goes to `target/desktop-layout/x86_64-unknown-linux-musl/release/rotify`. To isolate build outputs elsewhere, set `ROTIFY_DESKTOP_LAYOUT_TARGET_DIR` to an absolute path. The build itself runs Cargo offline with a disposable source copy. It does not install or start the finished binary. QEMU runs the usual short synthetic loopback profile only at build time.

The build places the six unchanged web assets and the unchanged TLS root DER bytes on separate non-executable, read-only pages, and uses standard ELF RELR packing for relative relocations. The checked-in `Cargo.lock` and usual dependency resolution are untouched. The opt-in script verifies the lock entry and exact crates.io archive SHA-256 for `webpki-roots` 1.0.12, then checks the generated source and all 112 ordered trust anchors, their public keys, and their name constraints. It copies the crate's original license and generates a temporary override from that archive; there is no checked-in certificate fork. If the correct archive is outside Cargo's cache, `ROTIFY_WEBPKI_ROOTS_CRATE` can point to it locally. The same checksum is required. If TLS dependencies change, this experiment needs a fresh review rather than a weakened digest check.

On the tested x86-64 desktop, with the binary and disposable database on NVMe/Btrfs and 4 KiB pages, the experimental layout measured about **2.16 MB RSS** after setup and two logins. It did **not** meet a strict 2,000,000-byte target, and it is not a Raspberry Pi benchmark or a universal memory guarantee. The tested layout retained ELF static PIE, NX/W^X and RELRO and passed native API, WebSocket, rich callback and restart checks. A synthetic untrusted localhost certificate was still rejected; positive live public-trust handshakes were not tested.
