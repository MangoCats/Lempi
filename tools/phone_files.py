#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Which files go to phones [SPEC087].

Each file the hub holds is either one a phone export may send or one it
leaves out. The choice is the hub's, made in Vipunen's Phone page
[SPEC-PHF-040] or by `seed-from-sims` below, and read by the phone export
(`member_bundles.plan`) [SPEC-PHF-030].

    python tools/phone_files.py data/library.db summary
    python tools/phone_files.py data/library.db set <audio_md5> yes|no
    python tools/phone_files.py data/library.db seed-from-sims \\
        --sim-library data/sim/pair-2026-11-30/library.db \\
        --results data/sim/pause-2026-12-03/merged.db:1 ... [--note TEXT]

**Kept in Vipunen's sidecar**, `<library>.console.db`, beside the hub's
programmes [SPEC-PGM-210] -- not in the library pair [SPEC-PHF-020]. The
choice is the hub's about what it sends, not a fact about the music: no node
needs it, star sync never reads the sidecar, and a bundle never carries it.

**A file with no row goes to phones.** That is every file inducted after the
last seeding, until a person says otherwise.
"""
import argparse
import json
import os
import re
import sqlite3
import sys
from collections import Counter

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import lempi_db  # noqa: E402
import mesh as meshmod  # noqa: E402
from programmes import sidecar_for  # noqa: E402

DDL = """
CREATE TABLE IF NOT EXISTS phone_files (
    audio_md5  TEXT PRIMARY KEY,                       -- files.audio_md5
    to_phone   INTEGER NOT NULL CHECK (to_phone IN (0, 1)),
    set_by     TEXT NOT NULL,                          -- 'person', or what seeded it
    set_at     TEXT NOT NULL                           -- UTC, ISO 8601
) WITHOUT ROWID;
"""

PERSON = "person"
MD5 = re.compile(r"^[0-9a-f]{32}$")
SHOW = ("all", "yes", "no")


def connect(db: str) -> sqlite3.Connection:
    """The sidecar, read-write, the table made if it is not there yet."""
    c = sqlite3.connect(sidecar_for(db), timeout=10)
    c.executescript(DDL)
    return c


def designations(db: str) -> dict:
    """Every row: `audio_md5 -> (to_phone, set_by, set_at)`. Read-only, and
    nothing made: a sidecar or table that does not exist yet has no rows."""
    path = sidecar_for(db)
    if not os.path.isfile(path):
        return {}
    c = sqlite3.connect(lempi_db.sqlite_uri(path), uri=True, timeout=10)
    try:
        if not c.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='phone_files'").fetchone():
            return {}
        return {m: (bool(t), by, at) for m, t, by, at in
                c.execute("SELECT audio_md5, to_phone, set_by, set_at FROM phone_files")}
    finally:
        c.close()


def not_for_phone(db: str) -> set:
    """The files a phone export leaves out [SPEC-PHF-030]."""
    return {m for m, (t, _, _) in designations(db).items() if not t}


def for_phones(db: str) -> dict:
    """What a phone is handed over the members' channel [SPEC-PHF-060]: every
    file the hub does not send, by audio_md5, for the phone to find among its
    own and offer to remove. Sorted, so two askings of an unchanged choice
    read the same."""
    no = sorted(not_for_phone(db))
    return {"not_for_phone": no, "count": len(no)}


def removed_from_phone(mdir: str, fp: str, md5s: list) -> int:
    """A phone took these files off [SPEC-PHF-060]: it no longer holds them, so
    neither record of what it holds may say so -- else ticking one again would
    never send it, the export taking it as already there. Returns how many of
    them either record named."""
    gone = {str(m).strip().lower() for m in md5s if MD5.match(str(m).strip().lower())}
    import member_bundles  # noqa: E402  -- imported here: it imports this module
    import member_updates  # noqa: E402
    n = set()
    for path in (os.path.join(member_updates._dir(mdir, fp), "delivered.json"),
                 os.path.join(member_bundles._dir(mdir, fp), "delivered.json")):
        if not os.path.isfile(path):
            continue
        with open(path, encoding="utf-8") as fh:
            held = json.load(fh)
        if isinstance(held, dict):
            n |= gone & held.keys()
            kept = {m: v for m, v in held.items() if m not in gone}
        else:
            n |= gone & set(held)
            kept = sorted(m for m in held if m not in gone)
        meshmod.atomic_write(path, json.dumps(kept))
    return len(n)


def set_file(db: str, md5: str, to_phone: bool, by: str = PERSON) -> dict:
    """One file's choice, as a person makes it on the Phone page."""
    md5 = str(md5 or "").strip().lower()
    if not MD5.match(md5):
        raise ValueError("not an audio_md5")
    at = meshmod.now()
    c = connect(db)
    try:
        with c:
            c.execute("INSERT INTO phone_files (audio_md5, to_phone, set_by, set_at) VALUES (?, ?, ?, ?) "
                      "ON CONFLICT (audio_md5) DO UPDATE SET to_phone = excluded.to_phone, "
                      "set_by = excluded.set_by, set_at = excluded.set_at",
                      (md5, int(bool(to_phone)), by, at))
    finally:
        c.close()
    return {"audio_md5": md5, "to_phone": bool(to_phone), "set_by": by, "set_at": at}


def browse(conn, db: str, q: str = "", show: str = "all", offset: int = 0, limit: int = 200) -> dict:
    """The Phone page's list [SPEC-PHF-040]: the library's files whose path,
    artist, album and title hold every word of `q`, by path, each with its
    choice. `conn` is the console's own read-only connection to the library."""
    if show not in SHOW:
        raise ValueError(f"show is one of {', '.join(SHOW)}")
    every = _named(conn)
    words = q.strip().casefold().split()
    rows = [r for r in every if all(w in r["find"] for w in words)]
    des = designations(db)

    def tally(pairs):
        out = {"yes": [0, 0], "no": [0, 0]}
        for m, size in pairs:
            k = "yes" if des.get(m, (True,))[0] else "no"
            out[k][0] += 1
            out[k][1] += size or 0
        return {k: {"files": n, "bytes": b} for k, (n, b) in out.items()}

    items = []
    for r in rows:
        t, by, at = des.get(r["audio_md5"], (True, None, None))
        if show == "yes" and not t or show == "no" and t:
            continue
        items.append({k: v for k, v in r.items() if k != "find"} | {"to_phone": t, "set_by": by, "set_at": at})
    offset, limit = max(0, int(offset)), max(1, min(1000, int(limit)))
    return {"matched": len(items), "offset": offset, "files": items[offset:offset + limit],
            "in_selection": tally((r["audio_md5"], r["size_bytes"]) for r in rows),
            "library": tally((r["audio_md5"], r["size_bytes"]) for r in every),
            "unset": sum(1 for r in every if r["audio_md5"] not in des)}


def _named(conn) -> list:
    """Every file by path, named as the catalogue names it -- its release's
    title, its first radio passage's recording and that recording's artist --
    or by its tags where the catalogue has no name, as it lacks one for an
    unidentified file. On the hub of 2026-12-03 the tags alone left 1,634 of
    7,449 files without an artist. A table the library lacks names nothing."""
    have = {n for (n,) in conn.execute("SELECT name FROM sqlite_master WHERE type = 'table'")}
    first = ("(SELECT pr.mbid FROM passages p JOIN passage_recordings pr ON pr.passage_id = p.passage_id "
             "WHERE p.file_id = f.file_id ORDER BY p.kind = 'radio' DESC, p.start_ms, pr.weight DESC LIMIT 1)")
    cols = {
        "tag_artist": "t.artist" if "file_tags" in have else "NULL",
        "tag_album": "t.album" if "file_tags" in have else "NULL",
        "tag_title": "t.title" if "file_tags" in have else "NULL",
        "album": ("(SELECT rl.title FROM file_releases fr JOIN releases rl ON rl.mbid = fr.release_mbid "
                  "WHERE fr.audio_md5 = f.audio_md5)") if {"file_releases", "releases"} <= have else "NULL",
        "title": f"(SELECT r.title FROM recordings r WHERE r.mbid = {first})"
                 if {"passage_recordings", "recordings"} <= have else "NULL",
        # Distinct: one name under two artist MBIDs read "Bob Dylan, Bob Dylan".
        "artist": ("(SELECT group_concat(name, ', ') FROM (SELECT DISTINCT a.name FROM recording_artists ra "
                   f"JOIN artists a ON a.mbid = ra.artist_mbid WHERE ra.mbid = {first}))")
                  if {"passage_recordings", "recording_artists", "artists"} <= have else "NULL",
        "passages": "(SELECT count(*) FROM passages p WHERE p.file_id = f.file_id AND p.kind = 'radio')",
    }
    join = "LEFT JOIN file_tags t ON t.file_id = f.file_id" if "file_tags" in have else ""
    sql = (f"SELECT f.audio_md5, f.path, f.size_bytes, f.duration_ms, "
           + ", ".join(f"{v} AS {k}" for k, v in cols.items())
           + f" FROM files f {join} ORDER BY f.path COLLATE NOCASE")
    out = []
    for m, path, size, dur, ta, tal, tt, album, title, artist, n in conn.execute(sql):
        r = {"audio_md5": m, "path": path, "size_bytes": size or 0, "duration_ms": dur,
             "artist": artist or ta, "album": album or tal, "title": title or tt, "passages": n}
        r["find"] = " ".join(str(v) for v in (path, r["artist"], r["album"], r["title"]) if v).casefold()
        out.append(r)
    return out


def seed_from_sims(db: str, sim_library: str, results: list, note: str) -> dict:
    """Every simulated file's choice from simulated years [SPEC-PHF-050]: a file
    from which any passage played in any of `results` (each `DB:RUN`) goes to
    phones, and one from which none did does not. A file the simulation did
    not hold keeps no row, and so goes. Refused if the table has rows already:
    a person's choices are never overwritten by a simulation."""
    sim = sqlite3.connect(lempi_db.sqlite_uri(sim_library), uri=True)
    try:
        md5_of_passage = {p: m for p, m in sim.execute(
            "SELECT p.passage_id, f.audio_md5 FROM passages p JOIN files f ON f.file_id = p.file_id")}
    finally:
        sim.close()
    simulated, played, per_run = set(), set(), {}
    for arg in results:
        path, run = arg.rsplit(":", 1)
        r = sqlite3.connect(lempi_db.sqlite_uri(path), uri=True)
        try:
            held = [p for (p,) in r.execute("SELECT passage_id FROM passages WHERE run_id = ?", (int(run),))]
            heard = {p for (p,) in r.execute("SELECT DISTINCT passage_id FROM plays WHERE run_id = ?", (int(run),))}
        finally:
            r.close()
        if not held:
            raise ValueError(f"{arg}: no such run")
        simulated |= {md5_of_passage[p] for p in held}
        files = {md5_of_passage[p] for p in heard}
        per_run[arg] = len(files)
        played |= files
    lib = lempi_db.connect(db, lempi_db.ROLE_LIBRARY)
    try:
        hub = [m for (m,) in lib.execute("SELECT audio_md5 FROM files")]
    finally:
        lib.close()
    c = connect(db)
    try:
        if c.execute("SELECT count(*) FROM phone_files").fetchone()[0]:
            raise ValueError("phone_files has rows already; a seeding never overwrites a choice")
        at = meshmod.now()
        rows = [(m, int(m in played), note, at) for m in hub if m in simulated]
        with c:
            c.executemany("INSERT INTO phone_files (audio_md5, to_phone, set_by, set_at) VALUES (?, ?, ?, ?)", rows)
    finally:
        c.close()
    n = Counter(t for _, t, _, _ in rows)
    return {"hub_files": len(hub), "simulated": len(simulated), "played_per_run": per_run,
            "to_phone": n[1], "not_to_phone": n[0], "no_row": len(hub) - len(rows),
            "simulated_not_on_hub": len(simulated - set(hub))}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("db", help="the hub's library (its sidecar is beside it)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("summary")
    s = sub.add_parser("set")
    s.add_argument("md5")
    s.add_argument("choice", choices=("yes", "no"))
    sd = sub.add_parser("seed-from-sims")
    sd.add_argument("--sim-library", required=True, help="the library half the simulations ran on")
    sd.add_argument("--results", required=True, nargs="+", help="DB:RUN, one per simulated year")
    sd.add_argument("--note", default=None, help="what set_by records (default names the runs)")
    a = ap.parse_args()
    if a.cmd == "set":
        print(set_file(a.db, a.md5, a.choice == "yes"))
    elif a.cmd == "seed-from-sims":
        note = a.note or "playsim: " + ", ".join(os.path.basename(r) for r in a.results)
        out = seed_from_sims(a.db, a.sim_library, a.results, note)
        print(f"sidecar: {sidecar_for(a.db)}")
        for k, v in out.items():
            print(f"  {k}: {v}")
    conn = lempi_db.connect(a.db, lempi_db.ROLE_LIBRARY)
    try:
        b = browse(conn, a.db, show="all", limit=1)
    finally:
        conn.close()
    for k in ("yes", "no"):
        print(f"{'to phones' if k == 'yes' else 'not to phones'}: {b['library'][k]['files']:,} files, "
              f"{b['library'][k]['bytes'] / 2**30:.2f} GiB")
    print(f"no row (goes to phones): {b['unset']:,}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
