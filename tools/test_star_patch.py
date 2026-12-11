#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for `star_patch.py` [SPEC-STAR-080], one per duty.

    python tools/test_star_patch.py
"""
import os
import shutil
import sqlite3
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import star_patch as sp  # noqa: E402

FAILED = []


def check(cond, msg):
    if not cond:
        FAILED.append(msg)
        print(f"  FAIL  {msg}")


def db(path, *sql):
    c = sqlite3.connect(path)
    for s in sql:
        c.execute(s)
    c.commit()
    c.close()


def rows(path, sql):
    c = sqlite3.connect(path)
    r = c.execute(sql).fetchall()
    c.close()
    return r


SCHEMA = ("CREATE TABLE prefs (id TEXT PRIMARY KEY, v REAL, updated_at TEXT) WITHOUT ROWID",
          "CREATE TABLE plays (play_id INTEGER PRIMARY KEY, passage_id INTEGER)",
          "CREATE TABLE files (file_id INTEGER PRIMARY KEY, audio_md5 TEXT UNIQUE, art BLOB)")


def test_values(tmp):
    """[SPEC-NSH-070]: a patch as values for the signed transport. A column
    excluded -- a node's own path -- never travels, and a row differing only
    there is no row at all; a new row takes it from the target as `also`;
    rows about a passage are kept [SPEC-NSH-060]; a table and a column the
    node lacks are made."""
    base, target = os.path.join(tmp, "vbase.db"), os.path.join(tmp, "vtarget.db")
    db(base, "CREATE TABLE files (file_id INTEGER PRIMARY KEY, audio_md5 TEXT, format TEXT, path TEXT)",
       "CREATE TABLE flags (subject_kind TEXT, subject_id TEXT, at TEXT, PRIMARY KEY (subject_kind, subject_id))",
       "INSERT INTO files VALUES (1, 'm1', 'flac', '/node/a'), (2, 'm2', 'mp3', '/node/b'), (4, 'm4', 'ogg', '/node/d')",
       "INSERT INTO flags VALUES ('passage', '10', 't0')")
    db(target, "CREATE TABLE files (file_id INTEGER PRIMARY KEY, audio_md5 TEXT, format TEXT, path TEXT, sha TEXT)",
       "CREATE TABLE flags (subject_kind TEXT, subject_id TEXT, at TEXT, PRIMARY KEY (subject_kind, subject_id))",
       "CREATE TABLE genres (genre_id INTEGER PRIMARY KEY, name TEXT)",
       "INSERT INTO files VALUES (1, 'm1', 'opus', '/hub/a', NULL), (3, 'm3', 'flac', '/node/c', 'h3'), "
       "(4, 'm4', 'ogg', '/hub/d', NULL)",
       "INSERT INTO flags VALUES ('passage', '10', 't1')", "INSERT INTO genres VALUES (1, 'jazz')")
    p = sp.make_values(base, target, exclude={"files": ["path"]})
    t = {e["name"]: e for e in p["tables"]}
    check(t["files"]["columns"] == ["file_id", "audio_md5", "format", "sha"], "the excluded column is not among the patch's")
    check(t["files"]["add_columns"] == ["sha TEXT"], "a column the node lacks is added")
    got = {r["key"][0]: r for r in t["files"]["rows"]}
    check(sorted(got) == [1, 2, 3], "a row differing only in an excluded column is no row (file 4)")
    check(got[1]["was"] == [1, "m1", "flac", None] and got[1]["now"] == [1, "m1", "opus", None],
          "an update carries both values, and never the path")
    check(got[2]["now"] is None, "a removal")
    check(got[3].get("also") == {"path": "/node/c"} and got[3]["was"] is None, "a new row takes its path as `also`")
    check("also" not in got[1], "only a new row carries `also`")
    check(t["flags"]["rows"] == [{"key": ["passage", "10"], "was": ["passage", "10", "t0"],
                                  "now": ["passage", "10", "t1"]}], "a passage row is kept, unlike make_member")
    check(t["genres"]["create"][0].startswith("CREATE TABLE genres"), "a table the node lacks is made")
    check("path" not in str(sp.make_values(base, target, tables=["flags"])), "tables= limits the patch")

    # [SPEC-STAR-946]: an adopted node's catalogue holds a table of its own, which the hub never has.
    db(base, "CREATE TABLE imported_payloads (import_id INTEGER PRIMARY KEY, body TEXT)",
       "INSERT INTO imported_payloads VALUES (1, '{}')")
    try:
        sp.make_values(base, target)
        check(False, "a baseline holding a table the target lacks must be refused")
    except SystemExit as e:
        check("never drops a table" in str(e), "and said so")
    own = sp.make_values(base, target, exclude={"files": ["path"]}, own=["imported_payloads"])
    check("imported_payloads" not in [e["name"] for e in own["tables"]], "a node's own table is left as it is")
    check(own["tables"] == p["tables"], "and the rest of the patch is unchanged")


def test_indexes(tmp):
    """[IMPL-UID-056]: an index the target declares on a table the node already holds, and
    the node reports lacking, is made by an entry of its own, last; one it reports holding,
    and every one for a node that gives no report, is not. A table the node lacks is made
    whole by `create`, its indexes with it."""
    base, target = os.path.join(tmp, "ibase.db"), os.path.join(tmp, "itarget.db")
    db(base, "CREATE TABLE passages (passage_id INTEGER PRIMARY KEY, uid TEXT, kind TEXT)",
       "CREATE INDEX passages_kind ON passages(kind)", "INSERT INTO passages VALUES (1, 'u1', 'radio')")
    db(target, "CREATE TABLE passages (passage_id INTEGER PRIMARY KEY, uid TEXT, kind TEXT)",
       "CREATE INDEX passages_kind ON passages(kind)", "CREATE UNIQUE INDEX passages_uid ON passages(uid)",
       "CREATE TABLE genres (genre_id INTEGER PRIMARY KEY, name TEXT)", "CREATE INDEX genres_name ON genres(name)",
       "INSERT INTO passages VALUES (1, 'u1', 'radio')")
    p = sp.make_values(base, target, node_indexes={"passages_kind": "passages"})
    made = [e for e in p["tables"] if "add_indexes" in e]
    check(made == [{"name": "passages", "columns": ["passage_id"], "key": ["passage_id"], "rows": [],
                    "add_indexes": ["CREATE UNIQUE INDEX passages_uid ON passages(uid)"]}],
          f"the one the node lacks, on a table it has, in an entry of its own: {made}")
    check(p["tables"][-1] is made[0], "and last, after every row is written")
    g = next(e for e in p["tables"] if e["name"] == "genres")
    check("add_indexes" not in g and any("genres_name" in s for s in g["create"]), "a table made whole brings its own")
    held = sp.make_values(base, target, node_indexes={"passages_kind": "passages", "passages_uid": "passages"})
    check(not any("add_indexes" in e for e in held["tables"]), "one the node holds is not sent again")
    old = sp.make_values(base, target)
    check(not any("add_indexes" in e for e in old["tables"]), "and a node that reports none is sent none")
    check([e for e in p["tables"] if "add_indexes" not in e] == old["tables"], "the rest of the patch is the same")


def test_three_way() -> None:
    print("three_way: the rule's one statement in Python, target asked before baseline [SPEC-DF-101]")
    check(sp.three_way("x", "x", "x") == sp.ALREADY, "a row the patch does not move is already there")
    check(sp.three_way("y", "x", "y") == sp.ALREADY, "held == target: already")
    check(sp.three_way("x", "x", "y") == sp.APPLY, "held == baseline: apply")
    check(sp.three_way("z", "x", "y") == sp.CONFLICT, "neither: a conflict")
    check(sp.three_way(None, None, "y") == sp.APPLY and sp.three_way(None, "x", None) == sp.ALREADY,
          "a missing row is a value like any other: an insert applies, a delete already done is done")
    near = lambda a, b: abs(a - b) < 0.5  # noqa: E731
    check(sp.three_way(1.1, 1.0, 5.0, near) == sp.APPLY, "with the caller's own idea of equal")
    import apply_changes
    check(apply_changes.classify({"m": "b"}, {"m": "a"}, {"m": "b"}, ["m"]) == "noop"
          and apply_changes.classify({"m": "a"}, {"m": "a"}, {"m": "b"}, ["m"]) == "fastforward"
          and apply_changes.classify({"m": "c"}, {"m": "a"}, {"m": "b"}, ["m"]) == "conflict"
          and apply_changes.classify({"g": -2.92000007629395}, {"g": 0.0}, {"g": -2.9200000762939453}, ["g"]) == "noop",
          "apply_changes.classify is the same rule, with its float tolerance")
    imports = {line.split()[1].split(".")[0] for line in open(sp.__file__, encoding="utf-8")
               if line.startswith(("import ", "from "))}
    check(imports <= set(sys.stdlib_module_names),
          f"star_patch.py stays standard library only, as it is uploaded alone: {sorted(imports)}")


def main() -> int:
    tmp = tempfile.mkdtemp()
    test_three_way()
    test_values(tmp)
    test_indexes(tmp)
    base, target = os.path.join(tmp, "base.db"), os.path.join(tmp, "target.db")
    db(base, *SCHEMA,
       "INSERT INTO prefs VALUES ('a', 1.0, 't1')", "INSERT INTO prefs VALUES ('gone', 1.0, 't1')",
       "INSERT INTO plays VALUES (1, 16407)",
       "INSERT INTO files VALUES (1, 'A', NULL)", "INSERT INTO files VALUES (2, 'B', NULL)")
    db(target, *SCHEMA,
       "INSERT INTO prefs VALUES ('a', 2.5, 't2')", "INSERT INTO prefs VALUES ('new', 0.1, 't2')",
       "INSERT INTO plays VALUES (1, 16409)",
       "INSERT INTO files VALUES (1, 'B', x'00ff')", "INSERT INTO files VALUES (2, 'A', NULL)",
       "CREATE TABLE reviews (id INTEGER PRIMARY KEY, what TEXT)",
       "CREATE INDEX reviews_what ON reviews (what)",
       "INSERT INTO reviews VALUES (1, 'x')")
    patch = os.path.join(tmp, "p.json")
    check(sp.make(base, target, patch) == 0, "make succeeds")

    # The node kept playing after its snapshot: a play the patch never names.
    live = os.path.join(tmp, "live.db")
    shutil.copyfile(base, live)
    db(live, "INSERT INTO plays VALUES (2, 500)")
    before = open(live, "rb").read()
    check(sp.apply(live, patch, commit=False) == 0, "a rehearsal succeeds")
    check(open(live, "rb").read() == before, "and writes nothing")

    check(sp.apply(live, patch, commit=True) == 0, "a commit succeeds")
    check(rows(live, "SELECT id, v FROM prefs ORDER BY id") == [("a", 2.5), ("new", 0.1)],
          "changed, added and removed rows all land")
    check(rows(live, "SELECT play_id, passage_id FROM plays ORDER BY play_id") == [(1, 16409), (2, 500)],
          "a translated play lands, and a play recorded after the snapshot survives [REQ-PD-113]")
    check(rows(live, "SELECT file_id, audio_md5, art FROM files ORDER BY file_id") == [(1, "B", b"\x00\xff"), (2, "A", None)],
          "two rows swapping a UNIQUE value land, and a blob survives the journey")
    check(rows(live, "SELECT what FROM reviews") == [("x",)], "a table the node lacks is created and filled")
    check(rows(live, "SELECT name FROM sqlite_master WHERE name='reviews_what'") == [("reviews_what",)],
          "with its index")

    check(sp.apply(live, patch, commit=True) == 0, "applying twice is harmless")
    check(rows(live, "SELECT count(*) FROM plays") == [(2,)], "and changes nothing")

    # An edit made on the node after its snapshot is not overwritten.
    edited = os.path.join(tmp, "edited.db")
    shutil.copyfile(base, edited)
    db(edited, "UPDATE prefs SET v = 9, updated_at = 't3' WHERE id = 'a'")
    before = open(edited, "rb").read()
    check(sp.apply(edited, patch, commit=True) == 1, "a row changed since the snapshot is a conflict")
    check(open(edited, "rb").read() == before, "and one conflict means nothing is written")
    check(sp.check(edited, patch) == 1, "the read-only check finds the same conflict")
    fresh = os.path.join(tmp, "fresh.db")
    shutil.copyfile(base, fresh)
    before = open(fresh, "rb").read()
    check(sp.check(fresh, patch) == 0, "and passes an untouched snapshot, a table it lacks included")
    check(open(fresh, "rb").read() == before, "writing nothing")

    # The node-side backup and fingerprint.
    bk = os.path.join(tmp, "bk.db")
    check(sp.backup(live, bk) == 0, "a backup succeeds")
    try:
        sp.backup(live, bk)
        check(False, "a backup must never be written over")
    except SystemExit:
        pass
    import contextlib
    import io
    prints = []
    for p in (live, bk, base):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            sp.fingerprint(p)
        prints.append(out.getvalue())
    check(prints[0] == prints[1], "the backup fingerprints exactly as its source")
    check(prints[0] != prints[2], "and a different database does not")
    db(live, "INSERT INTO plays VALUES (99, 1)")
    check(sp.restore(bk, live) == 0, "a restore succeeds")
    check(rows(live, "SELECT count(*) FROM plays WHERE play_id = 99") == [(0,)],
          "and puts the backup back whole")

    # A column the player adds on open, which a read-only node never got.
    old, new = os.path.join(tmp, "old.db"), os.path.join(tmp, "new.db")
    db(old, "CREATE TABLE files (file_id INTEGER PRIMARY KEY, path TEXT)",
       "INSERT INTO files VALUES (1, '/a')")
    db(new, "CREATE TABLE files (file_id INTEGER PRIMARY KEY, path TEXT, md5_generator TEXT)",
       "INSERT INTO files VALUES (1, '/a', NULL)")
    p2 = os.path.join(tmp, "p2.json")
    sp.make(old, new, p2)
    node = os.path.join(tmp, "node.db")
    shutil.copyfile(old, node)
    check(sp.check(node, p2) == 0, "the read-only check reads a missing column as its default")
    check(sp.apply(node, p2, commit=True) == 0, "a patch adding a nullable column applies")
    check(rows(node, "SELECT * FROM files") == [(1, "/a", None)], "and the column is there, rows untouched")

    # Dropping a column is a schema change, not a row patch.
    try:
        sp.make(new, old, os.path.join(tmp, "x.json"))
        check(False, "a target lacking a column must be refused")
    except SystemExit as e:
        check("never drops a column" in str(e), "and said so")

    print()
    if FAILED:
        print(f"{len(FAILED)} check(s) failed")
        return 1
    print("star_patch: all checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
