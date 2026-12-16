#!/usr/bin/env python3
"""Generate an ephemeral, checksum-verified layout-only webpki-roots override."""
import ast
import hashlib
import io
import json
import os
from pathlib import Path
import re
import sys
import tarfile
import tomllib


VERSION = "1.0.12"
NAME = "webpki-roots"
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
ARCHIVE_SHA = "7265c9301c16a8711c992c2d8da90ee77ef54b1ed51482d6dfeb00dc756b1297"
SOURCE_SHA = "450571c348b121e61b516aaaaf3f3754354faabaf67f24b6bb3f18ca007b360b"
LAYOUT_SHA = "f29f2bbbca58e65877461ed1e0d9b1695ab3e252f6a6cfd26c36ff0e52bde45d"
TABLE_SHA = "4ace2dbe265deaed1e4aa3d08188379306b00fdd88ca3a9c7d3b9cf4986d531b"
DER_SHA = "51f1e90a7fd0d9a9c9bd3dbba31b7f6bb8ac1a917f075c0527b864a18d542a85"
LITERAL = r'b"(?:[^"\\]|\\.)*"'
FIELD = rf"Der::from_slice\(({LITERAL})\)"
ANCHOR = re.compile(
    rf"TrustAnchor \{{\s*subject:\s*{FIELD},\s*subject_public_key_info:\s*{FIELD},"
    rf"\s*name_constraints:\s*(None|Some\({FIELD}\))\s*,?\s*\}}"
)
TABLE = "pub const TLS_SERVER_ROOTS: &[TrustAnchor<'static>] = &["
FILES = ("src/lib.rs", "Cargo.toml", "Cargo.toml.orig", "README.md", "LICENSE")


def need(condition, reason):
    if not condition:
        sys.exit(f"Cannot prepare opt-in desktop layout: {reason}")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def path_lock(lock_path):
    original = lock_path.read_text()
    lock = tomllib.loads(original)
    roots = [p for p in lock["package"] if p["name"] == NAME]
    need(len(roots) == 1, "expected one locked webpki-roots entry")
    pinned = roots[0]
    need((pinned.get("version"), pinned.get("source"), pinned.get("checksum"))
         == (VERSION, REGISTRY, ARCHIVE_SHA), "review the pinned crate before rebuilding")
    parts = original.split("\n[[package]]\n")
    prefix = f'name = "{NAME}"\nversion = "{VERSION}"\n'
    identity = f'source = "{REGISTRY}"\nchecksum = "{ARCHIVE_SHA}"\n'
    for i, part in enumerate(parts):
        if part.startswith(prefix + identity):
            parts[i] = prefix + part[len(prefix + identity):]
            break
    else:
        need(False, "unexpected Cargo.lock entry form")
    generated = "\n[[package]]\n".join(parts)
    del pinned["source"], pinned["checksum"]
    need(tomllib.loads(generated) == lock,
         "the temporary lock may change only the pinned crate's source identity")
    return generated


def locked_archive():
    cache = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry" / "cache"
    explicit = os.environ.get("ROTIFY_WEBPKI_ROOTS_CRATE")
    paths = [Path(explicit)] if explicit else sorted(cache.glob(f"*/{NAME}-{VERSION}.crate"))
    for path in paths:
        if path.is_file():
            data = path.read_bytes()
            if digest(data) == ARCHIVE_SHA:
                return data
    need(False, f"missing checksum-matching {NAME}-{VERSION}.crate; prefill the Cargo cache "
                "or set ROTIFY_WEBPKI_ROOTS_CRATE to a verified local archive")


def byte_literal(token):
    value = ast.literal_eval(token)
    need(type(value) is bytes, "invalid upstream DER literal")
    return value


def table_digest(entries):
    encoded = bytearray()
    for entry in entries:
        for value in entry:
            if value is None:
                encoded.append(0)
            else:
                encoded.extend(b"\x01" + len(value).to_bytes(4, "big") + value)
    return digest(encoded)


def repack(original):
    need(digest(original) == SOURCE_SHA, "upstream source digest differs")
    source = original.decode()
    need(len(list(ANCHOR.finditer(source))) == source.count("TrustAnchor {") == 112,
         "unexpected upstream root table format")
    entries = []
    records = []

    def replace(match):
        subject, spki, constraints, name_literal = match.groups()
        entry = (byte_literal(subject), byte_literal(spki),
                 None if constraints == "None" else byte_literal(name_literal))
        entries.append(entry)
        fields = []
        for token, value in zip((subject, spki, name_literal), entry, strict=True):
            if value is None:
                fields.append("None")
            else:
                label = f"der_{len(records):03d}"
                records.append((label, token, value))
                field = f"Der::from_slice(&ROTIFY_TRUST_DER.{label})"
                fields.append("Some(" + field + ")" if len(fields) == 2 else field)
        return (
            "TrustAnchor {\n"
            f"    subject: {fields[0]},\n"
            f"    subject_public_key_info: {fields[1]},\n"
            f"    name_constraints: {fields[2]}\n"
            "  }"
        )

    layout = ANCHOR.sub(replace, source)
    declaration = (
        "// Scratch-only exact layout experiment; the arrays below use unchanged DER literals.\n"
        "// repr(C) keeps byte arrays in source order, with alignment one and no padding.\n"
        "// #[used] retains a symbol name for the linker script's strict section-size check.\n"
        "#[repr(C)]\n"
        "struct RootDer {\n"
        + "".join(f"    {name}: [u8; {len(v)}],\n" for name, _, v in records)
        + "}\n\n"
        "#[used]\n"
        "static ROTIFY_TRUST_DER: RootDer = RootDer {\n"
        + "".join(f"    {name}: *{token},\n" for name, token, _ in records)
        + "};\n\n"
    )
    need(layout.count(TABLE) == 1, "public table signature changed")
    layout = layout.replace(TABLE, declaration + TABLE)
    mapped = {name: byte_literal(token) for name, token in
              re.findall(rf"(der_\d+):\s*\*({LITERAL}),", declaration)}
    use = r"Der::from_slice\(&ROTIFY_TRUST_DER\.(der_\d+)\)"
    reread = re.compile(
        rf"TrustAnchor \{{\s*subject:\s*{use},\s*subject_public_key_info:\s*{use},"
        rf"\s*name_constraints:\s*(None|Some\({use}\))\s*,?\s*\}}"
    )
    reconstructed = [(mapped[a], mapped[b], None if c == "None" else mapped[d])
                     for a, b, c, d in reread.findall(layout[layout.index(TABLE):])]
    need(reconstructed == entries and len(entries) == 112 and table_digest(entries) == TABLE_SHA
         and sum(e[2] is None for e in entries) == 111, "ordered trust data/constraints changed")
    blob = b"".join(mapped.values())
    need(len(mapped) == 225 and len(blob) == 49875 and digest(blob) == DER_SHA,
         "DER pack changed content or order")
    packed = layout.encode()
    need(digest(packed) == LAYOUT_SHA, "generated source differs from the reviewed layout")
    return packed


def main(stage):
    modified_lock = path_lock(stage / "Cargo.lock")
    with tarfile.open(fileobj=io.BytesIO(locked_archive()), mode="r:gz") as source:
        files = {}
        for name in FILES:
            member = source.getmember(f"{NAME}-{VERSION}/{name}")
            need(member.isfile(), "unexpected pinned archive member type")
            # Read known regular members only; do not extract archive paths.
            files[name] = source.extractfile(member).read()
    files["src/lib.rs"] = repack(files["src/lib.rs"])
    crate = stage / ".layout" / NAME
    (crate / "src").mkdir(parents=True)
    for name in FILES:
        (crate / name).write_bytes(files[name])
    config = stage / ".cargo"
    config.mkdir()
    (config / "config.toml").write_text(
        f"[patch.crates-io]\n{NAME} = {{ path = {json.dumps(str(crate))} }}\n"
    )
    (stage / "Cargo.lock").write_text(modified_lock)
    print(f"Verified {NAME} {VERSION}: 112 unchanged anchors and name constraints ({TABLE_SHA}).")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve(strict=True))
