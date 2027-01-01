#!/usr/bin/env python3
"""The licences of everything built into the program, in one text: they have to go with it.

    python3 scripts/licences.py [TARGET] > THIRD_PARTY_LICENCES.txt

TARGET is a Rust target such as x86_64-pc-windows-msvc; what is only for other systems is left out.
"""

import json
import pathlib
import subprocess
import sys


def main():
    cargo = ["cargo", "metadata", "--format-version", "1", "--locked"]
    if len(sys.argv) > 1:
        cargo += ["--filter-platform", sys.argv[1]]
    meta = json.loads(subprocess.run(cargo, check=True, stdout=subprocess.PIPE).stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    # From the program down, without what only tests and build scripts use.
    todo = [i for i, p in packages.items() if p["name"] == "engine3d-cli"]
    used = set()
    while todo:
        at = todo.pop()
        if at in used:
            continue
        used.add(at)
        for d in nodes[at]["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]):
                todo.append(d["pkg"])
    texts = {}  # the same text once, with all it is for
    bare = []
    for i in used:
        p = packages[i]
        if p["source"] is None:
            continue
        name = f"{p['name']} {p['version']} ({p['license'] or 'see its file'})"
        root = pathlib.Path(p["manifest_path"]).parent
        words = ("licen", "copying", "notice", "unlicense")
        # Parts in other languages lie in folders of their own, with their own.
        files = [f for f in root.rglob("*") if f.is_file() and f.name.lower().startswith(words)]
        if not files:
            bare.append(f"{name} {p['repository'] or ''}")
        for f in sorted(files):
            if f.suffix in (".rs", ".py", ".h", ".json"):
                continue
            text = f.read_text(encoding="utf-8", errors="replace").strip()
            texts.setdefault(text, []).append(name)
    fonts = pathlib.Path(__file__).parent.parent / "crates" / "geometry" / "fonts"
    for f in sorted(fonts.glob("LICENSE-*.txt")):
        name = f.stem.removeprefix("LICENSE-") + " fonts"
        texts.setdefault(f.read_text(encoding="utf-8").strip(), []).append(name)
    out = ["engine3d contains the following software by others.\n"]
    for text, names in sorted(texts.items(), key=lambda t: sorted(t[1])):
        out.append("=" * 80 + "\n" + "\n".join(sorted(set(names))) + "\n\n" + text + "\n")
    if bare:
        out.append("=" * 80 + "\nWithout a licence text in their package:\n" + "\n".join(sorted(bare)) + "\n")
    sys.stdout.reconfigure(encoding="utf-8")
    print("\n".join(out))


if __name__ == "__main__":
    main()
