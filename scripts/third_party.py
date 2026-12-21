#!/usr/bin/env python3
"""Prints the licenses of everything shipped with rustyPDF: Pdfium and the crates in the exe.

Usage: python3 scripts/third_party.py > THIRD-PARTY-LICENSES.txt   (after fetch_pdfium.sh)
"""

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TARGET = "x86_64-pc-windows-gnu"
NAMES = ("license", "licence", "copying", "notice", "copyright", "ofl", "unlicense")


def is_license(path):
    if not path.is_file():
        return False
    # the fonts of egui come each with a text file of its own
    if path.suffix == ".txt" and path.parent.name == "fonts":
        return True
    return path.suffix not in (".rs", ".py") and any(n in path.name.lower() for n in NAMES)


def section(title, files):
    print("=" * 80, title, "=" * 80, sep="\n")
    if not files:
        print("\nNo license file in the package. The Apache-2.0 text is given with other packages of this list.")
    for f in files:
        print(f"\n--- {f.name}\n")
        print(f.read_text(encoding="utf-8", errors="replace").strip())
    print()


def shipped_crates():
    """The packages reached from rustyPDF by normal dependencies (not build or dev ones)."""
    cmd = ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET]
    meta = json.loads(subprocess.run(cmd, cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout)
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    seen, todo = set(), [meta["resolve"]["root"]]
    while todo:
        for dep in nodes[todo.pop()]["deps"]:
            if dep["pkg"] not in seen and any(k["kind"] is None for k in dep["dep_kinds"]):
                seen.add(dep["pkg"])
                todo.append(dep["pkg"])
    return sorted((p for p in meta["packages"] if p["id"] in seen), key=lambda p: p["name"])


def main():
    pdfium = ROOT / "vendor" / "pdfium"
    if not (pdfium / "LICENSE").exists():
        sys.exit("vendor/pdfium is missing: run scripts/fetch_pdfium.sh first")
    section("Pdfium, built by https://github.com/bblanchon/pdfium-binaries", [pdfium / "LICENSE", *sorted((pdfium / "licenses").iterdir())])
    for p in shipped_crates():
        folder = Path(p["manifest_path"]).parent
        files = sorted(f for f in folder.rglob("*") if is_license(f))
        section(f"{p['name']} {p['version']} ({p['license'] or 'see below'})\n{p['repository'] or ''}".strip(), files)


if __name__ == "__main__":
    main()
