#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.md: the libraries built into caute and
caute-tui on Linux, with the licence each one declares and the licence
texts found in their packages.

    cargo metadata --format-version 1 --locked \\
        --filter-platform x86_64-unknown-linux-gnu | tools/third-party-licenses.py > THIRD-PARTY-LICENSES.md
"""
import hashlib
import json
import os
import sys

NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")


def main():
    meta = json.load(sys.stdin)
    packages = {p["id"]: p for p in meta["packages"]}
    own = set(meta["workspace_members"])
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    todo = [i for i in own if packages[i]["name"] in ("caute", "caute-tui")]
    seen = set()
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for dep in nodes[i]["deps"]:
            # What is linked in, and what runs at build time; not test-only libraries.
            if any(kind["kind"] in (None, "build") for kind in dep["dep_kinds"]):
                todo.append(dep["pkg"])
    used = sorted((packages[i] for i in seen if i not in own), key=lambda p: (p["name"], p["version"]))

    texts = {}  # digest -> (text, [package names])
    without = []
    for p in used:
        folder = os.path.dirname(p["manifest_path"])
        files = sorted(f for f in os.listdir(folder) if f.upper().startswith(NAMES) and os.path.isfile(os.path.join(folder, f)))
        if not files:
            without.append(p)
        for f in files:
            with open(os.path.join(folder, f), encoding="utf-8", errors="replace") as handle:
                text = handle.read().replace("\r\n", "\n").strip()
            digest = hashlib.sha256(" ".join(text.split()).encode()).hexdigest()
            texts.setdefault(digest, (text, []))[1].append(f"{p['name']} {p['version']}")

    out = sys.stdout
    out.write("# Licences of the libraries used\n\n")
    out.write("Caute itself is under the GNU Affero General Public License, version 3 (see `LICENSE`).\n")
    out.write("The dependency tree of `caute` and `caute-tui` on Linux holds the libraries below. Each one keeps\n")
    out.write("its own licence. This file is written by `tools/third-party-licenses.py`.\n\n")
    out.write("The SimpleX Chat core (`libsimplex.so`) is not built in: it is loaded at run time and is\n")
    out.write("under the AGPL-3.0; its source is at <https://github.com/simplex-chat/simplex-chat>.\n\n")
    out.write(f"## The libraries ({len(used)})\n\n| Library | Version | Licence | Source |\n|---|---|---|---|\n")
    for p in used:
        out.write(f"| {p['name']} | {p['version']} | {p['license'] or 'see its package'} | {p.get('repository') or ''} |\n")
    if without:
        out.write("\nThese packages carry no licence file of their own; the licence above is what they declare:\n")
        out.write(", ".join(f"{p['name']} {p['version']}" for p in without) + ".\n")
    out.write("\n## The licence texts\n")
    for text, names in sorted(texts.values(), key=lambda item: (-len(item[1]), item[1][0])):
        out.write("\n### " + ", ".join(sorted(set(names))) + "\n\n```\n" + text.replace("```", "'''") + "\n```\n")


if __name__ == "__main__":
    main()
