#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for `check_names.py` `[SPEC-PNM-050]`: findings before the artist
folders are made, CLEAN after, and a check that cannot run says so.

    python tools/test_check_names.py
"""
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import test_artist_folders as taf  # noqa: E402  -- the same small music folder

FAILED = []


def check(cond, msg):
    if not cond:
        FAILED.append(msg)
        print(f"  FAIL  {msg}")


def names(env, *extra):
    r = subprocess.run([sys.executable, os.path.join(HERE, "check_names.py"), "--root", env["root"],
                        "--library", env["lib"], "--names", env["names"], "--kept", env["kept"], *extra],
                       capture_output=True, text=True, encoding="utf-8",
                       env=dict(os.environ, PYTHONIOENCODING="utf-8"), timeout=120)
    return r.returncode, r.stdout + r.stderr


def main(tmp) -> int:
    env = taf.build(os.path.join(tmp, "a"))
    print("before: the artist folders are reported, and the run exits 1")
    code, out = names(env, "--report", os.path.join(tmp, "report.txt"))
    report = open(os.path.join(tmp, "report.txt"), encoding="utf-8").read()
    check(code == 1 and "artist folders: " in out and "rename   Various  ->  Various Artists" in report, out)
    check("Kamakiriad (1993)  ->  Fagen, Donald" in report, "the solo record leaving its band is not reported")
    insensitive = os.path.exists(env["root"].upper()) and env["root"].upper() != env["root"]
    if insensitive:
        check("catalogue folds: 1" in out and "catalogue against disk: 1" in out,
              f"the Alice in Chains drift is not reported:\n{out}")

    print("after the artist run, the file loose in the music folder is the one finding")
    code, out, ops, rows = taf.planned(env)
    code, out = taf.run(env, "commit", "--expect-ops", str(ops), "--expect-rows", str(rows))
    check(code == 0, out)
    code, out = names(env)
    check(code == 1 and "1 finding(s)" in out and "loose in the music folder  loose.mp3" in out, out)

    print("after the loose pass puts it where the hub keeps it: CLEAN")
    import json
    import sqlite3
    c = sqlite3.connect(env["lib"])
    md5, = c.execute("SELECT audio_md5 FROM files WHERE path LIKE '%loose.mp3'").fetchone()
    c.close()
    hub_map = os.path.join(tmp, "hub-map.json")
    with open(hub_map, "w", encoding="utf-8") as fh:
        json.dump({"files": {md5: "Lorde/Pure Heroine (2013)/loose.mp3"}}, fh)
    code, out = taf.run(env, "plan", "--hub-layout", hub_map, "--json", os.path.join(tmp, "hplan.json"))
    p = json.load(open(os.path.join(tmp, "hplan.json"), encoding="utf-8"))
    code, out = taf.run(env, "commit", "--hub-layout", hub_map, "--expect-ops", str(len(p["ops"])),
                        "--expect-rows", str(len(p["rows"])))
    check(code == 0, out)
    code, out = names(env)
    check(code == 0 and "CLEAN" in out, out)

    print("a check with no catalogue cannot run, and says so")
    code, out = names(dict(env, lib=os.path.join(tmp, "nowhere.db")))
    check(code == 2 and "CANNOT RUN" in out, out)

    print("the last result, kept beside the pair, and said in one line")
    import check_names as cn
    import datetime as dt
    lib = env["lib"]
    check("no result on record" in cn.summary_line(lib), cn.summary_line(lib))
    code, out = names(env, "--save")
    check(code == 0 and os.path.isfile(cn.result_path(lib)), f"--save kept nothing: {out}")
    check(cn.summary_line(lib).endswith(": clean"), cn.summary_line(lib))
    later = dt.datetime.now(dt.timezone.utc) + dt.timedelta(hours=72)
    check("STALE, 72 h old" in cn.summary_line(lib, later), "a three-day-old result is not called stale")
    cn.save(cn.shaped(env["root"], lib, {"artist folders": ["x", "y"], "disk siblings": []}), lib)
    line = cn.summary_line(lib)
    check("2 finding(s) (artist folders 2)" in line and "not blocking" in line, line)
    r = cn.outcome(os.path.join(tmp, "no-such-music"), lib, env["names"], env["kept"])
    check(r["state"] == "cannot run" and "no music folder" in r["error"], f"{r}")
    cn.save(r, lib)
    check("COULD NOT RUN" in cn.summary_line(lib), cn.summary_line(lib))

    print()
    if FAILED:
        print(f"{len(FAILED)} FAILED")
        return 1
    print("all passed")
    return 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        sys.exit(main(t))
