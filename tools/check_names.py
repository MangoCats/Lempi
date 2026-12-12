#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The names check `[SPEC-PNM-050]`: read-only, on a host's catalogue and music folder.

Reports four things, each by name:

* **catalogue folds** -- one folder spelled two ways among the catalogue's paths;
* **catalogue against disk** -- a path the disk spells differently, or lacks;
* **disk siblings** -- two entries of one folder equal under the fold, which
  only a case-sensitive host can hold, and which break a card;
* **artist folders** -- an album not in its artist's folder `[SPEC-PNM-105]`,
  and an artist whose sort name has not been read `[SPEC-PNM-110]`.

Exits 0 when all four are clean, 1 when any finding is reported, and 2 when
the check cannot run -- never a clean result for a check that did not look
`[GDE-DEP-060]`.

    python tools/check_names.py --root MUSIC [--library data/library.db] [--report FILE]
"""
from __future__ import annotations

import argparse
import collections
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import artist_folders as af  # noqa: E402
import portable_names as pn  # noqa: E402


def run(root: str, library: str, names: str, kept: str) -> dict:
    root = os.path.normpath(root)
    cat = af.Catalogue(library, root, names)
    out = {}

    spellings = collections.defaultdict(set)
    for f in cat.files.values():
        if not af.under(f["path"], root) or af.in_system(f["path"], root):
            continue
        parts = os.path.normpath(f["path"])[len(root) + 1:].split(os.sep)[:-1]
        for i in range(1, len(parts) + 1):
            spellings[pn.fold(os.sep.join(parts[:i]))].add(os.sep.join(parts[:i]))
    out["catalogue folds"] = sorted(" | ".join(sorted(v)) for v in spellings.values() if len(v) > 1)

    drift = []
    for fid, f in cat.files.items():
        if not af.under(f["path"], root) or af.in_system(f["path"], root):
            continue
        try:
            disk = pn.read_back(f["path"], root)
        except FileNotFoundError:
            drift.append(f"missing  {f['path']}")
            continue
        if disk != f["path"]:
            drift.append(f"spelled  {f['path']}  ->  on disk {disk}")
    out["catalogue against disk"] = sorted(drift)

    siblings = []
    for d, dirs, files in os.walk(root):
        if af.in_system(d, root) and d != root:
            continue
        seen = collections.defaultdict(list)
        for e in dirs + files:
            seen[pn.fold(e)].append(e)
        siblings += [os.path.join(d, " | ".join(v)) for v in seen.values() if len(v) > 1]
    out["disk siblings"] = sorted(siblings)

    plan = af.build(cat, af.kept_names(kept))
    r = plan["report"]
    artist = [f"move     {os.path.relpath(o['src'], root)}  ->  {os.path.relpath(o['dst'], root)}"
              for o in plan["ops"] if o["op"] == "move"]
    artist += [f"rename   {b}  ->  {n}" for b, n in sorted(r["renamed"].items())]
    artist += [f"no sort name read  {m}" for m in r["unresolved"]]
    artist += [f"conflict  {x}" for x in r["refused"]]
    out["artist folders"] = artist
    return out


def main(argv=None) -> int:
    for s in (sys.stdout, sys.stderr):
        try:
            s.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError):
            pass
    data = os.path.join(af.REPO, "data")
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--root", required=True, help="the music folder")
    ap.add_argument("--library", default=os.path.join(data, "library.db"))
    ap.add_argument("--names", default=os.path.join(data, "artist_names.db"))
    ap.add_argument("--kept", default=af.KEPT)
    ap.add_argument("--report", help="write every finding here; the console shows the first ten of each")
    a = ap.parse_args(argv)
    if not os.path.isdir(a.root) or not os.path.isfile(a.library):
        print(f"CANNOT RUN: no music folder at {a.root} or no catalogue at {a.library}")
        return 2
    try:
        out = run(a.root, a.library, a.names, a.kept)
    except Exception as e:      # noqa: BLE001 -- a check that cannot run says so, loudly
        print(f"CANNOT RUN: {type(e).__name__}: {e}")
        return 2
    total = 0
    lines = []
    for k, v in out.items():
        total += len(v)
        print(f"{k}: {len(v)}")
        for x in v[:10]:
            print(f"    {x}")
        if len(v) > 10:
            print(f"    ... and {len(v) - 10} more")
        lines += [f"[{k}] {x}" for x in v]
    if a.report:
        with open(a.report, "w", encoding="utf-8", newline="\n") as fh:
            fh.write("\n".join(lines) + "\n")
        print(f"every finding written to {a.report}")
    print("CLEAN" if total == 0 else f"{total} finding(s)")
    return 0 if total == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
