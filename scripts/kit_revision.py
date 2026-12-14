#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 BigLinux contributors
# SPDX-License-Identifier: GPL-3.0-or-later
"""Check that the repository builds against one big-gtk-kit revision.

    scripts/kit_revision.py --check

The check is big-gtk-kit's own `scripts/kit_revision.py`, run from the kit
revision this workspace's Cargo.lock resolves, so the rule moves with the pin.
Its exit status is passed on: 0 one revision and current lockfiles; 1
otherwise; 2 usage error.
"""

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# `cargo metadata` may fetch the kit's git source before it answers.
METADATA_TIMEOUT_S = 300


def main() -> int:
    if sys.argv[1:] != ["--check"]:
        print("usage: scripts/kit_revision.py --check", file=sys.stderr)
        return 2
    try:
        metadata = subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--locked"],
            cwd=ROOT,
            capture_output=True,
            encoding="utf-8",
            timeout=METADATA_TIMEOUT_S,
            check=False,
        )
    except subprocess.TimeoutExpired:
        print(
            f"kit revision: cargo metadata did not answer in {METADATA_TIMEOUT_S} s",
            file=sys.stderr,
        )
        return 1
    if metadata.returncode != 0:
        print(
            f"kit revision: cargo metadata failed:\n{metadata.stderr.strip()}",
            file=sys.stderr,
        )
        return 1
    manifests = [
        package["manifest_path"]
        for package in json.loads(metadata.stdout)["packages"]
        if package["name"] == "big-gtk-kit"
    ]
    if len(manifests) != 1:
        print(
            f"kit revision: {len(manifests)} big-gtk-kit packages resolved; one is expected",
            file=sys.stderr,
        )
        return 1
    check = Path(manifests[0]).parent / "scripts" / "kit_revision.py"
    return subprocess.run(
        [sys.executable, check, "--check", ROOT], check=False
    ).returncode


if __name__ == "__main__":
    sys.exit(main())
