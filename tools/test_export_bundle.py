#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for `export_bundle.py`'s `--md5-file` `[SPEC-MESH-040]`.

Only the new selection path -- reading audio_md5s to include from a file,
the mesh-diff-to-bundle handoff -- not a full test of `export_bundle.py`
end to end, which had no test suite before this and is not what changed.

    python tools/test_export_bundle.py
"""

import json
import os
import sqlite3
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import export_bundle as eb  # noqa: E402

SCHEMA = """
CREATE TABLE files (file_id INTEGER PRIMARY KEY, audio_md5 TEXT NOT NULL UNIQUE,
    path TEXT NOT NULL, size_bytes INTEGER NOT NULL, mtime REAL NOT NULL,
    format TEXT NOT NULL, duration_ms INTEGER NOT NULL,
    first_seen TEXT NOT NULL, last_seen TEXT NOT NULL);
CREATE TABLE file_tags (file_id INTEGER PRIMARY KEY, title TEXT, artist TEXT,
    album TEXT, track_no INTEGER, disc_no INTEGER, has_art INTEGER NOT NULL DEFAULT 0,
    scanned_at INTEGER NOT NULL);
CREATE TABLE passages (passage_id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL,
    kind TEXT NOT NULL, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL,
    lead_in_ms INTEGER, lead_out_ms INTEGER, gain_db REAL, boundary_src TEXT NOT NULL);
CREATE TABLE passage_recordings (passage_id INTEGER NOT NULL, mbid TEXT NOT NULL,
    weight REAL NOT NULL DEFAULT 1.0, source TEXT NOT NULL);
CREATE TABLE recordings (mbid TEXT PRIMARY KEY, title TEXT NOT NULL,
    length_ms INTEGER, source TEXT NOT NULL);
CREATE TABLE recording_artists (mbid TEXT NOT NULL, artist_mbid TEXT NOT NULL,
    weight REAL NOT NULL DEFAULT 1.0, source TEXT NOT NULL);
CREATE TABLE artists (mbid TEXT PRIMARY KEY, name TEXT NOT NULL, sort_name TEXT,
    source TEXT NOT NULL);
CREATE TABLE flavor (subject_kind TEXT NOT NULL, subject_id TEXT NOT NULL,
    characteristic TEXT NOT NULL, class TEXT NOT NULL, value REAL NOT NULL,
    source TEXT NOT NULL, accuracy REAL);
"""

FAILED = []


def check(cond, msg):
    if not cond:
        FAILED.append(msg)
        print(f"  FAIL  {msg}")
    return cond


def build_library(db_path: str, audio_path: str, md5: str) -> None:
    c = sqlite3.connect(db_path)
    c.executescript(SCHEMA)
    c.execute("INSERT INTO files VALUES (1,?,?,4,1.0,'wav',1000,'t','t')", (md5, audio_path))
    c.execute("INSERT INTO passages VALUES (1,1,'radio',0,1000,NULL,NULL,NULL,'x')")
    c.execute("INSERT INTO passage_recordings VALUES (1,'m1',1.0,'s')")
    c.execute("INSERT INTO recordings VALUES ('m1','Song',NULL,'s')")
    c.commit()
    c.close()


def test_md5_file_selects_the_listed_encodings():
    tmp = tempfile.mkdtemp()
    db_path = os.path.join(tmp, "lempi.db")
    audio_path = os.path.join(tmp, "a.wav")
    with open(audio_path, "wb") as fh:
        fh.write(b"RIFF" + (36).to_bytes(4, "little") + b"WAVEfmt ")  # never hashed here, just present
    md5 = "deadbeef00000000000000000000000"
    build_library(db_path, audio_path, md5)

    md5_file = os.path.join(tmp, "approved.txt")
    with open(md5_file, "w", encoding="utf-8") as fh:
        fh.write(f"{md5}\n\n")  # a blank line in the middle -- must be skipped, not treated as a hash

    out_dir = os.path.join(tmp, "bundle")
    old_argv = sys.argv
    sys.argv = ["export_bundle.py", db_path, "--md5-file", md5_file, "--root", tmp, "-o", out_dir]
    try:
        rc = eb.main()
    finally:
        sys.argv = old_argv

    check(rc == 0, f"expected a clean export, exit code was {rc}")
    payload_path = os.path.join(out_dir, "payload.json")
    check(os.path.isfile(payload_path), "payload.json must exist after a successful export")
    if os.path.isfile(payload_path):
        with open(payload_path, encoding="utf-8") as fh:
            text = fh.read()
        check(md5 in text, "the approved md5 must actually reach the payload")
        # The byte hash of the file that shipped `[SPEC-PL-087]`, checked
        # against hashlib directly rather than against the exporter's helper.
        import hashlib
        import json
        shipped = os.path.join(out_dir, "audio", "a.wav")
        with open(shipped, "rb") as fh:
            want = hashlib.sha256(fh.read()).hexdigest()
        enc = json.loads(text)["encodings"][0]
        check(enc.get("sha256") == want,
              f"the encoding must carry the shipped file's sha256, got {enc.get('sha256')!r}")


def test_md5_file_combines_with_a_hand_typed_md5():
    tmp = tempfile.mkdtemp()
    db_path = os.path.join(tmp, "lempi.db")
    audio_path = os.path.join(tmp, "a.wav")
    open(audio_path, "wb").close()
    md5 = "cafebabe00000000000000000000000"
    build_library(db_path, audio_path, md5)

    empty_md5_file = os.path.join(tmp, "approved.txt")
    open(empty_md5_file, "w").close()

    out_dir = os.path.join(tmp, "bundle")
    old_argv = sys.argv
    sys.argv = ["export_bundle.py", db_path, "--md5-file", empty_md5_file,
                "--md5", md5, "--root", tmp, "-o", out_dir]
    try:
        rc = eb.main()
    finally:
        sys.argv = old_argv
    check(rc == 0, f"an empty --md5-file plus a hand-typed --md5 must still export, got {rc}")


def test_copy_is_checked_against_the_recorded_byte_hash():
    """[REQ-AND-960]: where the catalogue records a file's sha256, the copy
    that ships must match it; a source changed since induction is refused."""
    import hashlib
    for label, record_right in (("recorded and right", True), ("recorded and wrong", False)):
        tmp = tempfile.mkdtemp()
        db_path = os.path.join(tmp, "lempi.db")
        audio_path = os.path.join(tmp, "a.wav")
        with open(audio_path, "wb") as fh:
            fh.write(b"the bytes as inducted")
        md5 = "0123abcd00000000000000000000000"
        build_library(db_path, audio_path, md5)
        c = sqlite3.connect(db_path)
        c.execute("ALTER TABLE files ADD COLUMN sha256 TEXT")
        right = hashlib.sha256(b"the bytes as inducted").hexdigest()
        c.execute("UPDATE files SET sha256 = ?", (right if record_right else "0" * 64,))
        c.commit()
        c.close()
        old_argv = sys.argv
        sys.argv = ["export_bundle.py", db_path, "--md5", md5, "--root", tmp, "-o", os.path.join(tmp, "bundle")]
        try:
            rc = eb.main()
        finally:
            sys.argv = old_argv
        check(rc == (0 if record_right else 1), f"{label}: exit {rc}")


def test_zip_is_the_whole_bundle_in_one_file():
    """[REQ-AND-230]: --zip writes <out>.zip, payload.json first, then the
    audio under audio/, stored rather than deflated."""
    import zipfile
    tmp = tempfile.mkdtemp()
    db_path = os.path.join(tmp, "lempi.db")
    audio_path = os.path.join(tmp, "a.wav")
    with open(audio_path, "wb") as fh:
        fh.write(b"zip me")
    md5 = "feedface00000000000000000000000"
    build_library(db_path, audio_path, md5)
    out_dir = os.path.join(tmp, "bundle")
    old_argv = sys.argv
    sys.argv = ["export_bundle.py", db_path, "--md5", md5, "--root", tmp, "-o", out_dir, "--zip"]
    try:
        rc = eb.main()
    finally:
        sys.argv = old_argv
    check(rc == 0, f"a clean export with --zip, exit {rc}")
    zpath = out_dir + ".zip"
    if check(os.path.isfile(zpath), "the zip is written beside the bundle folder"):
        with zipfile.ZipFile(zpath) as z:
            infos = z.infolist()
            names = [i.filename for i in infos]
            check(names[0] == "payload.json", f"payload.json comes first: {names}")
            check("audio/a.wav" in names, f"the audio is under audio/: {names}")
            check(all(i.compress_type == zipfile.ZIP_STORED for i in infos), "stored, not deflated")
            check(z.read("audio/a.wav") == b"zip me", "with the bytes that were exported")


def test_payload_only_by_byte_hash_in_parts():
    """[SPEC-PL-095]: selected by the byte hashes a phone found, no audio,
    each encoding carrying its recorded sha256, in parts of --part-size."""
    import json
    import zipfile
    tmp = tempfile.mkdtemp()
    db_path = os.path.join(tmp, "lempi.db")
    c = sqlite3.connect(db_path)
    c.executescript(SCHEMA)
    c.execute("ALTER TABLE files ADD COLUMN sha256 TEXT")
    for i in range(3):
        audio = os.path.join(tmp, f"{i}.wav")
        open(audio, "wb").close()
        c.execute("INSERT INTO files VALUES (?,?,?,4,1.0,'wav',1000,'t','t',?)",
                  (i + 1, f"md5{i:029d}", audio, f"{i:064x}"))
        c.execute("INSERT INTO passages VALUES (?,?,'radio',0,1000,NULL,NULL,NULL,'x')", (i + 1, i + 1))
        c.execute("INSERT INTO passage_recordings VALUES (?,?,1.0,'s')", (i + 1, f"m{i}"))
        c.execute("INSERT INTO recordings VALUES (?,'Song',NULL,'s')", (f"m{i}",))
    c.commit()
    c.close()
    shas = os.path.join(tmp, "found.txt")
    with open(shas, "w", encoding="utf-8") as fh:
        fh.write(f"{0:064x}\n{2:064x}\n{'f' * 64}\n")   # two held, one not
    out_dir = os.path.join(tmp, "naming")
    old_argv = sys.argv
    sys.argv = ["export_bundle.py", db_path, "--sha256-file", shas, "--payload-only",
                "--part-size", "1", "-o", out_dir, "--zip"]
    try:
        rc = eb.main()
    finally:
        sys.argv = old_argv
    check(rc == 0, f"a payload-only export, exit {rc}")
    parts = sorted(os.listdir(out_dir))
    check(parts == ["payload-001.json", "payload-002.json"], f"one part per encoding held: {parts}")
    shipped = []
    for p in parts:
        with open(os.path.join(out_dir, p), encoding="utf-8") as fh:
            shipped += [(e["audio_md5"], e.get("sha256")) for e in json.load(fh)["encodings"]]
    check(sorted(shipped) == [(f"md5{0:029d}", f"{0:064x}"), (f"md5{2:029d}", f"{2:064x}")],
          f"each carries its recorded byte hash: {shipped}")
    with zipfile.ZipFile(out_dir + ".zip") as z:
        names = z.namelist()
    check(names == parts, f"the zip holds the parts and no audio: {names}")


def test_a_file_the_target_has_goes_without_its_audio():
    """`[SPEC-HOLD-080]` --present-md5-file: in the payload, for its holds,
    and no audio -- its source is not even read, so a path that is not there
    proves it."""
    import json
    tmp = tempfile.mkdtemp()
    db_path = os.path.join(tmp, "lempi.db")
    audio_path = os.path.join(tmp, "a.wav")
    with open(audio_path, "wb") as fh:
        fh.write(b"sent")
    build_library(db_path, audio_path, "a" * 32)
    c = sqlite3.connect(db_path)
    c.execute("ALTER TABLE passages ADD COLUMN director_hold TEXT")
    c.execute("INSERT INTO files VALUES (2,?,?,4,1.0,'wav',1000,'t','t')", ("b" * 32, os.path.join(tmp, "gone.wav")))
    c.execute("INSERT INTO passages VALUES (2,2,'radio',0,1000,NULL,NULL,NULL,'x','rip damaged')")
    c.execute("INSERT INTO passage_recordings VALUES (2,'m1',1.0,'s')")
    c.commit()
    c.close()
    missing, present = os.path.join(tmp, "missing.txt"), os.path.join(tmp, "present.txt")
    with open(missing, "w", encoding="utf-8") as fh:
        fh.write("a" * 32 + "\n")
    with open(present, "w", encoding="utf-8") as fh:
        fh.write("b" * 32 + "\n")
    out_dir = os.path.join(tmp, "bundle")
    old_argv = sys.argv
    sys.argv = ["export_bundle.py", db_path, "--md5-file", missing, "--present-md5-file", present, "--root", tmp,
                "-o", out_dir]
    try:
        rc = eb.main()
    finally:
        sys.argv = old_argv
    with open(os.path.join(out_dir, "payload.json"), encoding="utf-8") as fh:
        encs = {e["audio_md5"]: e for e in json.load(fh)["encodings"]}
    shipped = sorted(os.listdir(os.path.join(out_dir, "audio")))
    check(rc == 0 and set(encs) == {"a" * 32, "b" * 32} and shipped == ["a.wav"],
          f"both in the payload, one file's audio: {rc} {sorted(encs)} {shipped}")
    check(encs["b" * 32]["passages"][0].get("hold") == "rip damaged" and "sha256" not in encs["b" * 32],
          f"the hold, and no byte hash for audio not sent: {encs['b' * 32]}")


def test_only_the_covers_the_target_lacks():
    """[SPEC-COV-060] A release named only for a held file sends only the sides
    the target lacks; one whose audio is sent keeps its whole cover."""
    def cov():
        return {"source": "s", "fetched_at": "t", "front": {"file": "f"}, "back": {"file": "b"}}
    doc = {"encodings": [
        {"audio_md5": "held", "passages": [{"recordings": [{"mbid": "r-held"}]}]},
        {"audio_md5": "new", "passages": [{"recordings": [{"mbid": "r-new"}]}]}],
        "releases": [
            {"mbid": "rel-has-it", "tracks": [{"recording": "r-held"}], "cover": cov()},
            {"mbid": "rel-lacks-back", "tracks": [{"recording": "r-held"}], "cover": cov()},
            {"mbid": "rel-lacks-both", "tracks": [{"recording": "r-held"}], "cover": cov()},
            {"mbid": "rel-of-new", "tracks": [{"recording": "r-new"}], "cover": cov()},
            {"mbid": "rel-bare", "tracks": [{"recording": "r-held"}]}]}
    n = eb.trim_covers(doc, {"held"}, {"rel-lacks-back": {"back"}, "rel-lacks-both": {"front", "back"}})
    sides = {r["mbid"]: sorted(k for k in ("front", "back") if k in r.get("cover", {})) for r in doc["releases"]}
    check(n == 3 and sides == {"rel-has-it": [], "rel-lacks-back": ["back"], "rel-lacks-both": ["back", "front"],
                               "rel-of-new": ["back", "front"], "rel-bare": []}, f"dropped {n}, sides {sides}")
    check("cover" not in doc["releases"][0], "a cover with no side left goes entirely")
    check(len(doc["releases"]) == 5, "every release still named, for its album")


def _two_file_library(tmp, first: str, second: str, make_second: bool = True):
    """Two catalogued files under `tmp/Music`, at the relative paths given."""
    root = os.path.join(tmp, "Music")
    db_path = os.path.join(tmp, "lempi.db")
    c = sqlite3.connect(db_path)
    c.executescript(SCHEMA)
    for fid, rel, make in ((1, first, True), (2, second, make_second)):
        p = os.path.join(root, *rel.split("/"))
        if make:
            os.makedirs(os.path.dirname(p), exist_ok=True)
            with open(p, "wb") as fh:
                fh.write(f"bytes {fid}".encode())
        c.execute("INSERT INTO files VALUES (?,?,?,4,1.0,'wav',1000,'t','t')", (fid, f"md5-{fid:027d}", p))
        c.execute("INSERT INTO passages VALUES (?,?,'radio',0,1000,NULL,NULL,NULL,'x')", (fid, fid))
        c.execute("INSERT INTO passage_recordings VALUES (?,?,1.0,'s')", (fid, f"m{fid}"))
        c.execute("INSERT INTO recordings VALUES (?,'Song',NULL,'s')", (f"m{fid}",))
    c.commit()
    c.close()
    return root, db_path


def _export(argv):
    import contextlib
    import io
    out, err = io.StringIO(), io.StringIO()
    old_argv = sys.argv
    sys.argv = ["export_bundle.py", *argv]
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = eb.main()
    finally:
        sys.argv = old_argv
    return rc, out.getvalue() + err.getvalue()


def test_one_name_spelled_two_ways_is_refused_before_copying():
    """[SPEC-PNM-045]: two spellings of one folder in a bundle lose a file on a
    card; refused before a byte is copied, naming them."""
    print("a bundle spelling one folder two ways is refused, nothing copied")
    tmp = tempfile.mkdtemp()
    root, db_path = _two_file_library(tmp, "Alice In Chains/a.wav", "Alice in Chains/b.wav")
    out_dir = os.path.join(tmp, "bundle")
    rc, out = _export([db_path, "--md5", f"md5-{1:027d}", "--md5", f"md5-{2:027d}", "--root", root, "-o", out_dir])
    check(rc == 1 and "two spellings of one name" in out and "Alice In Chains | Alice in Chains" in out,
          f"exit {rc}: {out}")
    check(not os.path.exists(os.path.join(out_dir, "audio")), "something was copied before the refusal")


def test_a_missing_file_is_refused_before_copying():
    print("a bundle with a file not on disk is refused, nothing copied")
    tmp = tempfile.mkdtemp()
    root, db_path = _two_file_library(tmp, "Artist/a.wav", "Artist/gone.wav", make_second=False)
    out_dir = os.path.join(tmp, "bundle")
    rc, out = _export([db_path, "--md5", f"md5-{1:027d}", "--md5", f"md5-{2:027d}", "--root", root, "-o", out_dir])
    check(rc == 1 and "MISSING AUDIO" in out and "gone.wav" in out and "Nothing was copied" in out,
          f"exit {rc}: {out}")
    check(not os.path.exists(os.path.join(out_dir, "audio")), "something was copied before the refusal")


def test_a_clean_bundle_says_the_names_check_and_is_not_stopped_by_it():
    """The rest of the names check reports; it never stops an export."""
    print("a clean bundle prints the last names check, findings and all, and exports")
    tmp = tempfile.mkdtemp()
    root, db_path = _two_file_library(tmp, "Artist/a.wav", "Artist/b.wav")
    rc, out = _export([db_path, "--md5", f"md5-{1:027d}", "--root", root, "-o", os.path.join(tmp, "b1")])
    check(rc == 0 and "names check: no result on record" in out, f"exit {rc}: {out}")
    with open(os.path.join(tmp, "names-check.json"), "w", encoding="utf-8") as fh:
        json.dump({"at": "2026-12-13T12:00:00Z", "state": "findings", "counts": {"artist folders": 3}}, fh)
    rc, out = _export([db_path, "--md5", f"md5-{1:027d}", "--root", root, "-o", os.path.join(tmp, "b2")])
    check(rc == 0 and "3 finding(s)" in out and "not blocking" in out, f"findings stopped an export: {rc}: {out}")


def test_a_file_under_no_music_folder_given_is_refused():
    """[SPEC-PNM-047]: an audio file under no --root given would travel under
    its bare name and land loose in the receiver's music folder -- as 86 did
    on five nodes on 2026-11-24, from a root ending in an invisible CR."""
    print("a file under no music folder given is refused, nothing copied -- with no root, or a wrong one")
    tmp = tempfile.mkdtemp()
    root, db_path = _two_file_library(tmp, "Artist/a.wav", "Artist/b.wav")
    for label, extra in (("no --root", []), ("a root ending in a CR", ["--root", root + "\r"]),
                         ("another folder", ["--root", os.path.join(tmp, "Elsewhere")])):
        out_dir = os.path.join(tmp, "bundle-" + label.replace(" ", "-"))
        rc, out = _export([db_path, "--md5", f"md5-{1:027d}", *extra, "-o", out_dir])
        check(rc == 1 and "would be sent under its bare name" in out and "Nothing was copied" in out,
              f"{label}: exit {rc}: {out}")
        check(not os.path.exists(os.path.join(out_dir, "audio")), f"{label}: something was copied before the refusal")
    rc, out = _export([db_path, "--md5", f"md5-{1:027d}", "--root", root, "-o", os.path.join(tmp, "good")])
    check(rc == 0, f"the right root still exports: {rc}: {out}")
    d = json.load(open(os.path.join(tmp, "good", "payload.json"), encoding="utf-8"))
    check(d["encodings"][0]["bundle_path"] == "Artist/a.wav", f"its place in the bundle: {d['encodings'][0]['bundle_path']}")


def main() -> int:
    test_a_file_under_no_music_folder_given_is_refused()
    test_one_name_spelled_two_ways_is_refused_before_copying()
    test_a_missing_file_is_refused_before_copying()
    test_a_clean_bundle_says_the_names_check_and_is_not_stopped_by_it()
    test_only_the_covers_the_target_lacks()
    test_a_file_the_target_has_goes_without_its_audio()
    test_md5_file_selects_the_listed_encodings()
    test_payload_only_by_byte_hash_in_parts()
    test_zip_is_the_whole_bundle_in_one_file()
    test_md5_file_combines_with_a_hand_typed_md5()
    test_copy_is_checked_against_the_recorded_byte_hash()

    print()
    if FAILED:
        print(f"{len(FAILED)} check(s) failed")
        return 1
    print("export_bundle: all checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
