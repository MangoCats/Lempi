#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for `portable_names.py` `[SPEC089]`: the fold and cleaner against the
shared table `fixtures/names/fold.tsv`, and `place` and `read_back` on a disk.

    python tools/test_portable_names.py
"""
import json
import os
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import portable_names as pn  # noqa: E402

TABLE = os.path.join(os.path.dirname(HERE), "fixtures", "names", "fold.tsv")
FAILED = []


def check(cond, msg):
    if not cond:
        FAILED.append(msg)
        print(f"  FAIL  {msg}")


def cases():
    rows = []
    with open(TABLE, encoding="utf-8") as fh:
        for line in fh:
            line = line.rstrip("\n")
            if not line or line.startswith("#"):
                continue
            rows.append([json.loads(f) for f in line.split("\t")])
    return rows


def main(tmp) -> int:
    rows = cases()
    print(f"the shared table: {len(rows)} cases")
    check(len(rows) >= 20, f"only {len(rows)} cases read from {TABLE}: the table, not the code, is broken")
    for given, folded, cleaned in rows:
        check(pn.fold(given) == folded, f"fold({given!r}) = {pn.fold(given)!r}, table says {folded!r}")
        check(pn.clean(given) == cleaned, f"clean({given!r}) = {pn.clean(given)!r}, table says {cleaned!r}")

    print("place adopts the spelling already on disk, and cleans what is new")
    os.makedirs(os.path.join(tmp, "Alice In Chains", "Jar of Flies (1994)"))
    got = pn.place(tmp, ["Alice in Chains", "Jar Of Flies (1994)"])
    check(got == ["Alice In Chains", "Jar of Flies (1994)"], f"place adopted {got}")
    got = pn.place(tmp, ["AC/DC", "Live?"])
    check(got == ["AC_DC", "Live_"], f"place of a new path gave {got}")

    print("read_back spells a path as the disk lists it, and refuses one not there")
    f = os.path.join(tmp, "Alice In Chains", "Jar of Flies (1994)", "01. Rotten Apple.mp3")
    open(f, "wb").close()
    asked = os.path.join(tmp, "alice in chains", "JAR OF FLIES (1994)", "01. rotten apple.mp3")
    check(pn.read_back(f, tmp) == os.path.normpath(f), f"read_back of a true spelling gave {pn.read_back(f, tmp)}")
    if os.path.exists(asked):    # a case-insensitive disk: Windows, a Mac
        check(pn.read_back(asked, tmp) == os.path.normpath(f), f"read_back gave {pn.read_back(asked, tmp)}")
    try:
        pn.read_back(os.path.join(tmp, "Nobody", "x.mp3"), tmp)
        check(False, "read_back of a missing path did not raise")
    except FileNotFoundError as e:
        check("Nobody" in str(e), f"the refusal does not name what is missing: {e}")
    try:
        pn.read_back(os.path.dirname(tmp), tmp)
        check(False, "read_back of a path outside the root did not raise")
    except ValueError:
        pass

    print("on a disk that minds case, the entry spelled exactly so is the one meant")
    both = os.path.join(tmp, "both")
    os.makedirs(os.path.join(both, "Alice In Chains"))
    if not os.path.exists(os.path.join(both, "Alice in Chains")):      # it minds case
        os.makedirs(os.path.join(both, "Alice in Chains"))
        check(pn.listed(both, "Alice in Chains") == "Alice in Chains"
              and pn.listed(both, "Alice In Chains") == "Alice In Chains",
              "listed found the other of two real folders")
        open(os.path.join(both, "Alice in Chains", "x.mp3"), "wb").close()
        p = os.path.join(both, "Alice in Chains", "x.mp3")
        check(pn.read_back(p, both) == os.path.normpath(p), f"read_back took the wrong sibling: {pn.read_back(p, both)}")
    else:
        print("  (this disk ignores case: one folder, nothing to choose between)")

    print()
    if FAILED:
        print(f"{len(FAILED)} FAILED")
        return 1
    print("all passed")
    return 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as t:
        sys.exit(main(t))
