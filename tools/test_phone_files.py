#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for tools/phone_files.py [SPEC087]: each file's choice of whether it
goes to phones, kept in Vipunen's sidecar; the phone export leaving out the
files marked not to go [SPEC-PHF-030]; a seeding from simulated years
[SPEC-PHF-050]; and the console's Phone page round trip [SPEC-PHF-040].

    python tools/test_phone_files.py
"""
import json
import os
import sqlite3
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import member_bundles as mb  # noqa: E402
import mesh  # noqa: E402
import phone_files as pf  # noqa: E402
from programmes import sidecar_for  # noqa: E402
from test_console_csrf import free_port, get, post, wait_up  # noqa: E402
from test_export_bundle import SCHEMA  # noqa: E402

FAILED = []
A, B, C = "a" * 32, "b" * 32, "c" * 32


def check(cond, msg):
    print(("ok   " if cond else "FAIL ") + msg)
    if not cond:
        FAILED.append(msg)


def library(tmp: str) -> str:
    db = os.path.join(tmp, "library.db")
    c = sqlite3.connect(db)
    c.executescript(SCHEMA)
    if not c.execute("SELECT 1 FROM sqlite_master WHERE name='file_tags'").fetchone():
        c.execute("CREATE TABLE file_tags (file_id INTEGER PRIMARY KEY, title TEXT, artist TEXT, album TEXT, "
                  "track_no INTEGER, disc_no INTEGER, has_art INTEGER NOT NULL DEFAULT 0, scanned_at INTEGER NOT NULL)")
    music = os.path.join(tmp, "Music")
    os.makedirs(music, exist_ok=True)
    for i, (md5, name, size, artist) in enumerate(((A, "Alpha.wav", 4000, "Abba"), (B, "Beta.wav", 6000, "Bowie"),
                                                    (C, "Gamma.wav", 5000, "Cream")), 1):
        p = os.path.join(music, name)
        with open(p, "wb") as fh:
            fh.write(os.urandom(size))
        c.execute("INSERT INTO files VALUES (?,?,?,?,1.0,'wav',1000,'t','t')", (i, md5, p, size))
        c.execute("INSERT INTO passages VALUES (?,?,'radio',0,1000,NULL,NULL,NULL,'x')", (i, i))
        c.execute("INSERT INTO file_tags (file_id, title, artist, album, scanned_at) VALUES (?,?,?,'Hits',0)",
                  (i, name[:-4], artist))
    c.commit()
    c.close()
    return db


def test_module(tmp: str) -> None:
    db = library(tmp)
    check(pf.designations(db) == {} and not os.path.exists(sidecar_for(db)),
          "nothing recorded: no rows, and reading makes no sidecar")
    lib = sqlite3.connect(db)
    b = pf.browse(lib, db)
    check(b["matched"] == 3 and all(f["to_phone"] and f["set_by"] is None for f in b["files"])
          and b["unset"] == 3 and b["library"]["yes"] == {"files": 3, "bytes": 15000},
          "a file with no row goes to phones")
    r = pf.set_file(db, B.upper(), False)
    check(r["audio_md5"] == B and r["to_phone"] is False and r["set_by"] == "person",
          "a person's choice is kept, by the file's audio_md5")
    check(pf.not_for_phone(db) == {B}, "and read back as not for phones")
    try:
        pf.set_file(db, "not-an-md5", True)
        check(False, "a value that is not an audio_md5 is refused")
    except ValueError:
        check(True, "a value that is not an audio_md5 is refused")
    b = pf.browse(lib, db, q="bow")
    check(b["matched"] == 1 and b["files"][0]["audio_md5"] == B, "a search finds a file by its artist tag")
    check(pf.browse(lib, db, show="no")["matched"] == 1 and pf.browse(lib, db, show="yes")["matched"] == 2,
          "and a list shows only those going, or only those not")
    b = pf.browse(lib, db, limit=1, offset=1)
    check(b["matched"] == 3 and [f["audio_md5"] for f in b["files"]] == [B], "a page of the list, by path")
    check(b["library"]["no"] == {"files": 1, "bytes": 6000} and b["unset"] == 2,
          "the totals count every file, chosen or not")
    lib.close()

    mdir = mesh.mesh_dir(db)
    mesh.init(mdir, "Test", "desktop")
    fp = "cd" * 32
    mb.report_storage(mdir, fp, {"available_bytes": 10_000_000})
    p = mb.plan(db, mdir, fp, "%.wav")
    check(p["files"] == 2 and p["not_for_phone"] == 1 and p["held_already"] == 0 and B not in p["md5s"]
          and p["audio_bytes"] == 9000, f"the phone export leaves out a file not for phones, and says so: {p}")
    pf.set_file(db, A, False)
    pf.set_file(db, C, False)
    s = mb.build(db, mdir, fp, "%.wav", confirmed=False)
    check(s["state"] == "nothing" and "not for phones" in s["why"] and s["not_for_phone"] == 3,
          f"when every match is left out, building says why: {s.get('why')}")
    pf.set_file(db, B, True)
    check(mb.plan(db, mdir, fp, "%Beta%")["files"] == 1, "ticked again, it is sent again")


def test_seed(tmp: str) -> None:
    db = library(tmp)
    sim_lib = os.path.join(tmp, "sim-library.db")
    s = sqlite3.connect(sim_lib)
    s.executescript("CREATE TABLE files (file_id INTEGER PRIMARY KEY, audio_md5 TEXT);"
                    "CREATE TABLE passages (passage_id INTEGER PRIMARY KEY, file_id INTEGER);")
    # A and B were simulated, two passages each; D was simulated but is not on the
    # hub any more; C arrived after the snapshot.
    s.executemany("INSERT INTO files VALUES (?,?)", [(1, A), (2, B), (4, "d" * 32)])
    s.executemany("INSERT INTO passages VALUES (?,?)", [(10, 1), (11, 1), (20, 2), (21, 2), (40, 4)])
    s.commit()
    s.close()
    runs = []
    for name, heard in (("r1.db", [11]), ("r2.db", [])):
        path = os.path.join(tmp, name)
        r = sqlite3.connect(path)
        r.executescript("CREATE TABLE passages (run_id INTEGER, passage_id INTEGER);"
                        "CREATE TABLE plays (run_id INTEGER, seq INTEGER, passage_id INTEGER);")
        r.executemany("INSERT INTO passages VALUES (1, ?)", [(p,) for p in (10, 11, 20, 21, 40)])
        r.executemany("INSERT INTO plays VALUES (1, ?, ?)", list(enumerate(heard)))
        r.commit()
        r.close()
        runs.append(path + ":1")
    out = pf.seed_from_sims(db, sim_lib, runs, "playsim: test")
    d = pf.designations(db)
    check(d[A][0] is True and d[B][0] is False and C not in d and d[A][1] == "playsim: test",
          f"played in any run goes, played in none does not, not simulated has no row: {out}")
    check(out["to_phone"] == 1 and out["not_to_phone"] == 1 and out["no_row"] == 1
          and out["simulated_not_on_hub"] == 1, "and the seeding counts each kind")
    pf.set_file(db, B, True)
    try:
        pf.seed_from_sims(db, sim_lib, runs, "again")
        check(False, "a second seeding is refused")
    except ValueError:
        check(pf.designations(db)[B][0] is True, "a second seeding is refused, and a person's choice stands")


def test_console(tmp: str) -> None:
    db = library(tmp)
    port = free_port()
    proc = subprocess.Popen([sys.executable, os.path.join(HERE, "console.py"), db, "--port", str(port)],
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                            cwd=os.path.dirname(HERE))
    try:
        check(wait_up(port), "the console comes up")
        st, page = get(port, "/phone")
        check(st == 200 and "Files for phones" in page and 'href="/phone" class="on"' in page,
              "the Phone page is served, and named in its own nav")
        st, body = get(port, "/api/phone/files?q=Gamma")
        d = json.loads(body)
        check(st == 200 and d["matched"] == 1 and d["files"][0]["to_phone"] is True, "the list answers a search")
        same = {"Content-Type": "application/json", "Origin": f"http://127.0.0.1:{port}",
                "Host": f"127.0.0.1:{port}"}
        st, body = post(port, "/api/phone/file", same, json.dumps({"audio_md5": C, "to_phone": False}))
        check(st == 200 and json.loads(body)["to_phone"] is False and pf.not_for_phone(db) == {C},
              "a tick taken off is saved in the sidecar")
        st, _ = post(port, "/api/phone/file", same, json.dumps({"audio_md5": "e" * 32, "to_phone": False}))
        check(st == 404, f"a file the library does not hold is refused ({st})")
        st, _ = post(port, "/api/phone/file", same, json.dumps({"audio_md5": C, "to_phone": "no"}))
        check(st == 400, f"a choice that is not true or false is refused ({st})")
        st, _ = post(port, "/api/phone/file", {"Content-Type": "text/plain", "Origin": "http://evil.example"},
                     json.dumps({"audio_md5": A, "to_phone": False}))
        check(st == 403 and A not in pf.not_for_phone(db), "a cross-site POST is refused, and nothing saved")
        lib = sqlite3.connect(db)
        check(lib.execute("SELECT count(*) FROM sqlite_master WHERE name='phone_files'").fetchone()[0] == 0,
              "the library itself gains no table")
        lib.close()
    finally:
        proc.terminate()
        proc.wait(10)


def test_removal(tmp: str) -> None:
    import member_updates
    db = library(tmp)
    check(pf.for_phones(db) == {"not_for_phone": [], "count": 0}, "nothing withheld: a phone is handed an empty list")
    pf.set_file(db, C, False)
    pf.set_file(db, A, False)
    pf.set_file(db, B, True)
    check(pf.for_phones(db) == {"not_for_phone": [A, C], "count": 2}, "a phone is handed what is withheld, sorted")
    mdir = mesh.mesh_dir(db)
    mesh.init(mdir, "Test", "desktop")
    fp = "cd" * 32
    os.makedirs(member_updates._dir(mdir, fp), exist_ok=True)
    os.makedirs(mb._dir(mdir, fp), exist_ok=True)
    with open(os.path.join(member_updates._dir(mdir, fp), "delivered.json"), "w", encoding="utf-8") as fh:
        json.dump({A: "d1", B: "d2"}, fh)
    with open(os.path.join(mb._dir(mdir, fp), "delivered.json"), "w", encoding="utf-8") as fh:
        json.dump([B, C], fh)
    check(mb.held(mdir, fp) == {A, B, C}, "before: the phone is taken to hold all three")
    n = pf.removed_from_phone(mdir, fp, [A, C.upper(), "not-an-md5"])
    check(n == 2 and mb.held(mdir, fp) == {B}, f"after the phone removed two, only the third is held ({n})")
    pf.set_file(db, A, True)
    mb.report_storage(mdir, fp, {"available_bytes": 10_000_000})
    check(mb.plan(db, mdir, fp, "%Alpha%")["files"] == 1, "so ticked again, a removed file is sent again")


def main() -> int:
    for t in (test_module, test_seed, test_console, test_removal):
        with tempfile.TemporaryDirectory() as tmp:
            print(f"-- {t.__name__}")
            t(tmp)
    print(f"\n{len(FAILED)} failure(s)")
    return 1 if FAILED else 0


if __name__ == "__main__":
    sys.exit(main())
