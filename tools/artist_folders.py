#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Give each artist one folder, named from its MusicBrainz sort name `[SPEC089]` section 4.

    python tools/artist_folders.py names  --root MUSIC          read the sort names (network, paced)
    python tools/artist_folders.py plan   --root MUSIC          what would move; writes nothing
    python tools/artist_folders.py commit --root MUSIC --expect-ops N --expect-rows M
    python tools/artist_folders.py resume BACKUP_DIR            finish a commit that stopped
    python tools/artist_folders.py undo   BACKUP_DIR            put everything back

**What it does.** Each album -- a folder holding audio, or a file loose in an
artist's folder with its sidecars -- is given an artist from the catalogue's
credits `[SPEC-PNM-105]`, and that artist a folder name from its MusicBrainz
sort name `[SPEC-PNM-110]`, told apart from another artist's when two share
one `[SPEC-PNM-115]`. A top-level folder takes the name of the artist most of
its albums belong to, or is a category whose albums go to their artists and
`Various Artists`. A folder on `fixtures/names/kept.txt`, and one whose name
starts `_` (`_Rips`, `_Retired`), is never touched `[SPEC-PNM-120]`.

**How it keeps every file and its data** (the maintainer's conditions,
2026-12-12: no file lost, none left duplicated, no file's data disconnected):
* every change on disk is a rename within the one music folder, never a copy
  and a delete, and none overwrites: a destination that exists is refused
  before anything starts;
* the plan, the catalogue and the listener are backed up first, into
  `data/backups/pre-artist-folders-<UTC>/`, with the whole tree's inventory;
* every operation is journaled before and after it runs, so `resume` can
  finish and `undo` can reverse a run stopped anywhere;
* the catalogue's `files.path`, and the listener's `file_checks.path`, are
  rewritten to what the disk lists `[SPEC-PNM-030]`, after the moves, in one
  transaction each `[SPEC-PNM-075]`. A file is known by its `audio_md5` and
  number, which no move changes, so its passages, plays and stars stay with it;
* afterwards the inventory is taken again and must match, file for file and
  byte for byte, and every moved file is hashed before the run and after it.
  A catalogue hash that differed already is reported, not blamed on the run.

Hub only, as of 2026-12-12: the fleet waits until the hub is done
`[SPEC-PNM-080]`. Paths are compared as Windows compares them.
"""
from __future__ import annotations

import argparse
import collections
import datetime as dt
import hashlib
import json
import os
import re
import sqlite3
import sys
import unicodedata

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
sys.path.insert(0, HERE)
import portable_names as pn  # noqa: E402
from lempi_db import sqlite_uri  # noqa: E402

VA_MBID = "89ad4ac3-39f7-470e-963a-56509c546377"   # MusicBrainz's Various Artists
AUDIO = (".mp3", ".flac", ".m4a", ".mp4", ".aac", ".ogg", ".oga", ".opus", ".wav")   # relink's set
SHARE = 0.8          # [SPEC-PNM-105]: one artist on this share of an album's credited files
OWN_SHARE = 0.5      # a top-level folder is an artist's when that artist has half its albums' files
NAMES_DDL = ("CREATE TABLE IF NOT EXISTS artist_names (mbid TEXT PRIMARY KEY, name TEXT, sort_name TEXT, "
             "disambiguation TEXT, area TEXT, folder TEXT, read_at TEXT NOT NULL, "
             "source TEXT NOT NULL DEFAULT 'musicbrainz')")
KEPT = os.path.join(REPO, "fixtures", "names", "kept.txt")


def say(*parts) -> None:
    print(*parts, flush=True)


def now() -> str:
    return dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


# How the music folder's file system compares names: Windows and exFAT ignore
# case, ext4 does not. Measured on the folder itself, not inferred from the
# host (2026-12-13: smartboardpc is Linux, its music on exFAT); kept in the
# plan, so that `resume` and `undo` compare as the plan did.
FOLD_CASE = os.name == "nt"


def ignores_case(root: str) -> bool:
    """Whether `root`'s file system finds an entry under another case."""
    for e in os.listdir(root):
        other = e.swapcase()
        if other != e:
            return os.path.exists(os.path.join(root, other))
    return os.name == "nt"


def key(p: str) -> str:
    k = os.path.normcase(os.path.normpath(p))
    return pn.fold(k) if FOLD_CASE else k


def same_folder(a: str, b: str) -> bool:
    """Whether two names in one folder are one entry on this disk: equal
    under the fold where it ignores case, equal outright where it minds it.
    Whether two names *clash* -- would be one on a card -- is always the fold."""
    na, nb = unicodedata.normalize("NFC", a), unicodedata.normalize("NFC", b)
    return pn.fold(na) == pn.fold(nb) if FOLD_CASE else na == nb


def under(p: str, top: str) -> bool:
    k, t = key(p), key(top)
    return k == t or k.startswith(t + os.sep)


def in_system(p: str, root: str) -> bool:
    """Whether `p` lies in a top-level folder of `root` whose name starts `_`."""
    rel = os.path.relpath(os.path.normpath(p), os.path.normpath(root))
    return rel.split(os.sep)[0].startswith("_")


def words(name: str) -> frozenset:
    """A folder name's words, whatever their order, case, accents or
    punctuation, without `the` and `and`: `Waters, Roger` and `Roger Waters`
    have the same."""
    s = unicodedata.normalize("NFKD", name)
    s = "".join(ch for ch in s if not unicodedata.combining(ch)).lower().replace("&", " and ")
    return frozenset(w for w in re.split(r"[^\w]+", s) if w and w not in ("the", "and"))


def same_words(a: str, b: str) -> bool:
    wa, wb = words(a), words(b)
    return bool(wa) and wa == wb


def is_audio(name: str) -> bool:
    return name.lower().endswith(AUDIO)


def ro(path: str) -> sqlite3.Connection:
    return sqlite3.connect(sqlite_uri(path), uri=True)


# ------------------------------------------------------------- inventory --
def inventory(root: str) -> dict[str, int]:
    """Every file under `root`, outside `_` folders, relative path to size --
    those lying in `root` itself too, since a loose file can be moved."""
    out = {}
    for top in sorted(os.listdir(root)):
        p = os.path.join(root, top)
        if os.path.isfile(p):
            out[top] = os.path.getsize(p)
            continue
        if top.startswith("_") or not os.path.isdir(p):
            continue
        for d, dirs, files in os.walk(p):
            for f in files:
                full = os.path.join(d, f)
                out[os.path.relpath(full, root)] = os.path.getsize(full)
    return out


def sha256(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for block in iter(lambda: fh.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


# ------------------------------------------------------------- catalogue --
class Catalogue:
    """What the catalogue says of the files under `root`, read once."""

    def __init__(self, library: str, root: str, names_db: str):
        global FOLD_CASE
        self.root = os.path.normpath(root)
        FOLD_CASE = self.fold_case = ignores_case(self.root)
        c = ro(library)
        self.files = {}
        for fid, md5, path, sha, size, first in c.execute(
                "SELECT file_id, audio_md5, path, sha256, size_bytes, first_seen FROM files"):
            self.files[fid] = dict(md5=md5, path=path, sha=sha, size=size, first=first)
        self.artists = {m: dict(name=n, sort=s, source=src)
                        for m, n, s, src in c.execute("SELECT mbid, name, sort_name, source FROM artists")}
        # [SPEC-PNM-115] step 2: a local row naming exactly one MusicBrainz artist is that artist.
        by_ns = collections.defaultdict(list)
        for m, a in self.artists.items():
            if not m.startswith("local:"):
                by_ns[(a["name"], a["sort"])].append(m)
        self.local_map, self.local_ambiguous = {}, []
        for m, a in self.artists.items():
            if m.startswith("local:"):
                hits = by_ns.get((a["name"], a["sort"]), [])
                if len(hits) == 1:
                    self.local_map[m] = hits[0]
                elif len(hits) > 1:
                    self.local_ambiguous.append(m)
        # Each passage's credits, by weight; a file's passages by kind.
        pw = collections.defaultdict(collections.Counter)
        kinds = {}
        for fid, pid, kind, am, w in c.execute(
                "SELECT p.file_id, p.passage_id, p.kind, ra.artist_mbid, pr.weight * ra.weight FROM passages p "
                "JOIN passage_recordings pr ON pr.passage_id = p.passage_id "
                "JOIN recording_artists ra ON ra.mbid = pr.mbid"):
            pw[(fid, pid)][self.local_map.get(am, am)] += w if w is not None else 1.0
            kinds[(fid, pid)] = kind
        libcount = collections.Counter()
        seen = collections.defaultdict(set)
        for (fid, _), ctr in pw.items():
            seen[fid].update(ctr)
        for arts in seen.values():
            for am in arts:
                libcount[am] += 1
        # A passage's artist: its highest-weighted credit, a tie to the artist on
        # more files `[SPEC-PNM-105]`.
        top = {k: min(ctr, key=lambda a: (-ctr[a], -libcount[a], a)) for k, ctr in pw.items()}
        by_file = collections.defaultdict(lambda: collections.defaultdict(list))
        for (fid, pid), a in top.items():
            by_file[fid][kinds[(fid, pid)]].append(a)
        # A file's artist: its one passage's, or -- a whole album or a mix in one
        # file -- the artist of at least 80% of its album passages. A DJ mix
        # credited track by track is no one artist's (2026-12-12, *Tranceport*:
        # Paul van Dyk on 2 of 12).
        self.primary, self.mixed_files = {}, set()
        for fid, kinds_of in by_file.items():
            arts = kinds_of.get("album") or [a for v in kinds_of.values() for a in v]
            if len(arts) == 1:
                self.primary[fid] = arts[0]
                continue
            a, n = collections.Counter(arts).most_common(1)[0]
            if n / len(arts) >= SHARE:
                self.primary[fid] = a
            else:
                self.mixed_files.add(fid)
        self.va = set()
        for md5, credit in c.execute("SELECT fr.audio_md5, r.artist_credit FROM file_releases fr "
                                     "JOIN releases r ON r.mbid = fr.release_mbid"):
            if (credit or "").strip().lower() == "various artists":
                self.va.add(md5)
        c.close()
        self.names = {}
        if os.path.exists(names_db):
            n = ro(names_db)
            if n.execute("SELECT 1 FROM sqlite_master WHERE name = 'artist_names'").fetchone():
                for r in n.execute("SELECT mbid, name, sort_name, disambiguation, area, folder FROM artist_names"):
                    self.names[r[0]] = dict(name=r[1], sort=r[2], dis=r[3], area=r[4], folder=r[5])
            n.close()
        # Each catalogued file under the root, at the path the disk lists.
        self.disk = {}
        for top in os.listdir(self.root):
            p = os.path.join(self.root, top)
            if os.path.isfile(p):
                self.disk[key(p)] = p        # loose in the music folder itself
                continue
            if top.startswith("_") or not os.path.isdir(p):
                continue
            for d, _, fs in os.walk(p):
                for f in fs:
                    full = os.path.join(d, f)
                    self.disk[key(full)] = full
        self.at = {}            # file_id -> path on disk
        self.missing = []
        # A file lying in the music folder itself is in no artist's folder.
        # The artist rule does not move it; given the hub's layout, the loose
        # pass puts it where the hub keeps the same audio [SPEC-PNM-125]
        # (2026-12-13: 86 on each node, sent so on 2026-11-24).
        self.loose_in_root = []              # file ids
        for fid, f in self.files.items():
            if not under(f["path"], self.root):
                continue
            real = self.disk.get(key(f["path"]))
            if real is None:
                if not in_system(f["path"], self.root):
                    self.missing.append(f["path"])
                continue
            if key(os.path.dirname(os.path.normpath(real))) == key(self.root):
                self.loose_in_root.append(fid)
            self.at[fid] = real
        self.by_path = {key(p): fid for fid, p in self.at.items()}

    def album_artist(self, fids: list[int]) -> tuple[str | None, str]:
        """`[SPEC-PNM-105]`: (artist, why) for the catalogued files of one album."""
        if not fids:
            return None, "uncatalogued"
        # A compilation is an album of several files; one track taken from a
        # soundtrack is its own artist's song (2026-12-12, Pharrell's *Happy*).
        if len(fids) > 1 and sum(1 for f in fids if self.files[f]["md5"] in self.va) * 2 > len(fids):
            return VA_MBID, "various"
        prim = [self.primary[f] for f in fids if f in self.primary]
        mixed = sum(1 for f in fids if f in self.mixed_files)
        if not prim:
            return None, "mixed" if mixed else "uncredited"
        top, n = collections.Counter(prim).most_common(1)[0]
        if n / (len(prim) + mixed) >= SHARE:
            return top, "credited"
        return None, "mixed"


# -------------------------------------------------------------- the plan --
class Unit:
    """One thing that moves as a whole: an album folder, a loose file with its
    sidecars, or anything else lying in an artist's folder."""

    def __init__(self, top: str, rel: list[str], kind: str):
        self.top, self.rel, self.kind = top, rel, kind     # rel: path parts below the top folder
        self.fids: list[int] = []
        self.artist: str | None = None
        self.why = ""
        self.target: str | None = None

    @property
    def name(self) -> str:
        return self.rel[-1]


def follow(path: str, ops: list[dict]) -> str:
    """Where `path` is once `ops` have run: moved with its folder, renamed, or
    -- dropped as a duplicate -- the copy kept in its place."""
    return trace(path, ops)[0]


def trace(path: str, ops: list[dict]) -> tuple[str, bool]:
    """`follow`, and whether the file itself was dropped on the way. A drop
    names the file where it is when it runs, after any rename of its folder:
    so it is matched along the way, never against the path before the run
    (smartboardpc, 2026-12-13: `Bjork` became `Björk`, then its copy was
    dropped, and a count by the first path found none)."""
    p, dropped = path, False
    for o in ops:
        if o["op"] in ("rename", "move") and under(p, o["src"]):
            p = o["dst"] + p[len(os.path.normpath(o["src"])):]
        elif o["op"] == "drop" and key(p) == key(o["path"]):
            p, dropped = o["same_as"], True
    return p, dropped


def kept_names(path: str = KEPT) -> set[str]:
    out = set()
    if os.path.exists(path):
        with open(path, encoding="utf-8") as fh:
            for line in fh:
                line = line.strip()
                if line and not line.startswith("#"):
                    out.add(pn.fold(line))
    return out


def folder_names(cat: Catalogue, artists: set[str], tops_files: dict) -> tuple[dict, list, list]:
    """Each album artist's folder name `[SPEC-PNM-110]` `[SPEC-PNM-115]`; also the
    artists with no name to file under, and the groups that were told apart."""
    base, unresolved = {}, []
    for a in artists:
        if a.startswith("local:"):
            base[a] = pn.clean(cat.artists.get(a, {}).get("name") or a)
            continue
        row = cat.names.get(a)
        if not row or not row["sort"]:
            unresolved.append(a)
            continue
        base[a] = pn.clean(row["sort"])
    groups = collections.defaultdict(list)
    for a, b in base.items():
        groups[pn.fold(b)].append(a)
    out, told = {}, []
    for g, members in groups.items():
        if len(members) == 1:
            out[members[0]] = base[members[0]]
            continue
        # [SPEC-PNM-115] step 3: who keeps the bare name.
        recorded = [a for a in members if (cat.names.get(a) or {}).get("folder")
                    and pn.fold(cat.names[a]["folder"]) == g]
        files = lambda a: sum(n for (t, art), n in tops_files.items() if art == a)            # noqa: E731
        there = lambda a: sum(n for (t, art), n in tops_files.items() if art == a and pn.fold(t) == g)  # noqa: E731
        first = lambda a: min((cat.files[f]["first"] for f, p in cat.primary.items() if p == a), default="~")  # noqa: E731
        holder = recorded[0] if recorded else min(members, key=lambda a: (-there(a), -files(a), first(a), a))
        for a in members:
            if a == holder:
                out[a] = base[a]
                continue
            rec = (cat.names.get(a) or {})
            if rec.get("folder"):
                out[a] = rec["folder"]
                continue
            tag = rec.get("dis") or rec.get("area") or a.replace("local:", "")[:8]
            out[a] = pn.clean(f"{base[a]} ({tag})")
        told.append({a: out[a] for a in members})
    return out, unresolved, told


def build(cat: Catalogue, kept: set[str], hub: dict | None = None) -> dict:
    """The whole plan, computed from the disk and the catalogue as they are."""
    root = cat.root
    tops = sorted(t for t in os.listdir(root) if os.path.isdir(os.path.join(root, t)))
    system = [t for t in tops if t.startswith("_")]
    held = [t for t in tops if pn.fold(t) in kept]
    work = [t for t in tops if t not in system and t not in held]

    def units_of(top: str, rel: list[str]) -> list[Unit]:
        here = os.path.join(root, top, *rel)
        entries = sorted(os.listdir(here))
        out, taken = [], set()
        for e in entries:
            if is_audio(e) and os.path.isfile(os.path.join(here, e)):
                u = Unit(top, rel + [e], "file")
                stem = os.path.splitext(e)[0]
                u.sidecars = [s for s in entries if s != e and not is_audio(s)
                              and os.path.isfile(os.path.join(here, s))
                              and (os.path.splitext(s)[0] == stem or s.startswith(e + "."))]
                taken.update(u.sidecars)
                out.append(u)
        for e in entries:
            if e in taken or (is_audio(e) and os.path.isfile(os.path.join(here, e))):
                continue
            u = Unit(top, rel + [e], "dir" if os.path.isdir(os.path.join(here, e)) else "rest")
            u.sidecars = []
            out.append(u)
        for u in out:
            p = os.path.join(root, top, *u.rel)
            if u.kind == "dir":
                u.fids = [fid for k, fid in cat.by_path.items() if k.startswith(key(p) + os.sep)]
            else:
                fid = cat.by_path.get(key(p))
                u.fids = [fid] if fid is not None else []
            u.artist, u.why = cat.album_artist(u.fids)
        return out

    units = {t: units_of(t, []) for t in work}
    album_artists = {u.artist for us in units.values() for u in us if u.artist}
    tops_files = collections.Counter()
    for t, us in units.items():
        for u in us:
            if u.artist:
                tops_files[(t, u.artist)] += len(u.fids)
    names, unresolved, told = folder_names(cat, album_artists | {VA_MBID}, tops_files)
    va_name = names.get(VA_MBID)
    refused = []

    # An artist's folder found inside another's -- or inside the artist's own --
    # is merged into the artist's own folder. It is named for the artist in any
    # words' order (`Donald Fagen` for `Fagen, Donald`, 2026-12-13), and holds
    # at least one album folder. A folder named for its artist holding only
    # tracks, or tracks in disc folders, is a self-titled album
    # (`Boston\Boston`), and moves whole. Loose files do not decide it: an
    # artist's folder here often holds whole albums as single files with their
    # CUE sheets (`Donald Fagen\TheNightfly.mp3`).
    disc = re.compile(r"(?i)^(cd|dis[ck])[\s_-]*\d+$")

    def holds_albums(t: str, rel: list[str]) -> bool:
        here = os.path.join(root, t, *rel)
        for e in os.listdir(here):
            sub = os.path.join(here, e)
            if os.path.isdir(sub) and not disc.match(e) and any(
                    is_audio(f) for _, _, fs in os.walk(sub) for f in fs):
                return True
        return False

    for t in work:
        out = []
        for u in units[t]:
            if (u.kind == "dir" and u.artist in names
                    and (pn.fold(u.name) == pn.fold(names[u.artist]) or same_words(u.name, names[u.artist]))
                    and holds_albums(t, u.rel)):
                for child in units_of(t, u.rel):
                    child.nested_in = u.rel
                    child.host_artist = u.artist      # what lies loose in it is that artist's
                    out.append(child)
                u.emptied = True
                out.append(u)
            else:
                out.append(u)
        units[t] = out

    own = {}
    for t in work:
        ctr = collections.Counter()
        for u in units[t]:
            # An artist's folder nested here is that artist's, never its host's.
            if u.artist in names and not getattr(u, "emptied", False) and not getattr(u, "nested_in", None):
                ctr[names[u.artist]] += len(u.fids)
        if not ctr:
            # No album here is any one artist's. A folder whose name is an
            # artist's folder name in other words' order (`Roger Waters`,
            # `Waters, Roger`) is that artist's; anything less is not guessed.
            same = {n for n in names.values() if same_words(n, t)}
            own[t] = same.pop() if len(same) == 1 else None
            continue
        # A folder already named for an artist whose albums it holds stays that
        # artist's, however many guests' albums lie beside them (2026-12-12:
        # `Doors, The`, outweighed by Jim Morrison's *An American Prayer*).
        named = [n for n in ctr if pn.fold(n) == pn.fold(t)]
        if named:
            own[t] = named[0]
            continue
        best, n = ctr.most_common(1)[0]
        own[t] = best if n / sum(ctr.values()) >= OWN_SHARE else va_name
    for t in work:
        for u in units[t]:
            if getattr(u, "emptied", False):
                u.target = None
                continue
            if u.artist in names:
                u.target = names[u.artist]
            elif getattr(u, "host_artist", None) in names:
                u.target = names[u.host_artist]
            else:
                u.target = own[t]       # travels with its folder [SPEC-PNM-105] rule 3
            if u.target and (pn.fold(u.target) in kept or u.target.startswith("_")):
                refused.append(f"{os.path.join(t, *u.rel)}: its artist's folder {u.target} is kept or a system folder")
                u.target = None

    # ---- base folders: one existing folder per target is renamed, the rest move in
    by_fold = {pn.fold(t): t for t in tops}
    targets = sorted({u.target for us in units.values() for u in us if u.target})
    ops, final, base_of = [], {t: t for t in work}, {}
    for n in targets:
        sources = [t for t in work if own[t] == n]
        # The folder spelled exactly so is the base; else one equal under the
        # fold, renamed to the exact spelling. On a disk that minds case both
        # may exist (lempi02w: `Alice In Chains`, `Alice in Chains`), and the
        # other is then a source like any other.
        existing = n if n in tops else by_fold.get(pn.fold(n))
        if existing is not None:
            if existing in held or existing in system:
                refused.append(f"{n}: a kept or system folder already holds that name")
                continue
            if existing in work and own[existing] not in (None, n):
                refused.append(f"{n}: the folder {existing} holds that name and is itself to become {own[existing]}")
                continue
            base = existing
        elif sources:
            base = max(sources, key=lambda t: (sum(len(u.fids) for u in units[t]), t))
        else:
            base = None
        if base is not None and base != n:
            ops.append(dict(op="rename", src=os.path.join(root, base), dst=os.path.join(root, n)))
            final[base] = n
        if base is None:
            ops.append(dict(op="mkdir", dst=os.path.join(root, n)))
        base_of[n] = base

    # ---- every unit not already in its target's folder moves there
    # What each target folder will hold, by folded name: the entry's path on
    # disk now, and its name there.
    contents = {}
    for n, base in base_of.items():
        contents[pn.fold(n)] = ({pn.fold(e): (os.path.join(root, base, e), e)
                                 for e in os.listdir(os.path.join(root, base))} if base else {})
    moves, rmdirs = [], []
    for t in work:
        for u in units[t]:
            if getattr(u, "emptied", False):
                continue
            if u.target is None or same_folder(u.target, final[t]) and not getattr(u, "nested_in", None):
                continue
            src_dir = os.path.join(root, final[t], *u.rel[:-1])       # where it is when it moves
            now_dir = os.path.join(root, t, *u.rel[:-1])              # where it is now
            names_here = [u.name] + list(getattr(u, "sidecars", []))
            for nm in names_here:
                into = contents.setdefault(pn.fold(u.target), {})
                src, src_now = os.path.join(src_dir, nm), os.path.join(now_dir, nm)
                there = into.get(pn.fold(nm))
                if there is None:
                    into[pn.fold(nm)] = (src_now, nm)
                    moves.append(dict(op="move", src=src, dst=os.path.join(root, u.target, nm),
                                      why=u.why, artist=u.artist))
                    continue
                # [SPEC-PNM-070]: the same name in both. Folders are not merged
                # here: a person decides. Files are compared by their bytes.
                there_now, there_name = there
                if not (os.path.isfile(src_now) and os.path.isfile(there_now)):
                    refused.append(f"{os.path.join(t, *u.rel[:-1], nm)}: {u.target} already holds {there_name}")
                    continue
                sha_src, sha_there = sha256(src_now), sha256(there_now)
                src_cat, there_cat = key(src_now) in cat.by_path, key(there_now) in cat.by_path
                if sha_src == sha_there and not (src_cat and there_cat):
                    # The same bytes: the one already there is kept, the
                    # incoming copy removed, and a row naming it follows to the
                    # one kept. Re-hashed when the operation runs.
                    moves.append(dict(op="drop", path=src, same_as=os.path.join(root, u.target, there_name),
                                      sha=sha_src, catalogued=src_cat))
                    continue
                if sha_src == sha_there:
                    refused.append(f"{os.path.join(t, *u.rel[:-1], nm)}: the same bytes as {u.target}/{there_name}, "
                                   "and both catalogued")
                    continue
                # Other bytes under one name: both kept, the incoming renamed.
                stem, ext = os.path.splitext(nm)
                if nm.startswith("."):          # `.DS_Store`, `._.DS_Store`: the whole name
                    stem, ext = nm, ""
                k = 2
                while pn.fold(f"{stem} ({k}){ext}") in into:
                    k += 1
                new = f"{stem} ({k}){ext}"
                into[pn.fold(new)] = (src_now, new)
                moves.append(dict(op="move", src=src, dst=os.path.join(root, u.target, new),
                                  why=f"{u.why}; renamed, {nm} being taken", artist=u.artist))
        if final[t] == t and own[t] is not None and own[t] != t and all(
                u.target is not None and not same_folder(u.target, t) or getattr(u, "emptied", False)
                for u in units[t]):
            rmdirs.append(dict(op="rmdir", path=os.path.join(root, t)))
        for u in units[t]:
            if getattr(u, "emptied", False):
                rmdirs.insert(0, dict(op="rmdir", path=os.path.join(root, final[t], *u.rel)))
    ops += moves + rmdirs

    # ---- [SPEC-PNM-125] a catalogued file loose in the music folder goes where
    # the hub keeps the same audio. Only once the artist plan has nothing left
    # to do here, so that the folders it lands in are the ones on disk now.
    loose_placed, loose_left = [], []
    if cat.loose_in_root:
        if hub is None:
            loose_left = [(cat.at[f], "no hub layout given (--hub-layout)") for f in cat.loose_in_root]
        elif ops:
            loose_left = [(cat.at[f], "after this run: plan again to place it") for f in cat.loose_in_root]
        else:
            made: set[str] = set()
            placed_in: dict[str, set] = collections.defaultdict(set)
            for fid in sorted(cat.loose_in_root):
                src = cat.at[fid]
                name = os.path.basename(src)
                h = hub.get(cat.files[fid]["md5"])
                parts = h.split("/")[:-1] if h and not h.startswith("OUTSIDE:") else []
                if not parts:
                    loose_left.append((src, "the hub keeps it in no folder" if h else "the hub has no such audio"))
                    continue
                if parts[0].startswith("_") or pn.fold(parts[0]) in kept:
                    loose_left.append((src, f"the hub keeps it in {parts[0]}, a kept or system folder"))
                    continue
                here, why = root, None
                for part in parts:
                    nxt = os.path.join(here, part)
                    if key(nxt) in made or (exists_as(nxt) and os.path.isdir(nxt)):
                        here = nxt
                        continue
                    there = pn.listed(here, part) if os.path.isdir(here) else None
                    if there is not None:
                        if FOLD_CASE and os.path.isdir(os.path.join(here, there)):
                            here = os.path.join(here, there)     # the same folder, as the disk spells it
                            continue
                        why = f"{os.path.join(os.path.relpath(here, root), there)} is there: a second spelling"
                        break
                    ops.append(dict(op="mkdir", dst=nxt))
                    made.add(key(nxt))
                    here = nxt
                if why:
                    loose_left.append((src, why))
                    continue
                taken = placed_in[key(here)]
                if pn.fold(name) in taken or (os.path.isdir(here) and pn.listed(here, name) is not None):
                    loose_left.append((src, f"{os.path.relpath(here, root)} already holds {name}"))
                    continue
                taken.add(pn.fold(name))
                ops.append(dict(op="move", src=src, dst=os.path.join(here, name),
                                why="loose in the music folder; where the hub keeps it"))
                loose_placed.append(src)

    # ---- every catalogued file's new path, by following the operations
    rows, respelled = [], []
    for fid, real in sorted(cat.at.items()):
        new = follow(real, ops)
        stored = cat.files[fid]["path"]
        if new != stored:
            rows.append(dict(file_id=fid, md5=cat.files[fid]["md5"], old=stored, new=new,
                             moved=key(new) != key(stored)))
    for r in rows:
        if not r["moved"]:
            respelled.append(r["old"])

    report = dict(
        root=root, tops=len(tops), worked=len(work), system=system, kept=held, fold_case=cat.fold_case,
        renamed={b: n for n, b in base_of.items() if b and b != n},
        created=[o["dst"] for o in ops if o["op"] == "mkdir"],
        unit_moves=sum(1 for o in moves if o["op"] == "move"),
        dropped=[dict(path=o["path"], same_as=o["same_as"]) for o in moves if o["op"] == "drop"],
        renamed_incoming=[o["dst"] for o in moves if o["op"] == "move" and "renamed," in o.get("why", "")],
        rmdirs=len(rmdirs),
        files_moved=sum(1 for r in rows if r["moved"]), respelled=len(respelled),
        stays={t: [os.path.join(*u.rel) + f"  ({u.why})" for u in units[t]
                   if u.target is None and not getattr(u, "emptied", False) and u.kind != "rest"]
               for t in work},
        uncatalogued=[os.path.join(t, *u.rel) for t in work for u in units[t]
                      if u.kind == "file" and not u.fids],
        unresolved=sorted(unresolved), told_apart=told,
        local_ambiguous=cat.local_ambiguous, missing=cat.missing, refused=refused,
        loose_in_root=sorted(cat.at[f] for f in cat.loose_in_root),
        loose_placed=loose_placed, loose_left=loose_left,
        folder_of={a: n for a, n in names.items()},
        own={t: own[t] for t in work},
    )
    report["stays"] = {t: v for t, v in report["stays"].items() if v}
    return dict(ops=ops, rows=rows, report=report)


def show(plan: dict, verbose: bool = False) -> None:
    r = plan["report"]
    say(f"music folder: {r['root']} -- names compared {'ignoring' if r.get('fold_case') else 'minding'} case, "
        "as its file system does")
    say(f"top-level folders {r['tops']}: {r['worked']} considered, "
        f"{len(r['system'])} system ({', '.join(r['system']) or '-'}), kept {', '.join(r['kept']) or '-'}")
    say(f"folders renamed whole: {len(r['renamed'])}   created: {len(r['created'])}   "
        f"entries moved: {r['unit_moves']}   folders removed when empty: {r['rmdirs']}")
    say(f"catalogued files moved: {r['files_moved']}   paths respelled only: {r['respelled']}")
    say(f"operations: {len(plan['ops'])}   catalogue rows rewritten: {len(plan['rows'])}")
    for d in r.get("dropped", []):
        say(f"duplicate dropped, the same bytes kept at {os.path.relpath(d['same_as'], r['root'])}: "
            f"{os.path.relpath(d['path'], r['root'])}")
    for d in r.get("renamed_incoming", []):
        say(f"kept beside a file of the same name and other bytes, as {os.path.relpath(d, r['root'])}")
    if r["missing"]:
        say(f"REFUSED: {len(r['missing'])} catalogued file(s) are not on disk, e.g. {r['missing'][0]}")
    if r["refused"]:
        say(f"REFUSED: {len(r['refused'])} conflict(s):")
        for x in r["refused"][:40]:
            say("   ", x)
    if r["unresolved"]:
        say(f"artists with no sort name read: {len(r['unresolved'])} -- run `names` first; their albums stay")
    for g in r["told_apart"]:
        say("told apart: " + " | ".join(f"{v} [{k}]" for k, v in g.items()))
    if r["local_ambiguous"]:
        say(f"local artist rows matching more than one MusicBrainz artist: {r['local_ambiguous']}")
    if r.get("loose_placed"):
        say(f"catalogued files loose in the music folder, placed where the hub keeps them: {len(r['loose_placed'])}")
    if r.get("loose_left"):
        reasons = collections.Counter(why for _, why in r["loose_left"])
        say(f"catalogued files loose in the music folder itself, in no artist's folder, left where they are: "
            f"{len(r['loose_left'])}, e.g. {os.path.basename(r['loose_left'][0][0])} -- "
            + "; ".join(f"{n} {why}" for why, n in reasons.most_common()))
    if r["uncatalogued"]:
        say(f"uncatalogued audio, moving only with its folder: {len(r['uncatalogued'])}")
    if verbose:
        say("")
        for b, n in sorted(r["renamed"].items()):
            say(f"  rename  {b}  ->  {n}")
        for d in r["created"]:
            say(f"  create  {os.path.basename(d)}")
        for o in plan["ops"]:
            if o["op"] == "move":
                say(f"  move    {os.path.relpath(o['src'], r['root'])}  ->  {os.path.relpath(o['dst'], r['root'])}")
        for t, v in sorted(r["stays"].items()):
            for x in v:
                say(f"  stays   {os.path.join(t, x)}")


def blocked(plan: dict) -> bool:
    r = plan["report"]
    return bool(r["missing"] or r["refused"])


# ---------------------------------------------- for writers of new music --
# The writers find the artists' recorded folders by `LEMPI_ARTIST_NAMES`, which
# the console sets beside the pair it serves. Unset -- a test, a bare command
# line -- they read none, and a release's own sort name, or a tag's words, is
# all they have: never another machine's or a stale copy's decisions.
def _names_rows(names_db: str | None) -> dict:
    rows = {}
    names_db = names_db or os.environ.get("LEMPI_ARTIST_NAMES")
    if names_db and os.path.exists(names_db):
        c = ro(names_db)
        if c.execute("SELECT 1 FROM sqlite_master WHERE name = 'artist_names'").fetchone():
            for m, n, s, d, a, f in c.execute(
                    "SELECT mbid, name, sort_name, disambiguation, area, folder FROM artist_names"):
                rows[m] = dict(name=n, sort=s, dis=d, area=a, folder=f)
        c.close()
    return rows


def folder_for_artist(mbid: str, sort_name: str | None, name: str | None = None,
                      disambiguation: str | None = None, names_db: str | None = None) -> str:
    """`[SPEC-PNM-020]`: the folder an album by `mbid` is filed under, for a
    writer that knows its artist -- the CD import, from the release. The
    folder recorded for the artist stands `[SPEC-PNM-115]`; otherwise its sort
    name, told apart from another artist's recorded folder of that name."""
    if mbid == VA_MBID:
        return "Various Artists"
    rows = _names_rows(names_db)
    rec = rows.get(mbid) or {}
    if rec.get("folder"):
        return rec["folder"]
    base = pn.clean(sort_name or rec.get("sort") or name or "Unknown artist")
    taken = any(r.get("folder") and pn.fold(r["folder"]) == pn.fold(base) for m, r in rows.items() if m != mbid)
    if taken:
        base = pn.clean(f"{base} ({disambiguation or rec.get('dis') or rec.get('area') or mbid[:8]})")
    return base


def folder_for_release(release: dict, names_db: str | None = None) -> str | None:
    """The artist folder for a MusicBrainz release, from its first credited
    artist; `None` when the release names none."""
    credit = release.get("artist-credit") or []
    artist = (credit[0] or {}).get("artist") if credit else None
    if not artist or not artist.get("id"):
        return None
    return folder_for_artist(artist["id"], artist.get("sort-name"), artist.get("name"),
                             artist.get("disambiguation"), names_db)


def folder_for_name(name: str, names_db: str | None = None) -> str:
    """The artist folder for a writer that knows only an artist's name, from
    a file's tags -- induction. When exactly one artist has that name: its
    recorded folder, or its sort name. Otherwise the name itself, cleaned:
    two artists of one name are not guessed between."""
    rows = _names_rows(names_db)
    same = [r for r in rows.values() if r.get("name") and pn.fold(r["name"]) == pn.fold(name)]
    if len(same) != 1:      # nobody, or two artists of that name: a tag does not say which
        return pn.clean(name)
    r = same[0]
    return r["folder"] or (pn.clean(r["sort"]) if r.get("sort") else pn.clean(name))


# ---------------------------------------------------------- running it --
class Journal:
    def __init__(self, path: str):
        self.path = path
        self.done = set()
        if os.path.exists(path):
            with open(path, encoding="utf-8") as fh:
                for line in fh:
                    e = json.loads(line)
                    if e.get("state") == "done":
                        self.done.add(e["i"])

    def write(self, **e) -> None:
        e["at"] = now()
        with open(self.path, "a", encoding="utf-8", newline="\n") as fh:
            fh.write(json.dumps(e) + "\n")
            fh.flush()
            os.fsync(fh.fileno())
        if e.get("state") == "done":
            self.done.add(e["i"])


def exists_as(path: str) -> bool:
    """Whether `path` exists spelled exactly so, not merely equal under the fold."""
    parent, name = os.path.split(os.path.normpath(path))
    try:
        return name in os.listdir(parent)
    except FileNotFoundError:
        return False


def apply_op(o: dict) -> None:
    kind = o["op"]
    if kind == "mkdir":
        os.mkdir(o["dst"])
    elif kind == "rmdir":
        os.rmdir(o["path"])                      # refuses a folder that is not empty
    elif kind == "drop":
        # Both hashed again now: a copy is removed only while it is, byte for
        # byte, the one kept beside it.
        if sha256(o["path"]) != o["sha"] or sha256(o["same_as"]) != o["sha"]:
            raise SystemExit(f"{o['path']} and {o['same_as']} are no longer the same bytes: stopped, nothing removed")
        os.remove(o["path"])
    else:
        src, dst = o["src"], o["dst"]
        if pn.fold(os.path.normpath(src)) == pn.fold(os.path.normpath(dst)):
            tmp = dst + ".lempi-rename"           # a change of case alone, in two steps
            if os.path.lexists(tmp):
                raise FileExistsError(tmp)
            os.rename(src, tmp)
            os.rename(tmp, dst)
        else:
            if os.path.lexists(dst):
                raise FileExistsError(f"{dst} exists; nothing is overwritten")
            os.rename(src, dst)


def op_done(o: dict) -> bool | None:
    """True when `o`'s effect is on disk, False when its start is, None when neither."""
    kind = o["op"]
    if kind == "mkdir":
        return True if os.path.isdir(o["dst"]) else False
    if kind == "rmdir":
        return True if not os.path.lexists(o["path"]) else False
    if kind == "drop":
        if not os.path.isfile(o["same_as"]):
            return None                          # the copy to keep is gone: a person looks
        return False if os.path.lexists(o["path"]) else True
    src, dst = o["src"], o["dst"]
    if pn.fold(os.path.normpath(src)) == pn.fold(os.path.normpath(dst)):
        if os.path.lexists(dst + ".lempi-rename"):
            os.rename(dst + ".lempi-rename", dst)
            return True
        return True if exists_as(dst) else (False if exists_as(src) else None)
    if os.path.lexists(dst) and not os.path.lexists(src):
        return True
    if os.path.lexists(src) and not os.path.lexists(dst):
        return False
    return None


def run_ops(plan: dict, journal: Journal) -> None:
    fail_after = int(os.environ.get("LEMPI_AF_FAIL_AFTER", "-1"))     # tests only
    for i, o in enumerate(plan["ops"]):
        if i in journal.done:
            continue
        state = op_done(o)
        if state is None:
            raise SystemExit(f"operation {i} ({o}) is neither done nor undone on disk: stopped for a person")
        if state is False:
            if fail_after == len(journal.done):
                raise SystemExit(f"LEMPI_AF_FAIL_AFTER={fail_after}: stopped before operation {i}, as asked")
            journal.write(i=i, state="start", op=o)
            apply_op(o)
        journal.write(i=i, state="done")


def finish(plan: dict, folder: str, library: str, listener: str | None, names_db: str) -> int:
    """After the operations: check the disk, rewrite the catalogue, verify."""
    root = plan["report"]["root"]
    rows = plan["rows"]
    bad = []
    for r in rows:
        try:
            if pn.read_back(r["new"], root) != os.path.normpath(r["new"]):
                bad.append(f"{r['new']}: the disk spells it {pn.read_back(r['new'], root)}")
        except FileNotFoundError as e:
            bad.append(str(e))
    if bad:
        for b in bad[:20]:
            say("NOT ON DISK AS PLANNED:", b)
        raise SystemExit(f"{len(bad)} file(s) not where the plan put them; the catalogue was not touched")
    c = sqlite3.connect(library, timeout=60)
    c.execute("PRAGMA busy_timeout = 60000")
    try:
        c.execute("BEGIN IMMEDIATE")
        n = already = 0
        for r in rows:
            k = c.execute("UPDATE files SET path = ? WHERE file_id = ? AND audio_md5 = ? AND path = ?",
                          (r["new"], r["file_id"], r["md5"], r["old"])).rowcount
            if k == 0 and c.execute("SELECT 1 FROM files WHERE file_id = ? AND path = ?",
                                    (r["file_id"], r["new"])).fetchone():
                already += 1
            n += k
        if n + already != len(rows):
            raise SystemExit(f"refused: {n} row(s) would change and {already} already had, not {len(rows)}; "
                             "the catalogue was not touched")
        c.execute("COMMIT")
    except BaseException:
        if c.in_transaction:
            c.execute("ROLLBACK")
        raise
    ok = c.execute("PRAGMA quick_check").fetchone()[0]
    c.close()
    say(f"catalogue: {n} path(s) rewritten, {already} already so; quick_check {ok}")
    if listener and os.path.exists(listener):
        lc = sqlite3.connect(listener, timeout=60)
        lc.execute("PRAGMA busy_timeout = 60000")
        has = lc.execute("SELECT 1 FROM sqlite_master WHERE name = 'file_checks'").fetchone()
        m = 0
        if has:
            with lc:
                for r in rows:
                    m += lc.execute("UPDATE file_checks SET path = ? WHERE audio_md5 = ?", (r["new"], r["md5"])).rowcount
        lc.close()
        say(f"listener: {m} file_checks path(s) rewritten" if has else "listener: no file_checks table")
    nc = sqlite3.connect(names_db)
    nc.execute(NAMES_DDL)
    with nc:
        for a, f in plan["report"]["folder_of"].items():
            nc.execute("UPDATE artist_names SET folder = ? WHERE mbid = ?", (f, a))
    nc.close()
    return verify(plan, folder, library)


def verify(plan: dict, folder: str, library: str) -> int:
    root = plan["report"]["root"]
    before = json.load(open(os.path.join(folder, "inventory-before.json"), encoding="utf-8"))
    after = inventory(root)
    with open(os.path.join(folder, "inventory-after.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(after, fh, indent=0, sort_keys=True)
    # Every file before, followed through the plan, must be where the plan put
    # it, at its size -- and nothing else there. A duplicate dropped is the
    # only file expected to go.
    expected, dropped = {}, 0
    for rel, size in before.items():
        p, was_dropped = trace(os.path.join(root, rel), plan["ops"])
        if was_dropped:
            dropped += 1
            continue
        expected[os.path.relpath(p, root)] = size
    same_set = expected == after
    if not same_set:
        for p in sorted(set(expected) ^ set(after))[:10]:
            say("  NOT AS PLANNED:", p, "(expected)" if p in expected else "(found)")
    say(f"files under the music folder: {len(before)} before, {len(after)} after, {dropped} duplicate(s) dropped; "
        f"{sum(before.values())} bytes before, {sum(after.values())} after; "
        f"every file {'where the plan put it, at its size' if same_set else 'NOT where the plan put it'}")
    with open(os.path.join(folder, "hashes-before.json"), encoding="utf-8") as fh:
        hashes = json.load(fh)
    c = ro(library)
    mism = stale = 0
    for r in plan["rows"]:
        if not r["moved"]:
            continue
        if sha256(r["new"]) != hashes[str(r["file_id"])]:
            mism += 1
            say("BYTES CHANGED BY THE RUN:", r["new"])
        sha, = c.execute("SELECT sha256 FROM files WHERE file_id = ?", (r["file_id"],)).fetchone()
        if sha and sha != hashes[str(r["file_id"])]:
            stale += 1
            say("catalogue sha256 differs, as it did before the run:", r["new"])
    unseen = [p for (p,) in c.execute("SELECT path FROM files") if under(p, root)
              and not in_system(p, root) and not os.path.isfile(p)]
    c.close()
    say(f"moved files hashed before and after the run: {len(hashes)}, changed {mism}; "
        f"catalogue hashes already differing before the run: {stale}; "
        f"catalogued paths not on disk: {len(unseen)}")
    good = same_set and len(before) - dropped == len(after) and mism == 0 and not unseen
    say("VERIFIED" if good else "NOT VERIFIED -- see above; `undo` puts everything back")
    return 0 if good else 1


def console_busy(console_db: str) -> int:
    if not os.path.exists(console_db):
        return 0
    c = ro(console_db)
    n = c.execute("SELECT count(*) FROM jobs WHERE state IN ('running','queued')").fetchone()[0]
    c.close()
    return n


def backup(src: str, dst: str) -> None:
    """The backup API, integrity-checked: the hub's routine where it can be
    loaded, else the node's own `star_patch.backup` [SPEC-STAR-075]. An
    appliance lacks `cryptography`, which `star_sync` needs for its signed
    transport (lempi02w, 2026-12-13); it is not installed for this."""
    try:
        import star_sync  # noqa: E402  -- [SPEC-STAR-106]
    except ImportError as e:
        import star_patch  # noqa: E402
        say(f"  ({os.path.basename(src)}: star_sync cannot load here ({e}); the node's backup, star_patch.backup)")
        if star_patch.backup(src, dst) != 0:
            raise SystemExit(f"the copy of {src} fails integrity_check: nothing was moved")
        return
    star_sync.local_backup(src, dst)


def commit(a) -> int:
    busy = console_busy(a.console)
    if busy:
        raise SystemExit(f"refused: the console has {busy} job(s) running or queued; nothing was moved")
    cat = Catalogue(a.library, a.root, a.names)
    plan = build(cat, kept_names(a.kept), hub_layout(a.hub_layout))
    show(plan)
    if blocked(plan):
        raise SystemExit("refused: the plan has conflicts or missing files; nothing was moved")
    if len(plan["ops"]) != a.expect_ops or len(plan["rows"]) != a.expect_rows:
        raise SystemExit(f"refused: the plan is {len(plan['ops'])} operations and {len(plan['rows'])} rows, "
                         f"not the {a.expect_ops} and {a.expect_rows} expected; nothing was moved")
    stamp = dt.datetime.now(dt.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    # Never into another run's folder: two runs within one second -- a loose
    # pass straight after an artist run -- take `-2`, `-3`.
    folder = os.path.join(a.backups, f"pre-artist-folders-{stamp}")
    n = 1
    while os.path.exists(folder):
        n += 1
        folder = os.path.join(a.backups, f"pre-artist-folders-{stamp}-{n}")
    os.makedirs(folder)
    say(f"backing up the catalogue and the listener to {folder} ...")
    backup(a.library, os.path.join(folder, "library.db"))
    if a.listener and os.path.exists(a.listener):
        backup(a.listener, os.path.join(folder, "listener.db"))
    with open(os.path.join(folder, "inventory-before.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(inventory(a.root), fh, indent=0, sort_keys=True)
    moving = [r for r in plan["rows"] if r["moved"]]
    say(f"hashing the {len(moving)} file(s) to be moved, before anything moves ...")
    with open(os.path.join(folder, "hashes-before.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump({str(r["file_id"]): sha256(cat.at[r["file_id"]]) for r in moving}, fh, indent=0)
    plan["paths"] = dict(library=os.path.abspath(a.library), listener=a.listener and os.path.abspath(a.listener),
                         names=os.path.abspath(a.names))
    with open(os.path.join(folder, "plan.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(plan, fh, indent=1)
    journal = Journal(os.path.join(folder, "journal.jsonl"))
    say(f"{len(plan['ops'])} operation(s) ...")
    run_ops(plan, journal)
    say("every operation done")
    return finish(plan, folder, a.library, a.listener, a.names)


def load(folder: str) -> tuple[dict, Journal]:
    global FOLD_CASE
    with open(os.path.join(folder, "plan.json"), encoding="utf-8") as fh:
        plan = json.load(fh)
    FOLD_CASE = plan["report"].get("fold_case", os.name == "nt")     # compare as the plan did
    return plan, Journal(os.path.join(folder, "journal.jsonl"))


def resume(a) -> int:
    plan, journal = load(a.folder)
    p = plan["paths"]
    say(f"resuming {a.folder}: {len(journal.done)} of {len(plan['ops'])} operation(s) journaled done")
    run_ops(plan, journal)
    return finish(plan, a.folder, p["library"], p["listener"], p["names"])


def undo(a) -> int:
    plan, journal = load(a.folder)
    p = plan["paths"]
    root = plan["report"]["root"]
    # The catalogue first, back to the old paths: a row is right again the moment its file is.
    c = sqlite3.connect(p["library"], timeout=60)
    with c:
        n = sum(c.execute("UPDATE files SET path = ? WHERE file_id = ? AND path = ?",
                          (r["old"], r["file_id"], r["new"])).rowcount for r in plan["rows"])
    c.close()
    if p["listener"] and os.path.exists(p["listener"]):
        lc = sqlite3.connect(p["listener"], timeout=60)
        if lc.execute("SELECT 1 FROM sqlite_master WHERE name = 'file_checks'").fetchone():
            with lc:
                for r in plan["rows"]:
                    lc.execute("UPDATE file_checks SET path = ? WHERE audio_md5 = ? AND path = ?",
                               (r["old"], r["md5"], r["new"]))
        lc.close()
    say(f"catalogue: {n} path(s) put back")
    undone = 0
    for i in sorted(journal.done | {e for e in range(len(plan["ops"])) if op_done(plan["ops"][e]) is True}, reverse=True):
        o = plan["ops"][i]
        if op_done(o) is not True:
            continue
        if o["op"] == "mkdir":
            os.rmdir(o["dst"])
        elif o["op"] == "rmdir":
            os.mkdir(o["path"])
        elif o["op"] == "drop":
            # The copy removed was, byte for byte, the one kept: made again from it.
            import shutil
            shutil.copy2(o["same_as"], o["path"])
            if sha256(o["path"]) != o["sha"]:
                raise SystemExit(f"the copy made again at {o['path']} is not the bytes removed: stopped")
        else:
            apply_op(dict(op=o["op"], src=o["dst"], dst=o["src"]))
        journal.write(i=i, state="undone")
        undone += 1
    say(f"disk: {undone} operation(s) reversed")
    before = json.load(open(os.path.join(a.folder, "inventory-before.json"), encoding="utf-8"))
    after = inventory(root)
    same = before == after
    say(f"the music folder {'matches' if same else 'does NOT match'} its inventory before the run, "
        f"path for path ({len(before)} and {len(after)} files)")
    return 0 if same else 1


# ------------------------------------------------------ the hub's layout --
def write_hub_map(a) -> int:
    """`[SPEC-PNM-125]`: on the hub, where each catalogued file lies under its
    music folder, by `audio_md5` -- the layout a node's loose files follow."""
    root = os.path.normpath(a.root)
    c = ro(a.library)
    out, outside = {}, 0
    for md5, path in c.execute("SELECT audio_md5, path FROM files"):
        p = os.path.normpath(path)
        if key(p).startswith(key(root) + os.sep):
            out[md5] = os.path.relpath(p, root).replace(os.sep, "/")
        else:
            outside += 1
    c.close()
    with open(a.out, "w", encoding="utf-8", newline="\n") as fh:
        json.dump({"root": root, "made": now(), "files": out}, fh, ensure_ascii=False)
    say(f"hub map: {len(out)} files under {root}, {outside} outside it; written to {a.out}")
    return 0


def hub_layout(path: str | None) -> dict | None:
    if not path:
        return None
    with open(path, encoding="utf-8") as fh:
        d = json.load(fh)
    say(f"hub layout: {len(d['files'])} files, mapped {d.get('made', '?')}")
    return d["files"]


# ----------------------------------------------------------- the names --
def read_names(a) -> int:
    """`[SPEC-PNM-110]`: each album artist's MusicBrainz record, paced `[SPEC082]`."""
    import mb_pace  # noqa: E402  -- the machine's one MusicBrainz pace and fetch [SPEC-MBP-010]
    import fetch_releases  # noqa: E402  -- BASE, the one address
    ws = fetch_releases.BASE.rsplit("/", 1)[0]
    cat = Catalogue(a.library, a.root, a.names)
    plan = build(cat, kept_names(a.kept))
    want = set(plan["report"]["unresolved"])
    if a.all:
        want |= {m for m in plan["report"]["folder_of"] if not m.startswith("local:")}
    want.add(VA_MBID)
    nc = sqlite3.connect(a.names)
    nc.execute(NAMES_DDL)
    have = {m for (m,) in nc.execute("SELECT mbid FROM artist_names")}
    todo = sorted(m for m in want if a.all or m not in have)
    say(f"{len(todo)} artist record(s) to read from MusicBrainz, about {len(todo) * 1.25 / 60:.0f} minute(s)")
    got = gone = failed = 0
    for i, m in enumerate(todo, 1):
        try:
            rec = mb_pace.get(f"{ws}/artist/{m}?fmt=json")
        except Exception as e:      # noqa: BLE001 -- busy after every retry: said, and left for the next run
            failed += 1
            say(f"  {m}: no answer ({type(e).__name__}: {e}); run `names` again to read it")
            continue
        if rec is None:
            gone += 1
            say(f"  {m}: not found at MusicBrainz (merged or removed); its albums stay")
            continue
        area = (rec.get("area") or {}).get("name")
        with nc:
            nc.execute("INSERT INTO artist_names (mbid, name, sort_name, disambiguation, area, read_at, source) "
                       "VALUES (?,?,?,?,?,?,'musicbrainz') ON CONFLICT(mbid) DO UPDATE SET name = excluded.name, "
                       "sort_name = excluded.sort_name, disambiguation = excluded.disambiguation, "
                       "area = excluded.area, read_at = excluded.read_at",
                       (m, rec.get("name"), rec.get("sort-name"), rec.get("disambiguation") or None, area, now()))
        got += 1
        if i % 50 == 0:
            say(f"  {i}/{len(todo)}")
    nc.close()
    say(f"read {got}, not found {gone}, unanswered {failed}")
    return 0 if failed == 0 and got + gone == len(todo) else 1


def main(argv=None) -> int:
    for s in (sys.stdout, sys.stderr):
        try:
            s.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, ValueError):
            pass
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    data = os.path.join(REPO, "data")
    for name in ("names", "plan", "commit"):
        p = sub.add_parser(name)
        p.add_argument("--root", required=True, help="the music folder")
        p.add_argument("--library", default=os.path.join(data, "library.db"))
        p.add_argument("--listener", default=os.path.join(data, "listener.db"))
        p.add_argument("--names", default=os.path.join(data, "artist_names.db"))
        p.add_argument("--kept", default=KEPT)
        p.add_argument("--console", default=os.path.join(data, "library.console.db"))
        p.add_argument("--backups", default=os.path.join(data, "backups"))
    sub.choices["names"].add_argument("--all", action="store_true", help="read every album artist again")
    sub.choices["plan"].add_argument("--verbose", action="store_true", help="every rename, move and stay")
    sub.choices["plan"].add_argument("--json", help="write the whole plan here")
    sub.choices["commit"].add_argument("--expect-ops", type=int, required=True)
    sub.choices["commit"].add_argument("--expect-rows", type=int, required=True)
    for name in ("plan", "commit"):
        sub.choices[name].add_argument("--hub-layout", help="the hub's map from `hub-map`: a catalogued file loose "
                                                            "in the music folder goes where the hub keeps it")
    sub.choices["names"].set_defaults(hub_layout=None)
    hm = sub.add_parser("hub-map", help="on the hub: where each catalogued file lies, by audio_md5")
    hm.add_argument("--root", required=True, help="the hub's music folder")
    hm.add_argument("--library", default=os.path.join(data, "library.db"))
    hm.add_argument("--out", required=True)
    for name in ("resume", "undo"):
        sub.add_parser(name).add_argument("folder")
    a = ap.parse_args(argv)
    if a.cmd == "names":
        return read_names(a)
    if a.cmd == "hub-map":
        return write_hub_map(a)
    if a.cmd == "plan":
        cat = Catalogue(a.library, a.root, a.names)
        plan = build(cat, kept_names(a.kept), hub_layout(a.hub_layout))
        show(plan, a.verbose)
        if a.json:
            with open(a.json, "w", encoding="utf-8", newline="\n") as fh:
                json.dump(plan, fh, indent=1)
        say(f"\nto run it: commit --expect-ops {len(plan['ops'])} --expect-rows {len(plan['rows'])}")
        return 1 if blocked(plan) else 0
    if a.cmd == "commit":
        return commit(a)
    if a.cmd == "resume":
        return resume(a)
    return undo(a)


if __name__ == "__main__":
    sys.exit(main())
