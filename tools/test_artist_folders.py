#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for `artist_folders.py` `[SPEC089]` section 4, on a small music folder
holding one of each case the hub has: a merge, a solo record leaving its band,
an artist nested in another's folder, a change of case, two artists sharing a
sort name, a category emptied, a kept folder, uncatalogued audio, a system
folder; a collision refused; a run stopped part way and resumed; an undo.

Every test checks the maintainer's three conditions: no file lost, none left
duplicated, and every catalogued file's row pointing at it.

    python tools/test_artist_folders.py
"""
import hashlib
import json
import os
import sqlite3
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
SCHEMA = os.path.join(os.path.dirname(HERE), "sql", "schema.sql")
VA = "89ad4ac3-39f7-470e-963a-56509c546377"
FAILED = []


def check(cond, msg):
    if not cond:
        FAILED.append(msg)
        print(f"  FAIL  {msg}")


ARTISTS = [  # mbid, name, catalogue sort name, MusicBrainz sort name, disambiguation
    ("mb-dylan", "Bob Dylan", "Dylan, Bob", "Dylan, Bob", None),
    ("local:artist:1", "Bob Dylan", "Dylan, Bob", None, None),
    ("mb-steely", "Steely Dan", "Steely Dan", "Steely Dan", None),
    ("mb-fagen", "Donald Fagen", "Fagen, Donald", "Fagen, Donald", None),
    ("mb-fleet", "Fleetwood Mac", "Fleetwood Mac", "Fleetwood Mac", None),
    ("mb-nicks", "Stevie Nicks", "Nicks, Stevie", "Nicks, Stevie", None),
    ("mb-alice", "Alice in Chains", "Alice in Chains", "Alice in Chains", None),
    ("mb-acdc", "AC/DC", "Ac Dc", "AC/DC", None),
    ("mb-jw1", "John Williams", "Williams, John", "Williams, John", "composer"),
    ("mb-jw2", "John Williams", "Williams, John", "Williams, John", "guitarist"),
    ("mb-lorde", "Lorde", "Lorde", "Lorde", None),
    ("mb-a", "Artist A", "A, Artist", "A, Artist", None),
    ("mb-b", "Artist B", "B, Artist", "B, Artist", None),
    ("mb-doors", "The Doors", "Doors, The", "Doors, The", None),
    ("mb-morrison", "Jim Morrison", "Morrison, Jim", "Morrison, Jim", None),
    ("mb-pharrell", "Pharrell Williams", "Williams, Pharrell", "Williams, Pharrell", None),
    ("mb-robyn", "Robyn", "Robyn", "Robyn", None),
    ("mb-bjork", "Björk", "Bjork", "Björk", None),
    ("mb-dolby", "Thomas Dolby", "Dolby, Thomas", "Dolby, Thomas", None),
    (VA, "Various Artists", "Various Artists", "Various Artists", None),
]

# relative path, credited artist (None: uncatalogued), on a Various Artists release
TREE = [
    ("Bob Dylan/Blonde (1966)/01.mp3", "local:artist:1", False),
    ("Bob Dylan/Blonde (1966)/02.mp3", "local:artist:1", False),
    ("Bob Dylan/Highway (1965)/01.mp3", "mb-dylan", False),
    ("Bob Dylan/Highway (1965)/bonus.mp3", None, False),
    ("Dylan, Bob/Greatest_Hits/01.mp3", "mb-dylan", False),
    ("Dylan, Bob/Greatest_Hits/folder.jpg", None, False),
    ("Steely Dan/Aja (1977)/01.mp3", "mb-steely", False),
    ("Steely Dan/Aja (1977)/02.mp3", "mb-steely", False),
    ("Steely Dan/Kamakiriad (1993)/01.mp3", "mb-fagen", False),
    ("Fleetwood Mac/Rumours (1977)/01.mp3", "mb-fleet", False),
    ("Fleetwood Mac/Nicks, Stevie/Bella_Donna/01.mp3", "mb-nicks", False),
    ("Fleetwood Mac/Nicks, Stevie/Bella_Donna/02.mp3", "mb-nicks", False),
    ("Fleetwood Mac/Nicks, Stevie/Bella_Donna/03.mp3", "mb-nicks", False),
    ("Alice In Chains/GH.mp3", "mb-alice", False),
    ("Alice In Chains/GH.cue", None, False),
    ("Alice In Chains/Jar of Flies (1994)/01.mp3", "mb-alice", False),
    ("AC-DC/Live.mp3", "mb-acdc", False),
    ("AC-DC/Live.cue", None, False),
    ("AC_DC/Back in Black (1980)/01.mp3", "mb-acdc", False),
    ("Williams, John/Star Wars/01.mp3", "mb-jw1", False),
    ("Williams, John/Star Wars/02.mp3", "mb-jw1", False),
    ("John Williams/Cavatina/01.mp3", "mb-jw2", False),
    ("Various/Comp (2000)/01.mp3", "mb-a", True),
    ("Various/Comp (2000)/02.mp3", "mb-b", True),
    ("Various/Royals.mp3", "mb-lorde", False),
    ("Various/Mixed/01.mp3", "mb-a", False),
    ("Various/Mixed/02.mp3", "mb-b", False),
    ("Children's/Song.mp3", "mb-lorde", False),
    ("Sounds/beep.wav", None, False),
    # A band's folder outweighed by a member's record stays the band's.
    ("Doors, The/Strange_Days/01.mp3", "mb-doors", False),
    ("Doors, The/An_American_Prayer/01.mp3", "mb-morrison", False),
    ("Doors, The/An_American_Prayer/02.mp3", "mb-morrison", False),
    ("Doors, The/An_American_Prayer/03.mp3", "mb-morrison", False),
    # One track from a soundtrack is its artist's song, not a compilation.
    ("Williams, Pharrell/Happy.mp3", "mb-pharrell", True),
    ("Williams, Pharrell/HappyLive.mp3", "mb-pharrell", False),
    # A DJ mix in one file, credited track by track, is no one artist's: it stays.
    ("Paul Oakenfold/Tranceport (1998)/mix.mp3", ("mb-a", "mb-a", "mb-b", "mb-lorde", "mb-fagen"), False),
    # A whole album in one file, all one artist's, is that artist's.
    ("Corea, Chick/LightAsAFeather.mp3", ("mb-steely",) * 6, False),
    # A folder holding only a mixed album, named for an artist in other order, joins that artist.
    ("Steely Dan/Gaucho (1980)/01.mp3", "mb-steely", False),
    ("Dan Steely/Live mix/01.mp3", "mb-a", False),
    ("Dan Steely/Live mix/02.mp3", "mb-b", False),
    # An artist's folder nested in the band's, named in First Last order, is flattened into the artist's own.
    ("Steely Dan/Donald Fagen/Morph the Cat/01.mp3", "mb-fagen", False),
    ("Steely Dan/Donald Fagen/folder.jpg", None, False),
    # ... holding beside its album folders a whole album in one file, with its CUE: the hub's shape.
    ("Steely Dan/Donald Fagen/TheNightfly.mp3", ("mb-fagen",) * 8, False),
    ("Steely Dan/Donald Fagen/TheNightfly.cue", None, False),
    # A self-titled album in disc folders is still an album.
    ("Fleetwood Mac/Fleetwood Mac/Disc 1/01.mp3", "mb-fleet", False),
    ("Fleetwood Mac/Fleetwood Mac/Disc 2/01.mp3", "mb-fleet", False),
    # ... and one nested in the artist's own folder.
    ("Dylan, Bob/Bob Dylan/Nashville Skyline/01.mp3", "mb-dylan", False),
    # A self-titled album -- audio straight inside -- is an album, not an artist's folder: it stays whole.
    ("Steely Dan/Steely Dan/01.mp3", "mb-steely", False),
    # smartboardpc's two collisions [SPEC-PNM-070]. The same bytes under one name: the
    # catalogued copy, misfiled, is dropped, and its row follows to the copy already there.
    # Its folder is renamed (Bjork -> Björk) before the drop runs: the drop is counted
    # along the way, not by the path before the run (smartboardpc's NOT VERIFIED).
    ("Bjork/BodyTalk.mp3", "mb-robyn", False),
    ("Bjork/Debut.mp3", "mb-bjork", False),
    ("Bjork/Vespertine.mp3", "mb-bjork", False),
    ("Robyn/BodyTalk.mp3", None, False),
    # Other bytes under one name: both kept, the incoming renamed.
    ("Thomas Dolby/The Golden Age of Wireless/01.mp3", "mb-dolby", False),
    ("Thomas Dolby/.DS_Store", None, False),
    ("Thomas Dolby/._.DS_Store", None, False),
    ("Dolby, Thomas/._.DS_Store", None, False),
    ("Dolby, Thomas/Aliens/01.mp3", "mb-dolby", False),
    ("Dolby, Thomas/.DS_Store", None, False),
    # A catalogued file loose in the music folder itself, in no artist's folder: left, and said.
    ("loose.mp3", "mb-lorde", False),
    # A nested artist's clutter goes with that artist, not into its host.
    ("Fleetwood Mac/.DS_Store", None, False),
    ("Fleetwood Mac/Nicks, Stevie/.DS_Store", None, False),
]

EXPECTED = {
    "Dylan, Bob/Blonde (1966)/01.mp3", "Dylan, Bob/Blonde (1966)/02.mp3", "Dylan, Bob/Highway (1965)/01.mp3",
    "Dylan, Bob/Highway (1965)/bonus.mp3", "Dylan, Bob/Greatest_Hits/01.mp3", "Dylan, Bob/Greatest_Hits/folder.jpg",
    "Steely Dan/Aja (1977)/01.mp3", "Steely Dan/Aja (1977)/02.mp3", "Fagen, Donald/Kamakiriad (1993)/01.mp3",
    "Fleetwood Mac/Rumours (1977)/01.mp3", "Nicks, Stevie/Bella_Donna/01.mp3", "Nicks, Stevie/Bella_Donna/02.mp3",
    "Nicks, Stevie/Bella_Donna/03.mp3", "Alice in Chains/GH.mp3", "Alice in Chains/GH.cue",
    "Alice in Chains/Jar of Flies (1994)/01.mp3", "AC_DC/Live.mp3", "AC_DC/Live.cue",
    "AC_DC/Back in Black (1980)/01.mp3", "Williams, John/Star Wars/01.mp3", "Williams, John/Star Wars/02.mp3",
    "Williams, John (guitarist)/Cavatina/01.mp3", "Various Artists/Comp (2000)/01.mp3",
    "Various Artists/Comp (2000)/02.mp3", "Lorde/Royals.mp3", "Various Artists/Mixed/01.mp3",
    "Various Artists/Mixed/02.mp3", "Children's/Song.mp3", "Sounds/beep.wav",
    "Doors, The/Strange_Days/01.mp3", "Morrison, Jim/An_American_Prayer/01.mp3",
    "Morrison, Jim/An_American_Prayer/02.mp3", "Morrison, Jim/An_American_Prayer/03.mp3",
    "Williams, Pharrell/Happy.mp3", "Williams, Pharrell/HappyLive.mp3",
    "Fleetwood Mac/.DS_Store", "Nicks, Stevie/.DS_Store",
    "Paul Oakenfold/Tranceport (1998)/mix.mp3", "Steely Dan/LightAsAFeather.mp3",
    "Steely Dan/Gaucho (1980)/01.mp3", "Steely Dan/Live mix/01.mp3", "Steely Dan/Live mix/02.mp3",
    "Fagen, Donald/Morph the Cat/01.mp3", "Fagen, Donald/folder.jpg",
    "Fagen, Donald/TheNightfly.mp3", "Fagen, Donald/TheNightfly.cue",
    "Fleetwood Mac/Fleetwood Mac/Disc 1/01.mp3", "Fleetwood Mac/Fleetwood Mac/Disc 2/01.mp3",
    "Dylan, Bob/Nashville Skyline/01.mp3", "Steely Dan/Steely Dan/01.mp3",
    "Robyn/BodyTalk.mp3", "Björk/Debut.mp3", "Björk/Vespertine.mp3",
    "Dolby, Thomas/The Golden Age of Wireless/01.mp3", "Dolby, Thomas/Aliens/01.mp3",
    "Dolby, Thomas/.DS_Store", "Dolby, Thomas/.DS_Store (2)",
    "Dolby, Thomas/._.DS_Store", "Dolby, Thomas/._.DS_Store (2)",
    "loose.mp3",
}
# Files whose bytes are another's: a true duplicate.
SAME_BYTES = {"Robyn/BodyTalk.mp3": "Bjork/BodyTalk.mp3"}
DROPPED = 1


def build(tmp, tree=TREE):
    root = os.path.join(tmp, "Music")
    data = os.path.join(tmp, "data")
    os.makedirs(data)
    os.makedirs(os.path.join(root, "_Rips"))
    insensitive = None
    lib = os.path.join(data, "library.db")
    c = sqlite3.connect(lib)
    c.executescript(open(SCHEMA, encoding="utf-8").read())
    for m, n, s, _, _ in ARTISTS:
        c.execute("INSERT INTO artists (mbid, name, sort_name, source) VALUES (?,?,?,'test')", (m, n, s))
    c.execute("INSERT INTO releases (mbid, title, source, artist_credit) VALUES ('rel-va','Comp','test','Various Artists')")
    fid = 0
    for rel, artist, va in tree:
        disk_rel = rel
        if rel.startswith("Alice In Chains/Jar") and insensitive is False:
            # A disk that minds case holds both spellings as two real folders,
            # as lempi02w did [SPEC-PNM-001]; both must end in one.
            disk_rel = rel.replace("Alice In Chains", "Alice in Chains", 1)
        full = os.path.join(root, *disk_rel.split("/"))
        os.makedirs(os.path.dirname(full), exist_ok=True)
        body = f"audio:{SAME_BYTES.get(rel, rel)}".encode()
        with open(full, "wb") as fh:
            fh.write(body)
        if artist is None:
            continue
        if insensitive is None:
            insensitive = os.path.exists(full.upper()) if full.upper() != full else False
        fid += 1
        stored = full
        if rel.startswith("Alice In Chains/Jar") and insensitive:
            stored = full.replace("Alice In Chains", "Alice in Chains")   # the hub's own drift [SPEC-PNM-001]
        md5 = f"md5-{fid}"
        c.execute("INSERT INTO files (file_id, audio_md5, path, size_bytes, mtime, format, duration_ms, first_seen, "
                  "last_seen, sha256) VALUES (?,?,?,?,0,'mp3',1000,?, 'x', ?)",
                  (fid, md5, stored, len(body), f"2026-01-{fid:02d}", hashlib.sha256(body).hexdigest()))
        # A tuple is a whole album or mix in one file: one album passage per artist named.
        for i, who in enumerate(artist if isinstance(artist, tuple) else (artist,)):
            rec = f"rec-{fid}-{i}"
            c.execute("INSERT OR IGNORE INTO recordings (mbid, title, source) VALUES (?, 't', 'test')", (rec,))
            c.execute("INSERT INTO recording_artists (mbid, artist_mbid, weight, source) VALUES (?,?,1.0,'test')",
                      (rec, who))
            pid = c.execute("INSERT INTO passages (file_id, kind, start_ms, end_ms, boundary_src) "
                            "VALUES (?, 'album', ?, ?, 'test')", (fid, i * 1000, i * 1000 + 1000)).lastrowid
            c.execute("INSERT INTO passage_recordings (passage_id, mbid, source) VALUES (?,?,'test')", (pid, rec))
        if va:
            c.execute("INSERT INTO file_releases (audio_md5, release_mbid, source) VALUES (?, 'rel-va', 'test')", (md5,))
    c.commit()
    c.close()
    lis = os.path.join(data, "listener.db")
    c = sqlite3.connect(lis)
    c.execute("CREATE TABLE file_checks (audio_md5 TEXT PRIMARY KEY, checked_at TEXT, outcome TEXT, "
              "size INTEGER, path TEXT, detail TEXT)")
    c.execute("INSERT INTO file_checks SELECT audio_md5, 't', 'ok', size_bytes, path, NULL FROM files", ()) \
        if False else None
    src = sqlite3.connect(lib)
    for md5, path in src.execute("SELECT audio_md5, path FROM files"):
        c.execute("INSERT INTO file_checks VALUES (?, 't', 'ok', 1, ?, NULL)", (md5, path))
    src.close()
    c.commit()
    c.close()
    names = os.path.join(data, "artist_names.db")
    c = sqlite3.connect(names)
    c.execute("CREATE TABLE artist_names (mbid TEXT PRIMARY KEY, name TEXT, sort_name TEXT, disambiguation TEXT, "
              "area TEXT, folder TEXT, read_at TEXT NOT NULL, source TEXT NOT NULL DEFAULT 'musicbrainz')")
    for m, n, _, mb_sort, dis in ARTISTS:
        if mb_sort:
            c.execute("INSERT INTO artist_names (mbid, name, sort_name, disambiguation, read_at) VALUES (?,?,?,?,'t')",
                      (m, n, mb_sort, dis))
    c.commit()
    c.close()
    kept = os.path.join(tmp, "kept.txt")
    with open(kept, "w", encoding="utf-8") as fh:
        fh.write("# test\nChildren's\n")
    console = os.path.join(data, "library.console.db")
    c = sqlite3.connect(console)
    c.execute("CREATE TABLE jobs (job_id INTEGER PRIMARY KEY, kind TEXT, target TEXT, state TEXT, plan TEXT, "
              "result TEXT, created_at TEXT, started_at TEXT, ended_at TEXT)")
    c.commit()
    c.close()
    return dict(root=root, lib=lib, lis=lis, names=names, kept=kept, console=console,
                backups=os.path.join(data, "backups"))


def run(env, *args, fail_after=None):
    common = ["--root", env["root"], "--library", env["lib"], "--listener", env["lis"], "--names", env["names"],
              "--kept", env["kept"], "--console", env["console"], "--backups", env["backups"]]
    cmd = [sys.executable, os.path.join(HERE, "artist_folders.py"), args[0]]
    cmd += common + list(args[1:]) if args[0] in ("plan", "commit", "names") else list(args[1:])
    e = dict(os.environ, PYTHONIOENCODING="utf-8")
    if fail_after is not None:
        e["LEMPI_AF_FAIL_AFTER"] = str(fail_after)
    r = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", env=e, timeout=120)
    return r.returncode, r.stdout + r.stderr


def tree(root):
    out = {}
    for d, _, fs in os.walk(root):
        for f in fs:
            full = os.path.join(d, f)
            out[os.path.relpath(full, root).replace(os.sep, "/")] = open(full, "rb").read()
    return out


def planned(env):
    code, out = run(env, "plan", "--json", os.path.join(env["root"], "..", "plan.json"))
    p = json.load(open(os.path.join(env["root"], "..", "plan.json"), encoding="utf-8"))
    return code, out, len(p["ops"]), len(p["rows"])


def catalogue_points_at_files(env):
    c = sqlite3.connect(env["lib"])
    bad = [p for (p,) in c.execute("SELECT path FROM files") if not os.path.isfile(p)]
    rows = dict(c.execute("SELECT audio_md5, path FROM files"))
    c.close()
    c = sqlite3.connect(env["lis"])
    checks = dict(c.execute("SELECT audio_md5, path FROM file_checks"))
    c.close()
    return bad, rows, checks


def expected_state(env, before):
    """The three conditions, and the layout of EXPECTED."""
    after = tree(env["root"])
    files = {k for k in after}
    # No content lost: every distinct file's bytes still there. No duplicate
    # kept: exactly the dropped duplicates fewer.
    check(set(before.values()) == set(after.values()),
          "a file's bytes are no longer anywhere under the music folder: a file was lost")
    check(len(after) == len(before) - DROPPED, f"{len(before)} files before, {len(after)} after, {DROPPED} dropped")
    check(len(set(v for k, v in after.items() if k.endswith(".mp3"))) == len([k for k in after if k.endswith(".mp3")]),
          "two audio files under the music folder hold the same bytes: a duplicate was kept")
    check(files == EXPECTED | {"_Rips"} - {"_Rips"},
          f"layout differs: missing {sorted(EXPECTED - files)}, unexpected {sorted(files - EXPECTED)}")
    bad, rows, checks = catalogue_points_at_files(env)
    check(not bad, f"catalogue rows naming no file: {bad}")
    check(rows == checks, "the listener's file_checks paths do not follow the catalogue's")
    for md5, path in rows.items():
        rel = os.path.relpath(path, env["root"]).replace(os.sep, "/")
        check(rel in after and after[rel].decode().startswith("audio:"),
              f"{md5} points at {rel}, which is not its file")
    alice = [e for e in os.listdir(env["root"]) if e.lower() == "alice in chains"]
    check(alice == ["Alice in Chains"], f"the change of case did not land: {alice}")
    check(os.path.isdir(os.path.join(env["root"], "_Rips")), "the system folder _Rips was touched")


def main(tmp) -> int:
    print("the plan: every case, no conflict, nothing written")
    env = build(os.path.join(tmp, "a"))
    before = tree(env["root"])
    code, out, ops, rows = planned(env)
    check(code == 0, f"plan refused:\n{out}")
    check(tree(env["root"]) == before, "a plan changed the disk")
    check("told apart: " in out and "Williams, John (guitarist)" in out, f"the two John Williams:\n{out}")
    check("uncatalogued audio, moving only with its folder: 2" in out, f"uncatalogued count:\n{out}")
    check("duplicate dropped, the same bytes kept at Robyn" in out and "Björk" in out and "BodyTalk.mp3" in out,
          f"the duplicate is said:\n{out}")
    check(".DS_Store (2)" in out and "._.DS_Store (2)" in out, f"the renamed incoming files are said:\n{out}")
    check("loose in the music folder itself" in out and "1, e.g. loose.mp3" in out, f"the loose file is said:\n{out}")

    print("a commit with the wrong expectation is refused, and moves nothing")
    code, out = run(env, "commit", "--expect-ops", str(ops + 1), "--expect-rows", str(rows))
    check(code != 0 and "refused" in out and tree(env["root"]) == before, out)

    print("a busy console refuses a commit")
    c = sqlite3.connect(env["console"])
    c.execute("INSERT INTO jobs (kind, state) VALUES ('star-sync', 'running')")
    c.commit()
    code, out = run(env, "commit", "--expect-ops", str(ops), "--expect-rows", str(rows))
    check(code != 0 and "running or queued" in out and tree(env["root"]) == before, out)
    c.execute("DELETE FROM jobs")
    c.commit()
    c.close()

    print("the commit: the layout, every byte kept, every row and check following its file")
    code, out = run(env, "commit", "--expect-ops", str(ops), "--expect-rows", str(rows))
    check(code == 0 and "VERIFIED" in out, out)
    expected_state(env, before)
    n = sqlite3.connect(env["names"])
    folders = dict(n.execute("SELECT mbid, folder FROM artist_names WHERE folder IS NOT NULL"))
    n.close()
    check(folders.get("mb-jw2") == "Williams, John (guitarist)" and folders.get("mb-jw1") == "Williams, John",
          f"the disambiguation was not recorded: {folders}")
    code, out, ops2, rows2 = planned(env)
    check(ops2 == 0 and rows2 == 0, f"a second plan still finds work: {ops2} ops, {rows2} rows\n{out}")

    print("undo puts back every path, on disk and in the catalogue")
    folder = [os.path.join(env["backups"], d) for d in os.listdir(env["backups"])][0]
    code, out = run(env, "undo", folder)
    check(code == 0 and "matches" in out, out)
    check(tree(env["root"]) == before, "undo did not restore the tree exactly")
    bad, rows_now, _ = catalogue_points_at_files(env)
    check(not bad, f"after undo, rows naming no file: {bad}")

    print("a run stopped part way is finished by resume, to the same end")
    env = build(os.path.join(tmp, "b"))
    before = tree(env["root"])
    code, out, ops, rows = planned(env)
    code, out = run(env, "commit", "--expect-ops", str(ops), "--expect-rows", str(rows), fail_after=5)
    check(code != 0 and "stopped before operation" in out, out)
    c = sqlite3.connect(env["lib"])
    still_old = c.execute("SELECT count(*) FROM files WHERE path LIKE '%Bob Dylan%'").fetchone()[0]
    c.close()
    check(still_old > 0, "the catalogue was rewritten before the moves were done")
    folder = [os.path.join(env["backups"], d) for d in os.listdir(env["backups"])][0]
    code, out = run(env, "resume", folder)
    check(code == 0 and "VERIFIED" in out, out)
    expected_state(env, before)

    print("a moved file whose bytes then change fails the verification")
    victim = os.path.join(env["root"], "Lorde", "Royals.mp3")
    with open(victim, "ab") as fh:
        fh.write(b"!")
    code, out = run(env, "resume", folder)
    check(code != 0 and "BYTES CHANGED BY THE RUN" in out and "NOT VERIFIED" in out, out)

    print("a file not hashed -- a cover -- found elsewhere than the plan put it fails the verification")
    os.rename(os.path.join(env["root"], "Dylan, Bob", "Greatest_Hits", "folder.jpg"),
              os.path.join(env["root"], "Dylan, Bob", "folder.jpg"))
    code, out = run(env, "resume", folder)
    check(code != 0 and "NOT where the plan put it" in out and "NOT VERIFIED" in out, out)

    print("a duplicate whose twin changed after the plan is not removed")
    env = build(os.path.join(tmp, "g"))
    code, out, ops, rows = planned(env)
    p = json.load(open(os.path.join(env["root"], "..", "plan.json"), encoding="utf-8"))
    at = next(i for i, o in enumerate(p["ops"]) if o["op"] == "drop")
    code, out = run(env, "commit", "--expect-ops", str(ops), "--expect-rows", str(rows), fail_after=at)
    check(code != 0 and "stopped before operation" in out, out)
    kept = os.path.join(env["root"], "Robyn", "BodyTalk.mp3")
    with open(kept, "ab") as fh:
        fh.write(b"changed")
    folder = [os.path.join(env["backups"], d) for d in os.listdir(env["backups"])][0]
    code, out = run(env, "resume", folder)
    check(code != 0 and "no longer the same bytes" in out, f"a changed twin did not stop the drop:\n{out}")
    check(os.path.isfile(os.path.join(env["root"], "Björk", "BodyTalk.mp3")),     # its folder renamed first
          "the copy was removed anyway")

    print("a catalogue hash wrong before the run is reported, and not blamed on it")
    env = build(os.path.join(tmp, "e"))
    c = sqlite3.connect(env["lib"])
    c.execute("UPDATE files SET sha256 = 'stale' WHERE path LIKE '%Royals%'")
    c.commit()
    c.close()
    code, out, ops, rows = planned(env)
    code, out = run(env, "commit", "--expect-ops", str(ops), "--expect-rows", str(rows))
    check(code == 0 and "VERIFIED" in out and "already differing before the run: 1" in out, out)

    print("a stopped run can be undone instead")
    env = build(os.path.join(tmp, "c"))
    before = tree(env["root"])
    code, out, ops, rows = planned(env)
    run(env, "commit", "--expect-ops", str(ops), "--expect-rows", str(rows), fail_after=7)
    folder = [os.path.join(env["backups"], d) for d in os.listdir(env["backups"])][0]
    code, out = run(env, "undo", folder)
    check(code == 0 and tree(env["root"]) == before, f"undo of a stopped run:\n{out}")

    print("two albums of one name meeting in one artist's folder are refused before anything moves")
    clash = TREE + [("Bob Dylan/Greatest_Hits/01.mp3", "mb-dylan", False)]
    env = build(os.path.join(tmp, "d"), clash)
    before = tree(env["root"])
    code, out, ops, rows = planned(env)
    check(code != 0 and "already holds Greatest_Hits" in out, out)
    code, out = run(env, "commit", "--expect-ops", str(ops), "--expect-rows", str(rows))
    check(code != 0 and tree(env["root"]) == before, f"a refused plan moved something:\n{out}")

    print("the writers of new music: the artist's folder from a release, and from a tag")
    sys.path.insert(0, HERE)
    import artist_folders as af
    os.environ.pop("LEMPI_ARTIST_NAMES", None)
    rel = lambda m, n, s, d=None: {"artist-credit": [{"artist": {"id": m, "name": n, "sort-name": s,  # noqa: E731
                                                                  "disambiguation": d}}]}
    check(af.folder_for_release(rel(VA, "Various Artists", "Various Artists")) == "Various Artists", "VA release")
    check(af.folder_for_release(rel("x", "Bob Dylan", "Dylan, Bob")) == "Dylan, Bob",
          "with no names database, a release files under its own sort name")
    check(af.folder_for_release({"artist-credit": []}) is None, "a release naming no artist gives no folder")
    check(af.folder_for_release(rel("x", "AC/DC", "AC/DC")) == "AC_DC", "a sort name is cleaned")
    env = build(os.path.join(tmp, "f"))
    n = sqlite3.connect(env["names"])
    n.execute("UPDATE artist_names SET folder = 'Williams, John' WHERE mbid = 'mb-jw1'")
    n.execute("UPDATE artist_names SET folder = 'Dylan, Bob' WHERE mbid = 'mb-dylan'")
    n.commit()
    n.close()
    check(af.folder_for_release(rel("mb-jw2", "John Williams", "Williams, John", "guitarist"), env["names"])
          == "Williams, John (guitarist)", "a second artist of one sort name is told apart")
    check(af.folder_for_release(rel("mb-jw1", "John Williams", "Williams, John", "composer"), env["names"])
          == "Williams, John", "the artist holding the name keeps it")
    check(af.folder_for_name("bob dylan", env["names"]) == "Dylan, Bob", "a tag naming a known artist")
    check(af.folder_for_name("John Williams", env["names"]) == "John Williams",
          "a tag naming two artists is not guessed at: its own words, cleaned")
    check(af.folder_for_name("Nobody Known?", env["names"]) == "Nobody Known_", "an unknown tag, cleaned")
    os.environ["LEMPI_ARTIST_NAMES"] = env["names"]
    check(af.folder_for_name("Bob Dylan") == "Dylan, Bob", "LEMPI_ARTIST_NAMES is read when set")
    os.environ.pop("LEMPI_ARTIST_NAMES", None)
    check(af.folder_for_name("Bob Dylan") == "Bob Dylan", "unset, no names database is read")

    print("a file loose in the music folder goes where the hub keeps it, once the artist folders are done")
    env = build(os.path.join(tmp, "h"))
    c = sqlite3.connect(env["lib"])
    md5, = c.execute("SELECT audio_md5 FROM files WHERE path LIKE '%loose.mp3'").fetchone()
    c.close()
    hub_map = os.path.join(tmp, "hub-map.json")
    with open(hub_map, "w", encoding="utf-8") as fh:
        json.dump({"root": "C:/hub/Music", "made": "test", "files": {md5: "Lorde/Pure Heroine (2013)/loose.mp3"}}, fh)
    code, out = run(env, "plan", "--hub-layout", hub_map)
    check("after this run: plan again to place it" in out, f"the loose pass ran beside pending artist moves:\n{out}")
    code, out, ops, rows = planned(env)
    code, out = run(env, "commit", "--expect-ops", str(ops), "--expect-rows", str(rows))
    check(code == 0 and "VERIFIED" in out, out)
    before = tree(env["root"])
    code, out = run(env, "plan", "--hub-layout", hub_map, "--json", os.path.join(tmp, "hplan.json"))
    p = json.load(open(os.path.join(tmp, "hplan.json"), encoding="utf-8"))
    check("placed where the hub keeps them: 1" in out and [o["op"] for o in p["ops"]] == ["mkdir", "move"],
          f"the loose pass: {[o['op'] for o in p['ops']]}\n{out}")
    code, out = run(env, "commit", "--hub-layout", hub_map, "--expect-ops", str(len(p["ops"])),
                    "--expect-rows", str(len(p["rows"])))
    check(code == 0 and "VERIFIED" in out, f"the loose pass's commit:\n{out}")
    after = tree(env["root"])
    check("loose.mp3" not in after and after.get("Lorde/Pure Heroine (2013)/loose.mp3") == before["loose.mp3"],
          "the loose file is not where the hub keeps it, with its bytes")
    c = sqlite3.connect(env["lib"])
    row, = c.execute("SELECT path FROM files WHERE audio_md5 = ?", (md5,)).fetchone()
    c.close()
    check(row.replace("\\", "/").endswith("Lorde/Pure Heroine (2013)/loose.mp3") and os.path.isfile(row),
          f"its catalogue row does not follow it: {row}")
    code, out = run(env, "plan", "--hub-layout", hub_map)
    check("operations: 0" in out, f"a second loose pass still finds work:\n{out}")
    folder = sorted(os.path.join(env["backups"], d) for d in os.listdir(env["backups"]))[-1]
    code, out = run(env, "undo", folder)
    check(code == 0 and tree(env["root"]) == before, f"undo of the loose pass:\n{out}")

    print("where star_sync cannot load -- an appliance, no cryptography -- the node's backup is used")
    src = os.path.join(tmp, "fallback.db")
    c = sqlite3.connect(src)
    c.execute("CREATE TABLE t (x)")
    c.execute("INSERT INTO t VALUES (42)")
    c.commit()
    c.close()
    saved = sys.modules.get("star_sync")
    sys.modules["star_sync"] = None           # `import star_sync` now raises ImportError
    try:
        af.backup(src, os.path.join(tmp, "fallback-copy.db"))
    finally:
        if saved is None:
            sys.modules.pop("star_sync", None)
        else:
            sys.modules["star_sync"] = saved
    c = sqlite3.connect(os.path.join(tmp, "fallback-copy.db"))
    check(c.execute("SELECT x FROM t").fetchone() == (42,) and c.execute("PRAGMA integrity_check").fetchone()[0] == "ok",
          "the node's backup did not make a whole copy")
    c.close()

    print()
    if FAILED:
        print(f"{len(FAILED)} FAILED")
        return 1
    print("all passed")
    return 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as t:
        sys.exit(main(t))
