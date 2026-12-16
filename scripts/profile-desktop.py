#!/usr/bin/env python3
"""Use the existing rich linker training with static PIE relative relocations packed."""
from pathlib import Path
import runpy
import sys


if __name__ == "__main__":
    args = sys.argv[1:]
    required = {"-static", "-pie", "--no-dynamic-linker", "--strip-all"}
    if not required.issubset(args) or not any(
        arg.endswith("/self-contained/rcrt1.o") for arg in args
    ):
        sys.exit("The desktop layout requires a self-contained static Linux musl PIE")
    profile = runpy.run_path(str(Path(__file__).with_name("profile-link.py")))
    profile["link"]([*args, "--pack-dyn-relocs=relr"])
