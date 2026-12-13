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

**Where it runs, and what it stops** (the maintainer's choice, 2026-12-13): the
console runs it at start and daily and shows it on the System page; an export
and a star-sync round print the last result as one line. None of them is
stopped by it. The one refusal is the export's own, narrower check, of the
bundle's files alone `[SPEC-PNM-045]`. The last result is kept beside the
pair as `names-check.json`; `--save` writes it from a run by hand.

    python tools/check_names.py --root MUSIC [--library data/library.db] [--report FILE] [--save]
"""
from __future__ import annotations

import argparse
import collections
import datetime as dt
import json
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
    # [SPEC-PNM-125]: a catalogued file in the music folder itself is in no
    # artist's folder (2026-12-13: 86 on each node, sent so on 2026-11-24).
    artist += [f"loose in the music folder  {os.path.basename(p)}" for p in r.get("loose_in_root", [])]
    artist += [f"conflict  {x}" for x in r["refused"]]
    out["artist folders"] = artist
    return out


# ------------------------------------------------- the last result, kept --
RESULT = "names-check.json"
STALE_H = 48     # a daily check two days old has missed a day: said so


def result_path(library: str) -> str:
    return os.path.join(os.path.dirname(os.path.abspath(library)), RESULT)


def shaped(root: str, library: str, out: dict | None = None, error: str | None = None) -> dict:
    """A result as it is kept and shown: the findings, or why there are none."""
    base = {"at": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "root": root, "library": os.path.abspath(library)}
    if out is None:
        return dict(base, state="cannot run", error=error or "no reason recorded")
    counts = {k: len(v) for k, v in out.items()}
    return dict(base, state="clean" if sum(counts.values()) == 0 else "findings", counts=counts,
                samples={k: v[:10] for k, v in out.items()})


def outcome(root: str, library: str, names: str, kept: str) -> dict:
    """One run, as kept and shown: never raises. A check that could not look
    says so, as its state, never as a clean result."""
    if not root or not os.path.isdir(root) or not os.path.isfile(library):
        return shaped(root, library, error=f"no music folder at {root!r} or no catalogue at {library!r}")
    try:
        return shaped(root, library, run(root, library, names, kept))
    except Exception as e:      # noqa: BLE001
        return shaped(root, library, error=f"{type(e).__name__}: {e}")


def save(result: dict, library: str) -> None:
    path = result_path(library)
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(result, fh, indent=1, ensure_ascii=False)
    os.replace(tmp, path)


def load(library: str) -> dict | None:
    try:
        with open(result_path(library), encoding="utf-8") as fh:
            return json.load(fh)
    except (OSError, ValueError):
        return None


def summary_line(library: str, now: dt.datetime | None = None) -> str:
    """The last result as one line, for an export's log and a star-sync
    round's summary. Reports; never decides."""
    r = load(library)
    if not r:
        return ("names check: no result on record -- the console runs it daily, "
                "or `check_names.py --save` by hand [SPEC-PNM-050]")
    now = now or dt.datetime.now(dt.timezone.utc)
    try:
        age_h = (now - dt.datetime.strptime(r["at"], "%Y-%m-%dT%H:%M:%SZ").replace(
            tzinfo=dt.timezone.utc)).total_seconds() / 3600
    except (KeyError, ValueError):
        age_h = float("inf")
    stale = f" -- STALE, {age_h:.0f} h old" if age_h > STALE_H else ""
    if r.get("state") == "clean":
        return f"names check of {r['at']}: clean{stale}"
    if r.get("state") == "findings":
        found = ", ".join(f"{k} {n}" for k, n in r.get("counts", {}).items() if n)
        return (f"names check of {r['at']}: {sum(r.get('counts', {}).values())} finding(s) ({found}); "
                f"not blocking -- see the console's System page{stale}")
    return f"names check of {r.get('at', '?')}: COULD NOT RUN -- {r.get('error', 'no reason recorded')}{stale}"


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
    ap.add_argument("--save", action="store_true",
                    help=f"keep this result beside the pair as {RESULT}, as the console's daily run does")
    a = ap.parse_args(argv)
    if not os.path.isdir(a.root) or not os.path.isfile(a.library):
        print(f"CANNOT RUN: no music folder at {a.root} or no catalogue at {a.library}")
        if a.save and os.path.isdir(os.path.dirname(os.path.abspath(a.library))):
            save(shaped(a.root, a.library, error=f"no music folder at {a.root!r} or no catalogue at {a.library!r}"),
                 a.library)
        return 2
    try:
        out = run(a.root, a.library, a.names, a.kept)
    except Exception as e:      # noqa: BLE001 -- a check that cannot run says so, loudly
        print(f"CANNOT RUN: {type(e).__name__}: {e}")
        if a.save:
            save(shaped(a.root, a.library, error=f"{type(e).__name__}: {e}"), a.library)
        return 2
    if a.save:
        save(shaped(a.root, a.library, out), a.library)
        print(f"kept as {result_path(a.library)}")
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
