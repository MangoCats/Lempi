#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The routine star sync, and the hub's own backup [SPEC-STAR-085..087].

One command per stage, each working in a dated run folder under the plan's
`runs`, so a stage can be read, re-run or stopped between. Every node is a
member player, reached by signed requests [SPEC-STAR-100]; ssh only starts and
stops a player kept on demand [SPEC-STAR-101], and carries the hub's backup to
its mirror.

    python tools/star_sync.py PLAN snapshot [--nodes A,B]
                                                      a new run: the hub's pair here, and the shared
                                                      tables and catalogue summary of the nodes chosen
                                                      (all, if none are); a node not chosen is left
                                                      alone, untouched [SPEC-STAR-130]
    python tools/star_sync.py PLAN merge              the hub's pair and each node's copy, and the
                                                      items for a verdict [SPEC-STAR-110]
    python tools/star_sync.py PLAN items              each item, and where its verdict stands
    python tools/star_sync.py PLAN verdict ID V       one verdict: approved | chose:NODE
    python tools/star_sync.py PLAN approve-all        every item still without one takes its default
    python tools/star_sync.py PLAN integrity          the catalogue's links to nothing, and where each
                                                      stands [SPEC070]
    python tools/star_sync.py PLAN decide ID D        one: leave | remove | repair:NODE | repair-files:NODE;
                                                      `decide all leave|remove` every undecided one
    python tools/star_sync.py PLAN patch              every patch, each proven (merging again if a
                                                      verdict changed an outcome)
    python tools/star_sync.py PLAN rehearse [NODE..]  read-only, against the live files
    python tools/star_sync.py PLAN commit [NODE..]    for real: the hub, then the nodes; with names, only
                                                      those, and the hub (this machine) always takes part,
                                                      named or not [SPEC-STAR-134]
                                                      [--approve-all] [--console-pid N]
    python tools/star_sync.py PLAN backup             the hub's daily backup, and its mirror
    python tools/star_sync.py PLAN mirror             the mirror brought up to date, if it is reachable
    python tools/star_sync.py PLAN status             exits 1 when a backup has gone stale
    python tools/star_sync.py PLAN prune-runs [--keep N] [--commit]
                                                      the runs older than the newest N (the plan's
                                                      `keep_runs`) that nothing still needs; removed
                                                      only with --commit, and by every commit when the
                                                      plan sets `keep_runs` [SPEC-STAR-089]
    python tools/star_sync.py PLAN prune-snapshots [--commit]
                                                      the copies tools took before an edit, past the
                                                      plan's `keep_snapshot_days`; removed only with
                                                      --commit, and by every backup [SPEC-STAR-084]
    python tools/star_sync.py PLAN adopt NODE --library /path/on/node/library.db [--force] [--tmp DIR]
                                                      a node whose catalogue was seeded by hand: its own
                                                      catalogue, copied on it, becomes the copy last sent,
                                                      so the next sync can patch it [SPEC-STAR-946]

`merge`, `items`, `verdict`, `approve-all`, `integrity`, `decide`, `patch`,
`rehearse` and `commit` act on the newest run unless `--run DIR` names one. Nothing is committed until a
person has read the run's SUMMARY.md and the merge's report.md, every item has
a verdict, the patches are proven and each node has been rehearsed clean
[SPEC-STAR-070, SPEC-STAR-116].

The plan is the fleet's real roster, so it lives untracked in `fleet/`;
`fleet-example/star-plan.json` shows its shape. The run's state -- what was
last sent to each node -- is `<runs>/state.json`.
"""
from __future__ import annotations

import contextlib
import datetime as dt
import gc
import hashlib
import io
import json
import os
import posixpath
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)
import fleet_ssh  # noqa: E402  -- every ssh/scp command line [SPEC-SEC-125]
import lempi_db  # noqa: E402  -- the one place an address is written
import star_distribute as sd  # noqa: E402  -- ssh, for a player's start and stop and the mirror
import star_merge as sm  # noqa: E402
import star_patch as sp  # noqa: E402
import mesh as meshmod  # noqa: E402  -- the signed transport, and phones by upload [REQ-AND-330]
import bundle_ledger  # noqa: E402  -- what a bundle send touched on a node [SPEC-STAR-945]
import retired  # noqa: E402  -- what the hub retired, and what each node did with it [SPEC-RTF-020]
import catalogue_integrity as ci  # noqa: E402  -- links to nothing [SPEC070]
import transfer_hold  # noqa: E402  -- a shared radio pauses for a transfer [PI3-AIM-170]
from tool_io import say  # noqa: E402
from tool_io import sha256_file as sha256  # noqa: E402


def at_root(p):
    return p if os.path.isabs(p) else os.path.join(ROOT, p)


def now():
    return dt.datetime.now(dt.timezone.utc)


def stamp(t=None):
    return (t or now()).strftime("%Y%m%dT%H%MZ")


def seal(path):
    os.chmod(path, 0o444)


def quiet_prints(db):
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        sp.fingerprint(db)
    return buf.getvalue()


def local_backup(src, dst):
    """The backup API, here: a consistent copy of a file something may be using.

    [SPEC-STAR-106]: the copy is in rollback-journal mode whatever the source
    is in. The hub's pair is WAL since 2026-11-12, and the backup API carries
    that mode into the copy's header. Every copy this takes is then read
    `immutable`, hashed as bytes, copied as a file or patched as a proof, by
    code written while the hub's copies were rollback-journal files; kept so,
    none of it meets a mode it was not written against. The same source state
    still gives the same bytes, which is what the daily store's names rest on."""
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    s = sp.open_current(src)
    d = sqlite3.connect(dst)
    s.backup(d)
    d.execute("PRAGMA journal_mode=DELETE").fetchone()
    ok = d.execute("PRAGMA integrity_check").fetchone()[0]
    d.close()
    s.close()
    if ok != "ok":
        raise SystemExit(f"the copy of {src} fails integrity_check: {ok}")


# ------------------------------------------------------------------ state --
def load_state(plan):
    p = os.path.join(at_root(plan["runs"]), "state.json")
    if not os.path.exists(p):
        raise SystemExit(f"{p} missing: it names what each node was last sent, and the "
                         "first routine sync needs it seeded from the last distribution")
    with open(p, encoding="utf-8") as fh:
        return json.load(fh)


def save_state(plan, state):
    p = os.path.join(at_root(plan["runs"]), "state.json")
    tmp = p + ".new"
    with open(tmp, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(state, fh, indent=1, sort_keys=True)
    os.replace(tmp, p)


RUN_NAME = re.compile(r"^\d{8}T\d{4}Z$")


def run_names(runs):
    """The runs under `runs`, oldest first: the folders named by a run's stamp. Others
    live there too -- `adopted/` [SPEC-STAR-946] -- and are never the newest run."""
    if not os.path.isdir(runs):
        return []
    return sorted(d for d in os.listdir(runs) if RUN_NAME.match(d) and os.path.isdir(os.path.join(runs, d)))


def newest_run(plan, given=None):
    if given:
        return at_root(given)
    runs = at_root(plan["runs"])
    found = run_names(runs)
    if not found:
        raise SystemExit(f"no run under {runs}: `snapshot` makes one")
    return os.path.join(runs, found[-1])


# ---------------------------------------------------------------- pruning --
# [SPEC-STAR-089]: a run holds every node's catalogue copy, 1.4 GB each, so a run
# is 6-13 GB; nothing removed them, and by 2026-10-31 51 runs held 392 GB of a
# full disk. The newest `keep_runs` are kept, and so is any older run a copy
# last sent still lies in: `sent_path` reads a missing one as *never sent*, and
# a node with none is sent no catalogue patch [SPEC-STAR-940] -- it would need
# adopting again. On that day three older runs were still named: lp3-wifi's
# catalogue, missed by every later patch, and teacherslounge and a phone, not
# synced since September.

def runs_named(runs, paths):
    """The runs these paths lie in. state.json writes them relative, with this PC's separators."""
    out = set()
    for p in paths:
        if not p:
            continue
        try:
            rel = os.path.relpath(os.path.normpath(at_root(p.replace("\\", "/"))), runs)
        except ValueError:                             # another drive: not in a run
            continue
        first = rel.split(os.sep)[0]
        if RUN_NAME.match(first):
            out.add(first)
    return out


def runs_to_prune(plan, keep, spare=()):
    """The runs older than the newest `keep`, less those still needed -- named by
    state.json, by a kept run's baselines, or in `spare`. ([...], {run: [why]})"""
    if keep < 1:
        raise SystemExit(f"keep_runs is {keep}: at least the newest run is kept, or nothing could be committed")
    runs = at_root(plan["runs"])
    found = run_names(runs)
    kept = found[-keep:]
    state = load_state(plan)
    why = {}
    hub = plan["hub"]["name"]
    for name, e in [(hub, state.get("hub"))] + sorted(state.get("nodes", {}).items()):
        for key in ("listener_sent", "library_sent"):
            for r in runs_named(runs, [(e or {}).get(key)]):
                why.setdefault(r, []).append(f"{name}'s {key[:-5]} last sent")
    for d in spare:
        why.setdefault(d, []).append("the run in hand")
    for d in sorted(set(kept) | set(spare)):
        for name, b in (read_json(os.path.join(runs, d, "baselines.json")) or {}).items():
            for r in runs_named(runs, [b.get("library"), b.get("library_sent")]) - {d}:
                why.setdefault(r, []).append(f"{name}'s baseline in {d}")
    older = found[:-keep]
    return [d for d in older if d not in why], {d: why[d] for d in older if d in why}


def tree_bytes(path):
    return sum(os.path.getsize(os.path.join(d, f)) for d, _s, fs in os.walk(path) for f in fs)


def prune_runs(plan, keep, spare=(), commit=True):
    """Remove the runs `runs_to_prune` names, saying what is kept and why."""
    runs = at_root(plan["runs"])
    gone, pinned = runs_to_prune(plan, keep, spare)
    say(f"  runs: the newest {keep} kept" + ("" if pinned else "; no older run is still needed"))
    for d, why in pinned.items():
        say(f"  runs: {d} kept, still needed -- {'; '.join(why)}")
    freed = 0
    for d in gone:
        n = tree_bytes(os.path.join(runs, d))
        if commit:
            rm(os.path.join(runs, d))
        freed += n
        say(f"  {'pruned' if commit else 'would prune'} {d} ({n / 1e9:.1f} GB)")
    say(f"RESULT runs: {len(gone)} {'pruned' if commit else 'to prune'}, {freed / 1e9:.1f} GB"
        + ("" if commit else " -- nothing removed: --commit removes them"))
    return 0


# [SPEC-STAR-084]: the copies a tool takes before an edit of its own --
# `pre-passage-ends-20261106/`, `before-wywh-swap-2026-11-01/` -- lie in the
# backups folder beside the daily store, and nothing removed one: on 2026-11-08,
# 15 of them held 17 GB. A snapshot is a folder there whose name ends in its
# date; `objects/` and `days/` are the daily store's, pruned by its own rule.
SNAPSHOT_DATE = re.compile(r"-(\d{4})-?(\d{2})-?(\d{2})(?:T\d{4,6}Z)?$")
SNAPSHOT_COPY = re.compile(r"\.db(?:-wal|-shm|-journal)?$")
SNAPSHOT_KEEP = "KEEP"
NOT_SNAPSHOTS = ("objects", "days")


def snapshots_to_prune(plan, today=None):
    """The snapshots past `keep_snapshot_days` that are not among the newest
    `keep_snapshots`, and every older one kept, with why. A snapshot holding
    anything but database copies is kept: `prime-time-original-20260927/` is
    a song's original file, which no daily backup also holds."""
    b = plan["backups"]
    days, newest = b.get("keep_snapshot_days"), b.get("keep_snapshots", 3)
    root = at_root(b["dir"])
    if days is None or not os.path.isdir(root):
        return [], {}
    cutoff = (today or now().date()) - dt.timedelta(days=days)
    # A sync's own `pre-sync-` copies have their rule already: the newest
    # `prune.keep` after each verified commit.
    theirs = (plan.get("prune") or {}).get("prefix")
    dated, kept = [], {}
    for d in sorted(os.listdir(root)):
        if d in NOT_SNAPSHOTS or not os.path.isdir(os.path.join(root, d)):
            continue
        if theirs and d.startswith(theirs):
            continue
        m = SNAPSHOT_DATE.search(d)
        if not m:
            kept[d] = "its name ends in no date"
            continue
        try:
            dated.append((dt.date(*map(int, m.groups())), d))
        except ValueError:
            kept[d] = "the date its name ends in is no date"
    # The newest few are counted among the copies of the pair alone, so a
    # snapshot kept for another reason never takes the place of one.
    plain = []
    for when, d in sorted(dated):
        p = os.path.join(root, d)
        files = [os.path.relpath(os.path.join(w, f), p) for w, _s, fs in os.walk(p) for f in fs]
        other = [f for f in files if not SNAPSHOT_COPY.search(f)]
        if when >= cutoff:
            pass
        elif SNAPSHOT_KEEP in files:
            kept[d] = f"a {SNAPSHOT_KEEP} file in it says so"
            continue
        elif other:
            kept[d] = f"it holds more than database copies: {other[0]}" + (f" and {len(other) - 1} more" if len(other) > 1 else "")
            continue
        plain.append((when, d))
    young = {d for _w, d in plain[-newest:]} if newest > 0 else set()
    gone = []
    for when, d in plain:
        if when >= cutoff:
            continue
        if d in young:
            kept[d] = f"one of the newest {newest}"
        else:
            gone.append(d)
    return gone, kept


def prune_snapshots(plan, commit=True, today=None):
    """Remove the snapshots `snapshots_to_prune` names, saying what is kept and why."""
    b = plan["backups"]
    if b.get("keep_snapshot_days") is None:
        say("  snapshots: no `keep_snapshot_days` in the plan, so none is pruned")
        return 0
    root = at_root(b["dir"])
    gone, kept = snapshots_to_prune(plan, today)
    say(f"  snapshots: those of the last {b['keep_snapshot_days']} days kept, and the newest {b.get('keep_snapshots', 3)}")
    for d, why in kept.items():
        say(f"  snapshots: {d} kept -- {why}")
    freed = 0
    for d in gone:
        n = tree_bytes(os.path.join(root, d))
        if commit:
            rm(os.path.join(root, d))
        freed += n
        say(f"  {'pruned' if commit else 'would prune'} {d} ({n / 1e9:.1f} GB)")
    say(f"RESULT snapshots: {len(gone)} {'pruned' if commit else 'to prune'}, {freed / 1e9:.1f} GB"
        + ("" if commit or not gone else " -- nothing removed: --commit removes them"))
    return 0


# --------------------------------------------------------------- the players --
# [SPEC-STAR-100]: every node is a member player, reached by signed requests.
# What the merge shares, and what a node keeps for itself, as lempi-core names
# them (held equal by test_star_merge).
SIGNED_TABLES = sorted(t for t, s in sm.TABLES.items() if s["rule"] in (sm.LWW, sm.UNION))
# [SPEC-NKP-050]: a node's own columns. `file_tags.scanned_at` is when *this* machine's tag scan
# ran: the hub and a node scan the same audio independently, so two rows alike in every tag differ
# in it, and the strict check refused a row the node already held (found 2026-10-05).
SIGNED_EXCLUDE = {"files": sorted(sm.MACHINE_SCOPE["files"]), "file_tags": ["scanned_at"]}
# [SPEC-NKP-082]: the hub's own bookkeeping, which no node needs and which travels in neither direction.
# `caa_asked_at` is when Vipunen last asked the Cover Art Archive; only `fetch_cover_art.py` reads it.
SIGNED_OMIT = {"cover_art": ["caa_asked_at"]}
# A node's own record of the bundles it imported (`bundle.rs`), which the hub never has. lrhtpc's
# adopted catalogue held one, and its first patch was refused for it, 2026-10-30 [SPEC-STAR-946].
NODE_OWN = ["imported_payloads"]
NATURAL_KEYS_NEEDED = 1    # [SPEC-NKP-075]: the catalogue patch by natural key
PASSAGE_UIDS_NEEDED = 1    # [IMPL-UID-080]: the catalogue patch names passages by uid alone
CATALOGUE_WINDOW_NEEDED = 1  # [SPEC-STAR-104]: a player that opens a read-only catalogue's partition to rehearse a patch too
RETIRE_FILES_NEEDED = 1  # [SPEC-RTF-060]: a player that moves the files the hub retired to its own _Retired
COMMIT_AGAIN_NEEDED = 1  # [SPEC-NSH-032]: a player that answers a commit asked again, and takes one step at a time
GZIP_REQUESTS_NEEDED = 1  # [SPEC-NSH-096]: a player that reads a sync request sent gzipped
# [SPEC-NSH-092]: what one node's answer can make go wrong in the hub's handling of it --
# a refusal, the network, an answer not of the shape asked for, rows the copy's schema
# refuses. Caught at each node, which is then missing or refused; never the whole stage.
NODE_FAULTS = (ValueError, OSError, KeyError, TypeError, IndexError, AttributeError, sqlite3.Error)


def commit_lost(ns, snap):
    """[SPEC-NSH-032]: a node whose own last committed run is newer than the one the hub
    recorded for it took a commit whose answer never came back -- which the hub, hearing
    nothing, recorded as not sent. Said, with the way to record it; None when it is not."""
    theirs, ours = snap.get("last_run"), ns.get("run")
    if not theirs or (ours and theirs <= ours):
        return None
    way = (f"commit run {theirs} to it again (`commit --run <runs>/{theirs} NODE`): it answers as it did, "
           "and the hub records it" if (snap.get("commit_again", 0) or 0) >= COMMIT_AGAIN_NEEDED else
           "this build cannot answer that commit again, so `adopt` it, or deploy a current build first")
    return (f"its last committed run is {theirs}, newer than the {ours or 'none'} the hub recorded: that commit's "
            f"answer was lost on the way back, and the hub still patches it against what it held before. "
            f"To record it: {way} [SPEC-NSH-032]")
CATALOGUE_PATCH_MAX = 16 << 20   # [SPEC-NKP-920]: the most a player is sent in one request, in bytes of JSON
PART_MAX = 8 << 20               # [SPEC-NKP-930]: the most JSON in one part of a patch sent in parts
NATURAL_PART_MAX = 32 << 20      # the natural entries stay whole in the first part; the player takes no more than this
PARTS_MAX = 400                  # and no more parts than this
CATALOGUE_TOTAL_MAX = 1 << 30    # a patch past this is not a patch: say so
START_WAIT_S = 90          # [SPEC-STAR-101]: how long an on-demand player has to answer


def mesh_of(plan):
    return meshmod.mesh_dir(at_root(plan["hub"]["library"]))


NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*\Z")
CREATION = re.compile(r"(?:\s|--[^\n]*\n|/\*.*?\*/)*CREATE\s+(?:TABLE|(?:UNIQUE\s+)?INDEX)\s", re.I | re.S)
# What a node's snapshot may make the hub do, besides making its own tables and their
# indexes and filling them [SPEC-NSH-062]: nothing. Each of these is refused outright.
_REFUSED = {getattr(sqlite3, a) for a in (
    "SQLITE_ATTACH", "SQLITE_DETACH", "SQLITE_PRAGMA", "SQLITE_ALTER_TABLE", "SQLITE_DELETE",
    "SQLITE_CREATE_TRIGGER", "SQLITE_CREATE_TEMP_TRIGGER", "SQLITE_CREATE_VIEW", "SQLITE_CREATE_TEMP_VIEW",
    "SQLITE_CREATE_TEMP_TABLE", "SQLITE_CREATE_TEMP_INDEX", "SQLITE_CREATE_VTABLE",
    "SQLITE_DROP_TABLE", "SQLITE_DROP_INDEX", "SQLITE_DROP_TRIGGER", "SQLITE_DROP_VIEW", "SQLITE_DROP_VTABLE",
    "SQLITE_DROP_TEMP_TABLE", "SQLITE_DROP_TEMP_INDEX", "SQLITE_DROP_TEMP_TRIGGER", "SQLITE_DROP_TEMP_VIEW")
    if hasattr(sqlite3, a)}
_SCHEMA = {"sqlite_master", "sqlite_schema"}


def db_of(export, path):
    """A database from `mesh_sync::export`'s shape. A table the export gives
    no creating statement for -- the catalogue summary's -- is made from its
    columns, keyed by its first.

    [SPEC-NSH-062]: what a node sends is data, never SQL the hub runs as it
    came. Until 2026-11-17 each `create` statement was executed verbatim and
    each name spliced into SQL: an answer signed by a member's key, or a bug in
    one, could have attached the hub's live listener and written it, or left a
    trigger to fire on the INSERTs below. Now a name is a plain identifier; a
    statement is one CREATE TABLE or CREATE [UNIQUE] INDEX, which SQLite itself
    holds to one statement; and an authorizer lets each entry make only its own
    table and that table's indexes, and write only that table, in this file."""
    for t in export["tables"]:
        for n in [t.get("name"), *t.get("columns", []), *t.get("key", [])]:
            if not isinstance(n, str) or not NAME.match(n):
                raise ValueError(f"a table or column name in the answer is not a plain name: {n!r} [SPEC-NSH-062]")
        for s in t.get("create") or []:
            if not isinstance(s, str) or not CREATION.match(s):
                raise ValueError(f"{t['name']}: not a CREATE TABLE or INDEX: {str(s)[:80]!r} [SPEC-NSH-062]")
    c = sqlite3.connect(path)
    try:
        mine = {"table": None}

        def authorize(action, arg1, arg2, dbname, _source):
            table = mine["table"]
            if action in _REFUSED or (dbname not in (None, "main") and action != sqlite3.SQLITE_READ):
                return sqlite3.SQLITE_DENY
            if action == sqlite3.SQLITE_CREATE_TABLE and arg1 != table:
                return sqlite3.SQLITE_DENY
            if action == sqlite3.SQLITE_CREATE_INDEX and arg2 != table:
                return sqlite3.SQLITE_DENY
            if action in (sqlite3.SQLITE_INSERT, sqlite3.SQLITE_UPDATE) and arg1 not in {table, *_SCHEMA}:
                return sqlite3.SQLITE_DENY
            return sqlite3.SQLITE_OK
        c.set_authorizer(authorize)
        for t in export["tables"]:
            mine["table"] = t["name"]
            for s in t.get("create") or [f"CREATE TABLE {t['name']} ({', '.join(t['columns'])}, "
                                         f"PRIMARY KEY ({', '.join(t['key'])}))"]:
                c.execute(s)
            c.executemany(f"INSERT INTO {t['name']} ({', '.join(t['columns'])}) VALUES "
                          f"({', '.join('?' * len(t['columns']))})",
                          [[sp.dec(v) for v in r] for r in t["rows"]])
        c.commit()
    finally:
        c.close()


def not_whole(ic):
    """The files a node found not whole: damaged, missing or unreadable --
    withheld there. A re-tag is a finding too, but the audio is intact and it
    plays [GDE-INT-135], so it is shown apart (`retagged`) and not counted."""
    return [x for x in ic.get("not_ok", []) if x.get("outcome") != "retagged"]


def retagged(ic):
    return [x for x in ic.get("not_ok", []) if x.get("outcome") == "retagged"]


def integrity_words(ic):
    """A node's file checks in one line [GDE-INT-145]: how much of its
    catalogue it has read back, since when, how many are not whole --
    withheld from playing there, and sent again by the Export page -- and how
    many were re-tagged. A report the node could not read is said as that
    [GDE-INT-020]; a count it could not make, as unknown."""
    if ic.get("error"):
        return f"its file checks could not be read ({ic['error']})"
    bad, tags = not_whole(ic), retagged(ic)
    if ic.get("rate_kib_per_s") == 0:
        head = "it does not read its files back (switched off)"
    else:
        of = f" of {ic['files']}" if ic.get("files") is not None else " (its catalogue could not be counted)"
        head = f"{ic.get('checked', 0)}{of} files read back" + (
            f" since {str(ic['oldest'])[:10]}" if ic.get("oldest") else "")
    head += (f"; {len(bad)} NOT WHOLE, withheld there -- send them again from the Export page" if bad
             else "; all whole")
    head += f"; {len(tags)} re-tagged (audio intact, still plays)" if tags else ""
    # [REQ-VIS-180]: files with no tags, so no album name there. Said, not stale:
    # the node fills them at its next import, sync or start that can write.
    n = ic.get("untagged")
    return head + (f"; {n} without tags (no album name there until its catalogue is next written)" if n else "")


CATALOGUE_STATES = {
    "as-sent": "as last sent",
    "holds-hub-rows": "holds the hub's new rows already",
    "changed": "changed on the node",
    "no-copy": "no copy was last sent",
    "no-uids": "a passage without its uid",
}
# A state only a run from before Stage D recorded [IMPL-UID-080]: its run is
# still read, and its words with it.
EARLIER_STATES = {"other-ids": "the hub's music under other ids"}


def catalogue_state(sent_lib, summary_db, hub_lib):
    """[SPEC-STAR-940]: where a node's catalogue stands against what the hub last
    sent it and what the hub holds now, as far as the summary shows.

    By what each row is -- a file by its `audio_md5`, a passage by its uid -- so
    how the node numbers them does not enter into it [IMPL-UID-080]. `as-sent`
    and `holds-hub-rows` can take the strict patch: every row the node has is
    one the patch expects or one it already makes. `changed` is a real
    difference. Until Stage D, a node holding the hub's music under its own
    numbers (a bundle send imports it so) was a state of its own, `other-ids`;
    by uid it is simply in step. The player's own rehearsal is the check that
    decides; this says what to expect, and why."""
    if not sent_lib:
        return {"state": "no-copy"}
    node, sent, hub = summary_rows(summary_db), summary_rows(sent_lib), summary_rows(hub_lib)
    for which, rows in (("the node's catalogue", node), ("the copy last sent", sent), ("the hub's catalogue", hub)):
        if rows is None:
            st = {"state": "no-uids", "which": which}
            if which == "the node's catalogue":
                # [IMPL-UID-061]: named, since their repair is by file.
                st["files"] = files_without_uids(summary_db)
            return st
    if node == sent:
        return {"state": "as-sent"}
    if all(node[t] <= sent[t] | hub[t] for t in node):
        return {"state": "holds-hub-rows"}
    added = {t: node[t] - sent[t] for t in node}
    gone = {t: sent[t] - node[t] for t in node}
    return {"state": "changed", "files": len(added["files"]), "passages": len(added["passages"]),
            "gone_files": len(gone["files"]), "gone_passages": len(gone["passages"]),
            "not_the_hubs": sum(len(added[t] - hub[t]) for t in added)}


def files_without_uids(db):
    """[IMPL-UID-061]: the files, by `audio_md5`, of a catalogue's passages without
    a uid -- which only a bundle made before passage uids brings, and which a
    current bundle of the file, sent again, fills. Empty for a catalogue whose
    passages have no uid column at all: its player is older than uids."""
    c = sp.open_ro(db)
    try:
        if not any(r[1] == "passage_uid" for r in c.execute("PRAGMA table_info(passages)")):
            return []
        return [r[0] for r in c.execute("SELECT DISTINCT f.audio_md5 FROM passages p JOIN files f USING (file_id) "
                                        "WHERE p.passage_uid IS NULL ORDER BY f.audio_md5")]
    finally:
        c.close()


def summary_rows(db):
    """What a summary or a catalogue holds, by what each row is: its files by
    `audio_md5`, its passages by uid with the file each is on [IMPL-UID-080].
    None for one whose passages carry no uid."""
    c = sp.open_ro(db)
    try:
        if not sp.uids_throughout(c):
            return None
        return {"files": {r[0] for r in c.execute("SELECT audio_md5 FROM files")},
                "passages": {tuple(r) for r in c.execute(
                    "SELECT p.passage_uid, f.audio_md5 FROM passages p JOIN files f USING (file_id)")}}
    finally:
        c.close()


# -------------------------------------------- the node's own rows [SPEC-STAR-945] --
#
# A bundle send writes a node's catalogue outside the sync, so the last-sent copy
# the patch is made against does not hold what it wrote. A row the hub then changes
# reaches the node as an insert it refuses; a row the hub removes does not reach it
# at all -- found 2026-10-14, when two re-linked discs would have kept their wrong
# credits beside the right ones [SPEC-STAR-940]. So the snapshot asks the node for
# its own rows about the files a send touched, and the baseline holds those instead
# of what the hub predicted. The node's own strict rehearsal is still the proof.

# Each catalogue table in the scope, and how its rows are chosen: by file, by
# passage, by recording, by release or by artist. Parents before children.
ROW_SCOPE = [("files", "file", "audio_md5"), ("passages", "file_id", "file_id"), ("file_tags", "file_id", "file_id"),
             ("passage_recordings", "passage", "passage_id"), ("id_checks", "passage", "passage_id"),
             ("file_releases", "file", "audio_md5"), ("file_art", "file", "audio_md5"),
             ("recordings", "recording", "mbid"), ("recording_artists", "recording", "mbid"),
             ("release_recordings", "recording", "mbid"), ("flavor", "recording", "subject_id"),
             ("releases", "release", "mbid"), ("cover_art", "release", "release_mbid"), ("artists", "artist", "mbid")]


def _has(c, t):
    return c.execute("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?", (t,)).fetchone() is not None


def _in(c, sql, values):
    """`sql` with one `({})` filled by `values`, in chunks; every first column."""
    values, out = list(values), []
    for i in range(0, len(values), 500):
        chunk = values[i:i + 500]
        out += [r[0] for r in c.execute(sql.format(",".join("?" * len(chunk))), chunk)]
    return out


def files_to_ask(summary_db, sent_lib, touched):
    """The files whose rows the node is asked for: the ones it holds that the copy last
    sent to it does not -- a bundle brought them -- the ones a send has touched since
    (`bundle_ledger`), held or not, and the ones both hold whose passages differ.

    The last is a boundary decision the node applied itself, from the shared review
    tables, as the hub did: no bundle carried it, so neither of the others names the
    file. Found 2026-10-29: five such passages, the same edit on hub and node, held
    bose, lp3-wifi and smartboardpc at *changed on the node* for two weeks, and with
    them every cover the hub corrected [SPEC-STAR-945]."""
    span = ("SELECT f.audio_md5, p.kind, p.start_ms, p.end_ms "
            "FROM passages p JOIN files f USING (file_id)")
    s = sqlite3.connect(lempi_db.ro_uri(summary_db), uri=True)
    b = sqlite3.connect(lempi_db.ro_uri(sent_lib), uri=True)
    try:
        held = {r[0] for r in s.execute("SELECT audio_md5 FROM files")}
        sent = {r[0] for r in b.execute("SELECT audio_md5 FROM files")}
        moved = {r[0] for r in set(s.execute(span)) ^ set(b.execute(span))} & held & sent
    finally:
        s.close()
        b.close()
    return sorted((held - sent) | moved | set(touched))


def rows_wanted(files, *libs):
    """What to ask about `files`: them, and the recordings, releases and artists any of
    `libs` -- the copy last sent, and the hub -- links to them. The node widens it by
    what it links itself, so the scope covers a row on either side."""
    rec, rel, art = set(), set(), set()
    conns = [sqlite3.connect(lempi_db.ro_uri(p), uri=True) for p in libs]
    try:
        for c in conns:
            fids = _in(c, "SELECT file_id FROM files WHERE audio_md5 IN ({})", files)
            pids = _in(c, "SELECT passage_id FROM passages WHERE file_id IN ({})", fids)
            rec |= set(_in(c, "SELECT DISTINCT mbid FROM passage_recordings WHERE passage_id IN ({})", pids))
        for c in conns:
            if _has(c, "file_releases"):
                rel |= set(_in(c, "SELECT release_mbid FROM file_releases WHERE audio_md5 IN ({})", files))
            if _has(c, "release_recordings"):
                rel |= set(_in(c, "SELECT DISTINCT release_mbid FROM release_recordings WHERE chosen = 1 "
                                  "AND mbid IN ({})", rec))
            if _has(c, "recording_artists"):
                art |= set(_in(c, "SELECT DISTINCT artist_mbid FROM recording_artists WHERE mbid IN ({})", rec))
    finally:
        for c in conns:
            c.close()
    return {"files": sorted(files), "recordings": sorted(rec), "releases": sorted(rel), "artists": sorted(art)}


def baseline_from_rows(sent_lib, hub_lib, answer, out):
    """The baseline a node is patched against: the copy last sent to it, with every row
    in `answer`'s scope replaced by the node's own (`mesh_sync::catalogue_rows`), each id
    named as the hub names it -- a file by its `audio_md5`, a passage by its span
    [SPEC-DF-035] -- so the patch pairs it with the hub's row. A blob comes as its
    SHA-256 and is matched to the hub's or the copy's value; one that matches neither is
    left as the copy had it, and counted. Returns what it did."""
    shutil.copyfile(sent_lib, out)
    os.chmod(out, 0o644)
    scope = {k: set(v) for k, v in answer["scope"].items()}
    node = {t["name"]: t for t in answer["tables"]}
    b = sqlite3.connect(out)
    h = sqlite3.connect(lempi_db.ro_uri(hub_lib), uri=True)
    report = {"files": len(scope["files"]), "rows": {}, "blobs_unmatched": 0, "tables_absent": []}
    try:
        def rows_of(t):
            if t not in node:
                return []
            return [dict(zip(node[t]["columns"], r)) for r in node[t]["rows"]]
        nfile = {d["file_id"]: d["audio_md5"] for d in rows_of("files")}
        npass = {d["passage_id"]: (nfile[d["file_id"]], d["kind"], d["start_ms"], d["end_ms"]) for d in rows_of("passages")}

        def ids(c):
            f = {m: i for i, m in c.execute("SELECT file_id, audio_md5 FROM files")}
            p = {(m, k, s, e): i for i, m, k, s, e in c.execute(
                "SELECT p.passage_id, f.audio_md5, p.kind, p.start_ms, p.end_ms FROM passages p JOIN files f USING (file_id)")}
            return f, p
        hf, hp = ids(h)
        bf, bp = ids(b)
        nxt = {"file": max(list(hf.values()) + list(bf.values()) + [0]) + 1,
               "passage": max(list(hp.values()) + list(bp.values()) + [0]) + 1}

        def name(kind, key, hub, base):
            if key in hub:
                return hub[key]
            if key in base:
                return base[key]
            hub[key] = nxt[kind]                 # a row neither holds: a new id, the same each time it is named
            nxt[kind] += 1
            return hub[key]

        # The copy's own rows in scope, kept for a blob that matches nothing the node sent.
        bfids = [bf[m] for m in scope["files"] if m in bf]
        bpids = _in(b, "SELECT passage_id FROM passages WHERE file_id IN ({})", bfids)
        by = {"file": scope["files"], "file_id": bfids, "passage": bpids, "recording": scope["recordings"],
              "release": scope["releases"], "artist": scope["artists"]}
        kept = {}
        for t, kind, col in ROW_SCOPE:
            if not _has(b, t):
                continue
            extra = " AND subject_kind = 'recording'" if t == "flavor" else ""
            cols = sp.columns(b, t)
            if t in ("cover_art", "file_art"):
                for chunk in [list(by[kind])[i:i + 500] for i in range(0, len(by[kind]), 500)]:
                    for r in b.execute(f"SELECT {', '.join(cols)} FROM {t} WHERE {col} IN ({','.join('?' * len(chunk))})",
                                       chunk):
                        kept[(t, r[cols.index(col)])] = dict(zip(cols, r))
            vals = list(by[kind])
            for i in range(0, len(vals), 500):
                chunk = vals[i:i + 500]
                b.execute(f"DELETE FROM {t} WHERE {col} IN ({','.join('?' * len(chunk))}){extra}", chunk)

        def blob(t, col, d, v):
            if t not in ROW_KEY:
                return None                      # no candidates known for this table: left as the copy had it
            want = v["sha256"]
            cands = []
            hrow = h.execute(f"SELECT {col} FROM {t} WHERE {ROW_KEY[t]} = ?", (d[ROW_KEY[t]],)).fetchone() if _has(h, t) else None
            if hrow and hrow[0] is not None:
                cands.append(hrow[0])
            krow = kept.get((t, d[ROW_KEY[t]]))
            if krow and krow.get(col) is not None:
                cands.append(krow[col])
            return next((c for c in cands if hashlib.sha256(c).hexdigest() == want), None)

        for t, _kind, _col in ROW_SCOPE:
            rows = rows_of(t)
            if t not in node:
                continue
            if not _has(b, t):
                report["tables_absent"].append(t)
                continue
            have = set(sp.columns(b, t))
            n = 0
            for d in rows:
                if t == "files":
                    d["file_id"] = name("file", d["audio_md5"], hf, bf)
                elif t in ("passages",):
                    d["passage_id"] = name("passage", npass[d["passage_id"]], hp, bp)
                    d["file_id"] = name("file", nfile[d["file_id"]], hf, bf)
                elif t == "file_tags":
                    d["file_id"] = name("file", nfile[d["file_id"]], hf, bf)
                elif t in ("passage_recordings", "id_checks"):
                    d["passage_id"] = name("passage", npass[d["passage_id"]], hp, bp)
                unmatched = False
                for c, v in list(d.items()):
                    if isinstance(v, dict) and "sha256" in v:
                        d[c] = blob(t, c, d, v)
                        unmatched = unmatched or d[c] is None
                if unmatched:
                    report["blobs_unmatched"] += 1
                    d = kept.get((t, d.get(ROW_KEY.get(t))))   # as the copy had it: the rehearsal decides
                    if d is None:
                        continue
                cols = [c for c in d if c in have]
                b.execute(f"INSERT OR REPLACE INTO {t} ({', '.join(cols)}) VALUES ({','.join('?' * len(cols))})",
                          [sp.dec(d[c]) for c in cols])
                n += 1
            report["rows"][t] = n
        b.commit()
        ok = b.execute("PRAGMA integrity_check").fetchone()[0]
        if ok != "ok":
            raise SystemExit(f"the baseline built from the node's rows fails integrity_check: {ok}")
    finally:
        b.close()
        h.close()
    return report


ROW_KEY = {"cover_art": "release_mbid", "file_art": "audio_md5"}
CATALOGUE_ROWS_NEEDED = 1    # [SPEC-STAR-945]: a player that answers `rows`
LINK_FILES_NEEDED = 2        # [SPEC-LNK-050]: one that also lists its files by recording
LINK_TRACKS_NEEDED = 3       # [SPEC-LNK-072]: ... and a release's own tracklist


# ------------------------------------------------ links to nothing [SPEC070] --
def links_path(run):
    """[SPEC-LNK-030]: decisions are kept beside the runs, not in one, so they
    outlive the run they were made in."""
    return os.path.join(os.path.dirname(os.path.abspath(run)), "integrity.json")


def node_music_root(summary_db):
    """The one folder every file a node catalogues lies under [SPEC-LNK-052]."""
    s = sqlite3.connect(lempi_db.ro_uri(summary_db), uri=True)
    try:
        dirs = [posixpath.dirname(r[0].replace("\\", "/")) for r in s.execute("SELECT path FROM files") if r[0]]
    finally:
        s.close()
    try:
        return posixpath.commonpath(dirs) if dirs else None
    except ValueError:
        return None


def ask_links(mdir, player, run, name, snap, nd, want, node, links):
    """[SPEC-LNK-040]: the node's own rows of what the hub's catalogue names and
    does not hold. Returns (the saved answer, or None, and a line to say)."""
    cap = snap.get("catalogue_rows", 0) or 0
    asked = sum(len(v) for v in want.values())
    if cap < CATALOGUE_ROWS_NEEDED:
        return None, (f"not asked about the {asked} key(s) the hub's catalogue names and does not hold: this build "
                      "answers no `rows` request [SPEC-LNK-040]")
    try:
        answer = meshmod.sync_step(mdir, player, "rows", stamp_of(run),
                                   extra={"want": dict(want, files=[], by_recording=True, tracklists=True)},
                                   timeout=600.0)
    except (ValueError, OSError) as err:
        return None, f"WARNING: asked about the links to nothing and got no answer ({err}) [SPEC-LNK-040]"
    rec = {"answer": answer, "by_recording": cap >= LINK_FILES_NEEDED and bool(answer.get("by_recording")),
           "tracklists": cap >= LINK_TRACKS_NEEDED and bool(answer.get("tracklists")),
           "fetchable": bool(node.get("host")), "root": node_music_root(os.path.join(nd, "summary.db"))}
    path = os.path.join(nd, "links.json")
    write_json(path, rec)
    seal(path)
    offers = ci.offers_of(links, {name: rec})
    held = sorted({k for xs in offers.values() for o in xs for k in o["keys"]})
    empty = sum(1 for f in links if f.get("empty"))
    unsaid = (f"; whether it holds a tracklist for the {empty} release(s) with none, this build cannot say "
              "[SPEC-LNK-072]") if empty and not rec["tracklists"] else ""
    if not held:
        return path, f"holds none of the {asked} key(s) the hub's catalogue names and does not hold [SPEC-LNK-040]" + unsaid
    files = sum(len(o["files"]) for xs in offers.values() for o in xs)
    line = (f"HOLDS {len(held)} of the {asked} key(s) the hub's catalogue names and does not hold, in "
            f"{len(offers)} finding(s): its links are whole there, and it can repair the hub's [SPEC-LNK-040]")
    if rec["by_recording"]:
        line += f"; {files} of its file(s) name them" if files else "; none of its files names them"
    else:
        line += "; which of its files name them, this build cannot say [SPEC-LNK-050]"
    return path, line + unsaid


def node_rows(mdir, player, run, name, snap, sent_lib, nd, hub_copy, hub_library, last_sent_at):
    """[SPEC-STAR-945]: the baseline `name` is patched against -- the copy last sent to
    it, corrected by its own rows for the files a bundle send touched -- and a line to
    say what was done. `(None, line)` keeps the copy as it is; the line says why, and a
    case that could make the rehearsal refuse is said as a warning [GDE-DEP-060]."""
    if not sent_lib:
        return None, None
    touched = bundle_ledger.touched_since(hub_library, name, last_sent_at)
    files = files_to_ask(os.path.join(nd, "summary.db"), sent_lib, touched)
    if not files:
        return None, None
    if (snap.get("catalogue_rows", 0) or 0) < CATALOGUE_ROWS_NEEDED:
        return None, (f"WARNING: {len(files)} file(s) here came or changed by bundle since the last sync, and this "
                      "build cannot report its own rows for them: patched against what was last sent, so a row "
                      "the hub has changed since may refuse, and one it removed is not removed -- deploy a current "
                      "build [SPEC-STAR-945]")
    want = rows_wanted(files, sent_lib, hub_copy)
    try:
        answer = meshmod.sync_step(mdir, player, "rows", stamp_of(run), extra={"want": want}, timeout=600.0)
        out = os.path.join(nd, "library.baseline.db")
        rep = baseline_from_rows(sent_lib, hub_copy, answer, out)
    # [SPEC-NSH-092]: rows the node's own schema made that the copy's refuses, and a
    # baseline that fails its integrity check, are rows this cannot use -- not the end
    # of the snapshot, as each was until 2026-11-16.
    except (ValueError, OSError, KeyError, TypeError, sqlite3.Error, SystemExit) as err:
        return None, (f"WARNING: asked for its own rows for {len(files)} file(s) and could not use them ({err}): "
                      "patched against what was last sent [SPEC-STAR-945]")
    seal(out)
    rows = sum(rep["rows"].values())
    line = (f"its own rows for {len(files)} file(s) a bundle brought or touched -- {rows} row(s), "
            f"{len(want['recordings'])}+ recording(s) -- are the baseline for them [SPEC-STAR-945]")
    if rep["blobs_unmatched"]:
        line += f"; {rep['blobs_unmatched']} cover(s) matched neither the hub's nor the last sent, and are left as sent"
    if rep["tables_absent"]:
        line += f"; not in the last-sent copy, so not corrected: {', '.join(rep['tables_absent'])}"
    return out, line


def natural_words(cat):
    """How a catalogue patch names what it changes, for the summary: by natural
    key, its passages by uid [IMPL-UID-080]. And any index it makes on a table
    the node already has [IMPL-UID-056]."""
    made = [f"`{e['name']}.{n}`" for e in cat["tables"] for n in index_names(e.get("add_indexes") or [])]
    natural = " by natural key, passages by uid" if any("natural" in e for e in cat["tables"]) else ""
    return natural + (f"; it makes the index(es) {', '.join(made)} the node lacks [IMPL-UID-056]" if made else "")


def index_names(sqls):
    """The name in each `CREATE [UNIQUE] INDEX name ON ...`."""
    out = []
    for s in sqls:
        w = s.replace("(", " ").split()
        i = w.index("INDEX") + 1 if "INDEX" in w else 1
        if w[i:i + 3] == ["IF", "NOT", "EXISTS"]:
            i += 3
        out.append(w[i])
    return out


def catalogue_words(st):
    """A catalogue state as a person reads it, a run's from before Stage D
    included; one this build does not know is said as itself."""
    text = CATALOGUE_STATES.get(st["state"]) or EARLIER_STATES.get(st["state"]) or f"state {st['state']!r}"
    if st["state"] in ("changed", "other-ids") and "files" in st:
        text += f" ({st['files']} files, {st['passages']} passages)"
    if st["state"] == "no-uids":
        text = f"{st['which']} has {text}, and a patch names a passage by its uid alone [IMPL-UID-080]"
        files = st.get("files") or []
        if files:
            shown = ", ".join(files[:10]) + (f" and {len(files) - 10} more" if len(files) > 10 else "")
            text += (f"; send a current bundle of each of its {len(files)} file(s) again to give them their uids "
                     f"(export_bundle.py --md5 for each, then send_bundle.py) [IMPL-UID-061]: {shown}")
    return text


class PartsUnsupported(Exception):
    """A catalogue patch the hub will not send, even in parts, and why."""


def json_size(x):
    return len(json.dumps(x, separators=(",", ":")))


def split_catalogue(cat, limit=None):
    """[SPEC-NKP-930]: a catalogue patch cut into parts of at most `limit` bytes of JSON.

    The natural entries stay whole in the first part, so the node's check, which sees
    the database as it was before the patch, still sees every one of them. Every other
    table is cut by rows, in table order, and packed; a table's `add_columns` and `create`
    ride only in the first piece that names it, which the node applies before the rest."""
    limit = limit or PART_MAX
    natural = [e for e in cat["tables"] if "natural" in e]
    plain = [e for e in cat["tables"] if "natural" not in e]
    nat_bytes = sum(json_size(e) for e in natural)
    if nat_bytes > NATURAL_PART_MAX:
        raise PartsUnsupported(f"the tables that hold ids come to {nat_bytes / 1048576:.0f} MB, more than the "
                               f"{NATURAL_PART_MAX >> 20} MB one part may be, and cannot be cut: the node checks them together")
    pieces = []
    for e in plain:
        head = {k: v for k, v in e.items() if k != "rows"}
        budget = max(limit - json_size(head), 1)       # the table's header rides in every piece, so it counts
        chunk, chunk_bytes, first = [], 0, True

        def piece(rows, first):
            d = dict(head, rows=rows)
            if not first:
                d.pop("add_columns", None)
                d.pop("create", None)
                d.pop("add_indexes", None)
            return d

        for r in e["rows"]:
            rb = json_size(r)
            if rb > NATURAL_PART_MAX:
                raise PartsUnsupported(f"one row of {e['name']} is {rb / 1048576:.0f} MB, more than a part may be")
            if chunk and chunk_bytes + rb > budget:
                pieces.append(piece(chunk, first))
                chunk, chunk_bytes, first = [], 0, False
            chunk.append(r)
            chunk_bytes += rb
        if chunk or first:                      # a table with only a schema change is still one piece
            pieces.append(piece(chunk, first))
    parts = [{"tables": natural}] if natural else []
    cur, cur_bytes = [], 0
    for pc in pieces:
        pb = json_size(pc)
        if cur and cur_bytes + pb > limit:
            parts.append({"tables": cur})
            cur, cur_bytes = [], 0
        cur.append(pc)
        cur_bytes += pb
    if cur:
        parts.append({"tables": cur})
    if len(parts) > PARTS_MAX:
        raise PartsUnsupported(f"{len(parts)} parts, more than the {PARTS_MAX} a node takes")
    return parts


def write_parts(pd, parts):
    """The parts as files beside the patch, and the manifest that names them with their digests."""
    for old in os.listdir(pd):
        if old.startswith("catalogue."):
            os.remove(os.path.join(pd, old))
    metas, total = [], 0
    for i, part in enumerate(parts, 1):
        name = f"catalogue.part-{i:03d}.json"
        write_json(os.path.join(pd, name), part)
        with open(os.path.join(pd, name), "rb") as fh:
            data = fh.read()
        total += len(data)
        metas.append({"file": name, "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)})
    manifest = {"of": len(parts), "total_bytes": total, "parts": metas}
    write_json(os.path.join(pd, "catalogue.parts.json"), manifest)
    return manifest


def stage_parts(plan, run, name, player, manifest, pd, gz=False):
    """[SPEC-NKP-925]: send the parts the node does not hold, and only those. What a rehearsal
    staged is on the node still, so the commit sends nothing twice. How many were sent; None
    when the node says this run is committed there already, which consumed them. With `gz`,
    each part goes gzipped [SPEC-NSH-096]; the node hashes the part's text as it ungzips it,
    so a part's digest is the same either way."""
    mdir = mesh_of(plan)
    staged = meshmod.sync_step(mdir, player, "staged", stamp_of(run)) or {}
    if staged.get("committed"):
        return None         # [SPEC-NSH-032]: the run is in there, and its parts consumed
    have = staged.get("catalogue", {})
    sent = 0
    for i, meta in enumerate(manifest["parts"], 1):
        if have.get(str(i)) == meta["sha256"]:
            continue
        with open(os.path.join(pd, meta["file"]), "rb") as fh:
            text = fh.read().decode("utf-8")
        say(f"  {name}: staging part {i} of {manifest['of']} ({len(text) / 1048576:.1f} MB)")
        meshmod.sync_step(mdir, player, "stage", stamp_of(run), timeout=1800.0, gz=gz, extra={"part": {
            "half": "catalogue", "n": i, "of": manifest["of"], "sha256": meta["sha256"],
            "total_bytes": manifest["total_bytes"], "text": text}})
        sent += 1
    return sent


def players_up(plan, names, started):
    """[SPEC-STAR-101]: each named node's player, as the members' query finds
    it, or None. A node planned `on_demand` whose player is down is started,
    over ssh, and waited for; `started` records which, so that only those are
    stopped afterwards."""
    mdir = mesh_of(plan)
    found = meshmod.sync_players(mdir)
    # Asked again, up to twice, while a node this run wants has not answered:
    # a Wi-Fi node's answer is lost now and then however often one query
    # repeats itself [GDE-NDS-910]. lp3-wifi went MISSING from a snapshot on
    # 2026-10-15 and answered three queries in a row a minute later; lempi02w
    # missed the first of those three. Every answer heard is kept.
    wanted = {plan["nodes"][n].get("member") for n in names} - {None}
    for _ in range(2):
        if wanted <= set(found):
            break
        found = {**meshmod.sync_players(mdir), **found}
    got, waiting = {}, []
    for name in names:
        n = plan["nodes"][name]
        fp = n.get("member")
        if fp and fp in found:
            got[name] = found[fp]
        elif fp and n.get("on_demand"):
            rc, out = sd.ssh(n["host"], n["on_demand"]["start"], quiet=True)
            if rc == 0:
                say(f"  {name}: its player started, on demand")
                started[name] = True
                waiting.append(name)
            else:
                say(f"  {name}: its player could not be started: {out}")
                got[name] = None
        else:
            got[name] = None
    deadline = time.time() + START_WAIT_S
    while waiting and time.time() < deadline:
        time.sleep(5)
        found = meshmod.sync_players(mdir)
        for name in list(waiting):
            fp = plan["nodes"][name]["member"]
            if fp in found:
                got[name] = found[fp]
                waiting.remove(name)
    for name in waiting:
        got[name] = None
    return got


def old_player_banner(old):
    """[SPEC-NKP-075]: an old player is said loudly, wherever a sync meets one.
    It still syncs its listener edits; what it cannot take is a catalogue patch."""
    if not old:
        return
    say("")
    say("!" * 78)
    say(f"!!!  OLD PLAYER{'S' if len(old) > 1 else ''}: {', '.join(sorted(old))}")
    for name, why in sorted(old.items()):
        say(f"!!!    {name}: {why}")
    say("!!!  Their listener edits sync as usual. Their catalogue is sent NO patch until they run")
    say("!!!  a current build [SPEC-NKP-075]: deploy one, then take a new snapshot.")
    say("!" * 78)
    say("")


def stop_started(plan, started):
    """Stop what this stage started, and only that [SPEC-STAR-101]."""
    for name in sorted(started):
        n = plan["nodes"][name]
        rc, out = sd.ssh(n["host"], n["on_demand"]["stop"], quiet=True)
        say(f"  {name}: its player stopped" if rc == 0 else
            f"  {name}: its player could NOT be stopped ({out}); stop it by hand")


# --------------------------------------------------------------- snapshot --
def history_of(sent, at, folder):
    """[SPEC-STAR-085]: what a node was last sent is what it held then -- the
    evidence of anything it has removed since [SPEC-STAR-050]."""
    os.makedirs(folder, exist_ok=True)
    if sent and os.path.exists(at_root(sent)):
        epoch = int(dt.datetime.fromisoformat(at).timestamp())
        dst = os.path.join(folder, f"listener-{epoch}.db")
        shutil.copyfile(at_root(sent), dst)
        seal(dst)
    return folder


def sent_at(entry, who, said=None):
    """[SPEC-STAR-050]: the moment the copy a node was last sent describes -- when the run
    took the snapshot it was made from, not when the commit landed. The node held that copy's
    rows at its snapshot; at the commit it may not have, so a removal is known only to come
    after the snapshot, and a bundle sent between the two is not yet in the copy. Until
    2026-11-17 the commit's time was used for both: a send made while the run was being
    reviewed was not asked about again, and a row re-added on another node during that
    review lost to the removal. A state written before then has only the commit's time,
    which is used, and said when `said` is given."""
    e = entry or {}
    if e.get("snapshot_at"):
        return e["snapshot_at"]
    if e.get("at") and said is not None:
        said(f"  {who}: the state records when its last commit landed and not its snapshot (written before "
             "2026-11-17), so that time stands in for it [SPEC-STAR-050]")
    return e.get("at", "")


def sent_path(entry, key):
    """The copy a node was last sent, if the state names one and it is still there."""
    p = (entry or {}).get(key)
    return at_root(p) if p and os.path.exists(at_root(p)) else None


def newest_sent(plan, state, run):
    """[IMPL-UID-042]: the whole merge of the newest run any node was sent, copied
    into this run, so that a row removed in a run some node missed stays removed.
    None, and said, when there is no such run or its merge is gone: the merge then
    reports that it could not check."""
    entries = [state.get("hub") or {}, *(state.get("nodes") or {}).values()]
    runs = sorted({e["run"] for e in entries if e.get("run")})
    if not runs:
        say("  no run has been sent to any node: no removal can have been missed [IMPL-UID-042]")
        return None
    src = os.path.join(at_root(plan["runs"]), runs[-1], "merge", "listener.db")
    if not os.path.exists(src):
        say(f"  !!! the newest run's merge is gone ({src}): a node that missed a run will bring "
            "back what that run removed [IMPL-UID-042]")
        return None
    dst = os.path.join(run, "newest-sent.db")
    shutil.copyfile(src, dst)
    seal(dst)
    say(f"  removals a node missed are read against run {runs[-1]}'s merge [IMPL-UID-042]")
    return {"run": runs[-1], "listener": dst}


def chosen(plan, only):
    """[SPEC-STAR-130]: the nodes a run is to take part with, validated; None is all.
    A node not chosen is not contacted, not started and not written to."""
    if only is None:
        return None
    only = set(only) - {plan["hub"]["name"]}      # the hub always takes part; it is never "chosen"
    known = set(plan["nodes"]) | {m["node"] for m in meshmod.sync_members(mesh_of(plan))}
    if not only:
        raise SystemExit("no node chosen: the hub always takes part, but a run needs at least one other node")
    unknown = sorted(only - known)
    if unknown:
        raise SystemExit(f"not nodes of this fleet: {unknown}")
    return only


def snapshot(plan, only=None):
    state = load_state(plan)
    only = chosen(plan, only)
    run = os.path.join(at_root(plan["runs"]), stamp())
    os.makedirs(run)
    say(f"run {run}")
    everyone = sorted(set(plan["nodes"]) | {m["node"] for m in meshmod.sync_members(mesh_of(plan))})
    take_part = everyone if only is None else sorted(only)
    write_json(os.path.join(run, "selected.json"), {"nodes": take_part,
                                                    "left_alone": [n for n in everyone if n not in take_part]})
    if only is not None:
        say(f"  taking part: {', '.join(take_part)}; left alone, untouched: "
            f"{', '.join(n for n in everyone if n not in take_part) or 'none'}")
    hub = plan["hub"]
    # The hub, here.
    hd = os.path.join(run, hub["name"])
    for half in ("listener", "library"):
        local_backup(at_root(hub[half]), os.path.join(hd, f"{half}.db"))
        seal(os.path.join(hd, f"{half}.db"))
    hs = state.get("hub", {})
    manifest = {"hub_library": os.path.join(hd, "library.db"), "hub_state_from": hub["name"],
                "nodes": [dict(name=hub["name"], listener=os.path.join(hd, "listener.db"),
                               taken_at=now().isoformat(), sent=sent_path(hs, "listener_sent"), sent_run=hs.get("run"),
                               backups=history_of(hs.get("listener_sent"), sent_at(hs, hub["name"], say),
                                                  os.path.join(hd, "history")))]}
    ns_newest = newest_sent(plan, state, run)
    if ns_newest:
        manifest["newest_sent"] = ns_newest
    baselines = {hub["name"]: {"listener": os.path.join(hd, "listener.db"), "library": os.path.join(hd, "library.db")}}
    say(f"  {hub['name']}: both halves copied here")
    # [SPEC-LNK-040]: what the hub's catalogue names and does not hold, asked of each node below.
    hc = sqlite3.connect(lempi_db.ro_uri(os.path.join(hd, "library.db")), uri=True)
    try:
        links = ci.find(hc)
    finally:
        hc.close()
    want = ci.want_of(links)
    link_answers, not_asked = {}, {}
    dangling = [f for f in links if not f.get("empty")]
    empties = len(links) - len(dangling)
    if dangling:
        say(f"  {hub['name']}: {sum(len(f['rows']) for f in dangling)} catalogue row(s) name something it does not hold, "
            f"in {len(dangling)} finding(s); each node taking part is asked whether it holds them [SPEC070]")
    if empties:
        say(f"  {hub['name']}: {empties} release(s) with no tracklist; each node taking part is asked whether it "
            "holds one [SPEC-LNK-070]")
    missing = {}
    # [SPEC-STAR-100]: every node, by signed request. An on-demand player is
    # started for this stage and stopped after it.
    mdir = mesh_of(plan)
    names = [n for n in sorted(plan["nodes"]) if only is None or n in only]
    started = {}
    old = {}

    def take(name, player):
        """One node's part of the snapshot. Its manifest and baseline entries are
        written last, so a node that fails part way leaves none [SPEC-NSH-092]."""
        n = plan["nodes"][name]
        ns = state["nodes"].get(name, {})
        if not n.get("member"):
            missing[name] = "no `member` fingerprint in the plan: it is not enrolled"
        elif player is None:
            missing[name] = "its player did not answer the members' query"
        else:
            try:
                snap = meshmod.sync_step(mdir, player, "snapshot", stamp_of(run))
            except (ValueError, OSError) as err:
                missing[name] = f"snapshot refused: {err} (a player too old for the sync routes answers like this)"
        if name in missing:
            say(f"  {name}: MISSING from this run -- {missing[name]}")
            return
        nd = os.path.join(run, name)
        os.makedirs(nd)
        for part, fname in (("listener", "listener.db"), ("catalogue", "summary.db")):
            db_of(snap[part], os.path.join(nd, fname))
            seal(os.path.join(nd, fname))
        # [SPEC-NSH-082]: a commit the node's player stopped inside, settled before it answered.
        if snap.get("settled"):
            say(f"  {name}: {snap['settled']} [SPEC-NSH-082]")
        if snap.get("unsettled"):
            say(f"  {name}: UNSETTLED -- {snap['unsettled']}; it refuses every rehearsal and commit until then")
        lost = commit_lost(ns, snap)
        if lost:
            say(f"  {name}: WARNING {lost}")
        # [SPEC-STAR-940]: the catalogue is patched strictly, against what the
        # hub last sent. Whether it can be is read from the node's summary.
        cap = snap.get("natural_keys", 0) or 0
        if cap < NATURAL_KEYS_NEEDED:
            old[name] = "reports no natural_keys: a build older than the catalogue patch by natural key"
        elif (snap.get("passage_uids", 0) or 0) < PASSAGE_UIDS_NEEDED:
            old[name] = "reports no passage_uids: a build older than the patch that names a passage by its uid"
        # [SPEC-STAR-104]: a catalogue on a read-only partition (bose's, by design) is opened by
        # the player itself, for the check and the commit. A build that does not say it can
        # would be sent 14 parts and refuse at the first, so it is said now instead.
        blocked = None
        if snap.get("library_readonly"):
            if (snap.get("catalogue_window", 0) or 0) < CATALOGUE_WINDOW_NEEDED:
                blocked = ("its catalogue is on a read-only partition and this build cannot open it to check a patch "
                           "(it reports no catalogue_window): deploy a current build")
                old[name] = blocked
            else:
                say(f"  {name}: its catalogue is on a read-only partition: the player opens it for the check "
                    f"and the commit, and closes it again [SPEC-STAR-104]")
        sent_lib = sent_path(ns, "library_sent")
        since = sent_at(ns, name, say)
        baseline, rows_note = node_rows(mdir, player, run, name, snap, sent_lib, nd,
                                        os.path.join(hd, "library.db"), at_root(hub["library"]), since)
        # The state is judged against what the node is patched against: the copy last
        # sent, corrected by its own rows where it gave them. Judged against the copy
        # alone, a node that had made the hub's own edits read *changed* and was sent
        # no catalogue at all, its rows already in hand (found 2026-10-29).
        as_sent = catalogue_state(sent_lib, os.path.join(nd, "summary.db"), os.path.join(hd, "library.db"))
        cat = (catalogue_state(baseline, os.path.join(nd, "summary.db"), os.path.join(hd, "library.db"))
               if baseline else as_sent)
        say(f"  {name}: {sum(len(t['rows']) for t in snap['listener']['tables'])} shared row(s), "
            f"catalogue {catalogue_words(cat)}"
            + (f" (against the copy last sent alone: {catalogue_words(as_sent)})" if cat != as_sent else ""))
        if rows_note:
            say(f"  {name}: {rows_note}")
        if want:
            got, line = ask_links(mdir, player, run, name, snap, nd, want, n, links)
            if got:
                link_answers[name] = got
            else:
                not_asked[name] = line
            say(f"  {name}: {line}")
        # [GDE-INT-145]: what the node found reading its own files back.
        ic = snap.get("file_checks")
        if ic is not None:
            say(f"  {name}: {integrity_words(ic)} [GDE-INT-145]")
        # [SPEC-STAR-107]: the journal mode of each half, as the node reads it.
        jm = snap.get("journal_mode")
        for line in journal_stale(name, jm):
            say(f"  {name}: NOT WAL -- {line}")
        if jm and not journal_stale(name, jm):
            say(f"  {name}: {journal_words(jm)} [SPEC-STAR-107]")
        manifest["nodes"].append(dict(
            name=name, listener=os.path.join(nd, "listener.db"), taken_at=now().isoformat(),
            sent=sent_path(ns, "listener_sent"), sent_run=ns.get("run"),
            backups=history_of(ns.get("listener_sent"), since, os.path.join(nd, "history")),
            catalogue=os.path.join(nd, "summary.db"), files=os.path.join(nd, "summary.db")))
        baselines[name] = {"listener": os.path.join(nd, "listener.db"), "signed": n["member"],
                           "library": baseline or sent_lib, "library_sent": sent_lib,
                           "catalogue": cat, "catalogue_as_sent": as_sent, "natural_keys": cap,
                           "passage_uids": snap.get("passage_uids", 0) or 0,
                           # [IMPL-UID-056]: None from a build that cannot take an index
                           "catalogue_indexes": snap.get("catalogue_indexes"),
                           "retire_files": snap.get("retire_files", 0) or 0,
                           # [SPEC-NSH-032]: a commit to it may be asked again
                           "commit_again": snap.get("commit_again", 0) or 0,
                           # [SPEC-NSH-096]: its patches may go gzipped
                           "gzip_requests": snap.get("gzip_requests", 0) or 0,
                           "catalogue_blocked": blocked, "integrity": snap.get("file_checks"),
                           "journal_mode": snap.get("journal_mode"),
                           "catalogue_in_step": not blocked and cat["state"] in ("as-sent", "holds-hub-rows")}

    try:
        up = players_up(plan, names, started)
        for name in names:
            # [SPEC-NSH-092]: one node's answer that cannot be used is that node missing, not
            # the end of the snapshot. Until 2026-11-16 anything but a refusal or a network
            # error -- a truncated answer, a row its own schema refuses -- ended the whole
            # snapshot, with no manifest, and every other node's part lost.
            try:
                take(name, up.get(name))
            except NODE_FAULTS as err:
                missing[name] = f"its snapshot could not be used: {type(err).__name__}: {err}"
                for got in (old, link_answers, not_asked, baselines):
                    got.pop(name, None)
                manifest["nodes"] = [x for x in manifest["nodes"] if x["name"] != name]
                rm(os.path.join(run, name))
                say(f"  {name}: MISSING from this run -- {missing[name]} [SPEC-NSH-092]")
    finally:
        stop_started(plan, started)
    # [REQ-AND-330]: enrolled phones, by what each last uploaded over the
    # members' channel -- a node reached by upload rather than by request. Only
    # the shared tables travel, so only they are merged for it.
    for m in meshmod.sync_members(mdir):
        name, fp = m["node"], m["fingerprint"]
        if only is not None and name not in only:
            say(f"  {name}: left alone, as chosen")
            continue
        up = meshmod.upload_of(mdir, fp)
        if up is None:
            missing[name] = "enrolled, but has not uploaded its edits yet"
            say(f"  {name} ({m['name'] or 'unnamed'}): MISSING from this run -- nothing uploaded yet")
            continue
        nd = os.path.join(run, name)
        os.makedirs(nd)
        shutil.copyfile(up["path"], os.path.join(nd, "listener.db"))
        seal(os.path.join(nd, "listener.db"))
        # Its history is its own earlier uploads, never the merged copy it was
        # last sent: that holds tables and passage rows it never uploads, which
        # would read as rows it had removed [SPEC-STAR-050].
        hist = os.path.join(nd, "history")
        os.makedirs(hist)
        for f in sorted(os.listdir(up["uploads"])):
            if f != f"listener-{up['epoch']}.db":     # earlier uploads: what it held then
                shutil.copyfile(os.path.join(up["uploads"], f), os.path.join(hist, f))
        manifest["nodes"].append(dict(name=name, listener=os.path.join(nd, "listener.db"),
                                      taken_at=up["uploaded_at"], backups=hist,
                                      sent=sent_path(state["nodes"].get(name), "listener_sent"),
                                      sent_run=(state["nodes"].get(name) or {}).get("run")))
        baselines[name] = {"listener": os.path.join(nd, "listener.db"), "member": fp}
        say(f"  {name} ({m['name'] or 'unnamed'}): its upload of {up['uploaded_at']}, "
            f"clock {up['clock_offset_ms']:+d} ms, {up['rows']}")
        if want:
            not_asked[name] = "a phone uploads its edits and answers no request"
    for name, path in (("manifest.json", manifest), ("baselines.json", baselines),
                       ("missing.json", missing), ("old_players.json", old),
                       ("links.json", {"answers": link_answers, "not_asked": not_asked})):
        with open(os.path.join(run, name), "w", encoding="utf-8", newline="\n") as fh:
            json.dump(path, fh, indent=1, sort_keys=True)
    old_player_banner(old)
    say(f"RESULT snapshot: {len(baselines)} taken" + (f", MISSING {sorted(missing)}" if missing else "")
        + (f", OLD PLAYER(S) {sorted(old)}" if old else ""))
    return 0 if not missing else 3


# ------------------------------------------------------------ merge, review --
def rm(path):
    if os.path.isdir(path):
        shutil.rmtree(path, onerror=lambda f, p, e: (os.chmod(p, 0o644), f(p)))
    elif os.path.exists(path):
        os.chmod(path, 0o644)
        os.remove(path)


VOID_DROPS = "library.db"   # [SPEC-STAR-114]: the catalogue copies, the hub's and each node's


def void_merge(run):
    """[SPEC-STAR-114]: a merge made void by a verdict is kept beside the run,
    and with it goes everything made from it. Kept as what a person reads of
    it -- its report, items and integrity record, and the listener copies, a
    few tens of MB -- without its catalogue copies. Until 2026-11-17 each was
    kept whole: on 2026-11-16 a merge was 10.4 GB, of which every byte but
    23 MB was the hub's and six nodes' 1,486 MB copies of the catalogue, on a
    disk at 90%. Nothing reads a void merge's catalogue, and the run's own
    snapshot of the hub's makes it again."""
    m = os.path.join(run, "merge")
    if os.path.isdir(m):
        vd = os.path.join(run, "void")
        os.makedirs(vd, exist_ok=True)
        n = 1
        while os.path.exists(os.path.join(vd, f"merge-{n}")):
            n += 1
        dest = os.path.join(vd, f"merge-{n}")
        cats = [(os.path.relpath(os.path.join(d, f), m), os.path.getsize(os.path.join(d, f)))
                for d, _dirs, files in os.walk(m) for f in files if f.startswith(VOID_DROPS)]
        gc.collect()           # Windows will not move a folder holding a file something still has open
        try:
            os.replace(m, dest)
        except PermissionError:
            # Copied without the catalogues, so that a failed move costs no 10 GB copy.
            shutil.copytree(m, dest, ignore=shutil.ignore_patterns(VOID_DROPS + "*"))
            rm(m)
        for rel, _size in cats:
            rm(os.path.join(dest, rel))
        dropped, freed = len(cats), sum(size for _rel, size in cats)
        say(f"  the merge made void kept as void/merge-{n}: its report, items and listener copies; "
            f"{dropped} catalogue cop{'y' if dropped == 1 else 'ies'} dropped, "
            f"{freed / 1048576:.0f} MB [SPEC-STAR-114]")
    for f in ("patches", "SUMMARY.md", "distribute-plan.json", "proven.json", "rehearsal.json"):
        rm(os.path.join(run, f))


def weighed_in(plan, run_id):
    """[IMPL-UID-042]: each node's snapshot that run `run_id` merged, by when it was
    taken. A phone's is its upload, unchanged until it uploads again, so a later run
    can tell that it brings nothing the newest run had not already weighed."""
    m = read_json(os.path.join(at_root(plan["runs"]), run_id, "manifest.json")) or {}
    return {n["name"]: n.get("taken_at") for n in m.get("nodes", []) if n.get("taken_at")}


def merge(plan, run):
    if not os.path.exists(os.path.join(run, "manifest.json")):
        # [SPEC-NSH-092]: a snapshot that ended part way is still the newest run.
        raise SystemExit(f"{run} has no manifest.json: its snapshot did not finish, and there is nothing to "
                         "merge. Take a new snapshot")
    with open(os.path.join(run, "manifest.json"), encoding="utf-8") as fh:
        manifest = json.load(fh)
    void_merge(run)
    if manifest.get("newest_sent"):
        manifest["newest_sent"]["weighed"] = weighed_in(plan, manifest["newest_sent"]["run"])
    if os.path.exists(verdicts_path(run)):
        manifest["verdicts"] = verdicts_path(run)
    manifest["integrity"] = links_config(plan, run)
    return sm.run(manifest, os.path.join(run, "merge"))


def links_config(plan, run):
    """[SPEC-LNK-034]: what the merge needs to apply what was decided, and to say
    which nodes this run's commit carries it to. A run snapshotted before
    [SPEC070] has no answers: its findings are found, with nothing offered."""
    asked = read_json(os.path.join(run, "links.json")) or {}
    base = read_json(os.path.join(run, "baselines.json")) or {}
    missing = read_json(os.path.join(run, "missing.json")) or {}
    left = (read_json(os.path.join(run, "selected.json")) or {}).get("left_alone", [])
    carried = sorted(n for n, b in base.items() if "signed" in b and b.get("catalogue_in_step"))
    not_carried = {}
    for n in sorted(plan["nodes"]):
        if n not in carried:
            not_carried[n] = ("left alone" if n in left else "not reached" if n in missing
                              else "sent no catalogue patch in this run")
    return {"decisions": links_path(run), "answers": asked.get("answers", {}), "not_asked": asked.get("not_asked", {}),
            "carried_to": carried, "not_carried": not_carried}


def links_of(run):
    p = os.path.join(run, "merge", "integrity.json")
    if not os.path.exists(p):
        raise SystemExit(f"no merge in {run}: `merge` makes one")
    return read_json(p)


def links_stale(run):
    """[SPEC-LNK-030]: findings whose decision now does something other than what
    the merge did with it -- a remove or a repair given since, or taken back. A
    change between undecided and leave writes nothing either way, and is not."""
    p = os.path.join(run, "merge", "integrity.json")
    if not os.path.exists(p):
        return []
    ds = ci.load_decisions(links_path(run))
    quiet = {"undecided", "leave"}
    out = []
    for f in read_json(p)["findings"]:
        now_ = ci.effect(f, ds, f.get("offers", []))
        was = f.get("intended") or {"effect": f["effect"], "node": f.get("node")}
        if {now_["effect"], was["effect"]} <= quiet:
            continue
        if (now_["effect"], now_["node"]) != (was["effect"], was["node"]):
            out.append(f)
    return out


def decide_link(run, ident, value, by="cli"):
    """One decision, or `all` for every undecided finding [SPEC-LNK-060]. A
    decision already given is never replaced by `all`."""
    res = links_of(run)
    path = links_path(run)
    if ident == "all":
        if value not in ("leave", "remove"):
            raise SystemExit("`decide all` takes leave or remove: a repair names a node, one finding at a time")
        ds = ci.load_decisions(path)
        n = 0
        for f in res["findings"]:
            if f["id"] in ds or (value == "remove" and not f["removable"]):
                continue
            ci.decide(path, f, value, f.get("offers", []), by)
            n += 1
        return n
    f = next((f for f in res["findings"] if f["id"] == ident), None)
    if f is None:
        raise SystemExit(f"{ident} is not a finding of this merge: `integrity` lists them")
    ci.decide(path, f, value, f.get("offers", []), by)
    return 1


def links_summary(run):
    """[SPEC-LNK-024]: SUMMARY.md's lines -- the count, and every finding that
    is waiting on a person or held, named."""
    p = os.path.join(run, "merge", "integrity.json")
    res = read_json(p) if os.path.exists(p) else None
    if not res or not res["findings"]:
        return []
    fs = res["findings"]
    by = {}
    for f in fs:
        by.setdefault(f["effect"], []).append(f)
    L = [f"**Links to nothing [SPEC070]:** {len(fs)} finding(s), {sum(len(f['rows']) for f in fs)} row(s) -- "
         + ", ".join(f"{len(v)} {k}" for k, v in sorted(by.items())) + "."]
    if by.get("undecided"):
        L.append("Undecided ones are left as they are in this run; decide each on the Sync page, or with "
                 "`integrity` and `decide` [SPEC-LNK-060].")
    for f in by.get("held", []) + [f for f in fs if f.get("offers") and f["effect"] == "undecided"]:
        L.append(f"- `{f['id']}` {f['effect']}: {ci.words(f)}" + (f" -- {f['why']}" if f.get("why") else "")
                 + "".join(f"; **{o['node']} holds {len(o['keys'])}**" for o in f.get("offers", [])))
    applied = [f for f in fs if f["effect"] in ("remove", "repair", "repair-files")]
    if applied:
        L.append(f"Applied in this merge: {len(applied)}, carried to the hub and {', '.join(res['carried_to']) or 'no node'} "
                 "by the commit" + (f"; {', '.join(sorted(res['not_carried']))} at their next sync" if res.get("not_carried") else "")
                 + ".")
    if res.get("fetch"):
        L.append(f"**{len(res['fetch'])} file(s) to be copied to the hub at the commit** [SPEC-LNK-052].")
    return L + [""]


def show_links(run):
    res = links_of(run)
    for line in ci.report_lines(res)[2:]:
        say(line)
    st = links_stale(run)
    if st:
        say(f"  {len(st)} decision(s) the merge does not yet reflect: `patch` merges again")
    return 0


def fetch_links(plan, run):
    """[SPEC-LNK-052]: a node's files a repair brings, copied to the hub before
    the hub is patched. A copy that fails, or a file already at the place that is
    not the node's, stops the commit before any catalogue is patched; a file
    copied before it stays, uncatalogued, and the next commit finds it there."""
    res = read_json(os.path.join(run, "merge", "integrity.json")) or {}
    todo = res.get("fetch", [])
    for x in todo:
        host = (plan["nodes"].get(x["node"]) or {}).get("host")
        if not host:
            raise SystemExit(f"{x['src']} is to come from {x['node']}, which has no ssh host in the plan: "
                             "no catalogue patched")
        dest, size, sha = x["dest"], x.get("size_bytes"), x.get("sha256")
        if os.path.exists(dest):
            if (size is None or os.path.getsize(dest) == size) and (not sha or sha256(dest) == sha):
                say(f"  {dest}: already here")
                continue
            raise SystemExit(f"{dest} exists and is not {x['node']}'s {x['src']}: a file is never written over; "
                             "no catalogue patched")
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        part = dest + ".part"
        say(f"  {x['node']}:{x['src']} -> {dest} [SPEC-LNK-052]")
        with open(part, "wb") as fh:
            r = subprocess.run(fleet_ssh.ssh(host, f"cat -- {shq(x['src'])}"), stdout=fh,
                               stderr=subprocess.PIPE, timeout=3600)
        got = os.path.getsize(part)
        bad = (f"ssh exited {r.returncode}: {r.stderr.decode(errors='replace').strip()[:200]}" if r.returncode
               else f"{got} bytes, the node holds {size}" if size is not None and got != size
               else "its SHA-256 is not the node's" if sha and sha256(part) != sha else None)
        if bad:
            rm(part)
            raise SystemExit(f"copying {x['src']} from {x['node']} failed ({bad}): no catalogue patched")
        os.replace(part, dest)
    return len(todo)


def verdicts_path(run):
    return os.path.join(run, "verdicts.json")


def load_verdicts(run):
    if not os.path.exists(verdicts_path(run)):
        return {}
    with open(verdicts_path(run), encoding="utf-8") as fh:
        return json.load(fh)


def save_verdicts(run, verdicts):
    tmp = verdicts_path(run) + ".new"
    with open(tmp, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(verdicts, fh, indent=1, sort_keys=True)
    os.replace(tmp, verdicts_path(run))


def merge_items(run):
    p = os.path.join(run, "merge", "items.json")
    if not os.path.exists(p):
        raise SystemExit(f"no merge in {run}: `merge` makes one")
    with open(p, encoding="utf-8") as fh:
        return json.load(fh)


def verdict_node(x, v):
    """The node whose value a verdict takes for item `x`."""
    return x["default"] if v["verdict"] == "approved" else v["verdict"][6:]


def review(run):
    """[SPEC-STAR-116]: where each item of the run's merge stands. `pending`
    has no verdict; `stale` has one the merge does not yet reflect; `void` are
    verdicts naming no item of this merge."""
    items = merge_items(run)["items"]
    verdicts = load_verdicts(run)
    ids = {x["id"] for x in items}
    return dict(items=items, verdicts=verdicts,
                pending=[x for x in items if x["id"] not in verdicts],
                stale=[x for x in items if x["id"] in verdicts and verdict_node(x, verdicts[x["id"]]) != x["chosen"]],
                void=sorted(set(verdicts) - ids))


def give_verdict(run, ident, value, by="item"):
    """[SPEC-STAR-114]: `approved`, or `chose:<node>` naming one of the item's candidates."""
    items = {x["id"]: x for x in merge_items(run)["items"]}
    if ident not in items:
        raise SystemExit(f"{ident} is not an item of this merge")
    x = items[ident]
    if value != "approved" and not (value.startswith("chose:") and value[6:] in {c["node"] for c in x["candidates"]}):
        raise SystemExit(f"a verdict is `approved` or `chose:NODE`, NODE one of "
                         f"{[c['node'] for c in x['candidates']]}: {value!r} is neither")
    v = load_verdicts(run)
    v[ident] = {"verdict": value, "at": now().isoformat(), "by": by}
    save_verdicts(run, v)
    return x


def approve_all(run, by="approve-all"):
    """[SPEC-STAR-118]: every item still without a verdict takes its default,
    the most recent change, and says it was approved in bulk. A verdict a
    person has given is never replaced."""
    rv = review(run)
    v = load_verdicts(run)
    for x in rv["pending"]:
        v[x["id"]] = {"verdict": "approved", "at": now().isoformat(), "by": by}
    save_verdicts(run, v)
    kinds = {}
    for x in rv["pending"]:
        kinds[x["kind"]] = kinds.get(x["kind"], 0) + 1
    return kinds


def show_items(run):
    rv = review(run)
    say(f"run {os.path.basename(run)}: {len(rv['items'])} item(s), {len(rv['pending'])} without a verdict, "
        f"{len(rv['stale'])} awaiting a new merge, {len(rv['void'])} void verdict(s)")
    for x in rv["items"]:
        v = rv["verdicts"].get(x["id"])
        col = f".{x['column']}" if x.get("column") else ""
        say(f"  {x['id']} {x['kind']:14} {x['table']} {sm.shown(x['key'])}{col}: default {x['default']}"
            + (f" -> {v['verdict']} ({v['by']})" if v else " -- NO VERDICT"))
        for c in x["candidates"]:
            say(f"      {c['node']:15} {c['stamp'] or ''}  "
                + ("removed" if c["value"] is None else json.dumps(sm.shown(c["value"]), default=str)[:160]))
    prop = merge_items(run).get("propagated", {})
    if prop:
        say("  carried without question: " + ", ".join(f"{t} {n}" for t, n in sorted(prop.items())))
    return 0


def gate(run, names):
    """[SPEC-STAR-116]: no commit until every item has a verdict the merge
    reflects, the patches are proven and each node has been rehearsed clean."""
    problems = gate_problems(run, names)
    if problems:
        raise SystemExit("refusing to commit [SPEC-STAR-116]:\n  " + "\n  ".join(problems))


def gate_problems(run, names):
    """What stands between this run and a commit, in words; empty when nothing does."""
    problems = []
    try:
        rv = review(run)
    except SystemExit as err:
        return [str(err)]
    if rv["pending"]:
        problems.append(f"{len(rv['pending'])} item(s) have no verdict: `items`, then `verdict` or `approve-all`")
    if rv["stale"]:
        problems.append(f"{len(rv['stale'])} verdict(s) change an outcome the merge does not reflect: `patch` merges again")
    ls = links_stale(run)
    if ls:
        problems.append(f"{len(ls)} decision(s) about links to nothing the merge does not reflect: `patch` merges again "
                        "[SPEC-LNK-030]")
    pr = os.path.join(run, "proven.json")
    if not os.path.exists(pr) or not json.load(open(pr, encoding="utf-8")).get("ok"):
        problems.append("the patches are not proven: run `patch`")
    rh = os.path.join(run, "rehearsal.json")
    done = json.load(open(rh, encoding="utf-8")) if os.path.exists(rh) else {}
    for name in names:
        if done.get(name) != 0:
            problems.append(f"{name} has no clean rehearsal: run `rehearse {name}`")
    return problems


# ------------------------------------------------------------ merge, patch --
def targets(plan, run, name):
    m = os.path.join(run, "merge")
    d = m if name == plan["hub"]["name"] else os.path.join(m, "nodes", name)
    return {"listener": os.path.join(d, "listener.db"), "library": os.path.join(d, "library.db")}


def prove(base, patch, target):
    """baseline + patch == target, every table, before the patch leaves here."""
    with tempfile.TemporaryDirectory() as t:
        copy = os.path.join(t, "proof.db")
        shutil.copyfile(base, copy)
        os.chmod(copy, 0o644)
        with contextlib.redirect_stdout(io.StringIO()):
            rc = sp.apply(copy, patch, commit=True)
        return rc == 0 and quiet_prints(copy) == quiet_prints(target)


def write_json(path, obj):
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(obj, fh, separators=(",", ":"), sort_keys=True)


def signed_tables(base):
    """The shared tables a player's listener patch may name, and those held
    back from it. A table the merge marks `newer` is one an older player
    neither sends nor accepts: its own list of allowed tables refuses a patch
    naming any other, whole. So a node whose snapshot holds no such table is
    sent none of it, and that is said [SPEC-LYR-200], [GDE-DEP-060]. A current
    player makes the table when it starts, and always sends it."""
    c = sp.open_ro(base)
    try:
        there = sp.tables_of(c)
    finally:
        c.close()
    held_back = [t for t in SIGNED_TABLES if sm.TABLES[t].get("newer") and t not in there]
    return [t for t in SIGNED_TABLES if t not in held_back], held_back


def values_patch(base, target):
    """A player's listener patch [SPEC-NSH-070]: the shared tables as values,
    proven here -- the member rule applied to a copy of what it sent must give
    the merge's shared tables -- before it is offered. Returns the patch,
    whether it was proven, and the tables held back from an older player."""
    tables, held_back = signed_tables(base)
    p = sp.make_values(base, target, tables=tables)
    with tempfile.TemporaryDirectory() as t:
        copy = os.path.join(t, "proof.db")
        shutil.copyfile(base, copy)
        os.chmod(copy, 0o644)
        sp.apply_member(copy, p, set(tables))
        good = sp.make_values(copy, target, tables=tables)["tables"] == []
    return p, good, held_back


RETIRE_FILE = "retire.json"


def retire_lines(plan, b, t, name, pd) -> list[str]:
    """`[SPEC-RTF-020]` The files the hub retired that this run leaves `name`
    no row for, written to `retire.json` for its commit to move, and said: each
    whose replacement it will not hold `[SPEC-RTF-050]`. A player that cannot
    move them is sent none, and the files are named for a person, loudly
    `[SPEC-RTF-060]`."""
    hub_lib = at_root(plan["hub"]["library"])
    entries = retired.retire_entries(hub_lib, b["library"], t["library"], retired.settled_on(hub_lib, name))
    if not entries:
        return []
    lacking = sorted({posixpath.dirname(e["rel_path"]) for e in entries if not e["replacement_here"]})
    out = []
    if (b.get("retire_files", 0) or 0) >= RETIRE_FILES_NEEDED:
        write_json(os.path.join(pd, RETIRE_FILE), {"files": entries})
        out.append(f"- retired files to move to its own `_Retired`: {len(entries)}, in "
                   + ", ".join(f"`{a}`" for a in sorted({posixpath.dirname(e['rel_path']) for e in entries}))
                   + " [SPEC-RTF-020]")
    else:
        out.append(f"- **OLD PLAYER: {len(entries)} retired file(s) left on its disk** -- this build cannot move them "
                   "[SPEC-RTF-060]:")
        out += [f"  - `{e['path']}`" for e in entries][:25]
        say(f"  {name}: OLD PLAYER -- {len(entries)} retired file(s) left on its disk [SPEC-RTF-060]")
    out += [f"- **no copy of `{a}` there once this lands**: Send what's missing first [SPEC-RTF-050]" for a in lacking]
    return out


def patch(plan, run):
    rv = review(run)
    ls = links_stale(run)
    if rv["stale"] or ls:
        say(f"  {len(rv['stale'])} verdict(s) and {len(ls)} decision(s) about links to nothing change an outcome: "
            "merging again")
        if merge(plan, run):
            return 1
    with open(os.path.join(run, "baselines.json"), encoding="utf-8") as fh:
        baselines = json.load(fh)
    for f in ("proven.json", "rehearsal.json"):
        rm(os.path.join(run, f))
    rv = review(run)
    summary = ["# Sync summary", "", f"Run `{os.path.basename(run)}`. Read this and `merge/report.md` "
               "before `commit` [SPEC-STAR-070].", ""]
    summary += [f"**Items for a verdict:** {len(rv['items'])}, {len(rv['pending'])} without one "
                "[SPEC-STAR-116].", ""]
    summary += links_summary(run)
    old = read_json(os.path.join(run, "old_players.json")) or {}
    if old:
        summary += ["**WARNING -- OLD PLAYER" + ("S" if len(old) > 1 else "") + ": " + ", ".join(sorted(old))
                    + ".** Their listener edits sync as usual. Their catalogue is sent no patch until they "
                    "run a current build [SPEC-NKP-075].", ""]
    left = (read_json(os.path.join(run, "selected.json")) or {}).get("left_alone", [])
    if left:
        summary += ["**Left alone, as chosen** -- not read, not written, not started: " + ", ".join(left)
                    + " [SPEC-STAR-130].", ""]
    with open(os.path.join(run, "missing.json"), encoding="utf-8") as fh:
        missing = json.load(fh)
    if missing:
        summary += ["**Missing from this run** -- they receive nothing until the next:", ""]
        summary += [f"- {n}: {why}" for n, why in sorted(missing.items())] + [""]
    ok = True
    members, signed = {}, {}
    hub = plan["hub"]["name"]
    for name in sorted(baselines):
        b = baselines[name]
        pd = os.path.join(run, "patches", name)
        os.makedirs(pd, exist_ok=True)
        t = targets(plan, run, name)
        summary += [f"## {name}", ""]
        if b.get("integrity") is not None:
            # [GDE-INT-145]: every file the node found not whole, named.
            ic = b["integrity"]
            summary.append(f"- its own files: {integrity_words(ic)}")
            summary += [f"  - **{x['outcome']}**: `{x.get('path') or x['audio_md5']}`"
                        for x in not_whole(ic) + retagged(ic)][:25]
        if "member" in b:
            good, line = member_patch(b["listener"], t["listener"], os.path.join(pd, "member.patch.json"))
            ok = ok and good
            summary += [line, ""]
            members[name] = b["member"]
            say(f"  {name} {line[2:]}")
        elif "signed" in b:
            lis, good, held_back = values_patch(b["listener"], t["listener"])
            ok = ok and good
            write_json(os.path.join(pd, "listener.values.json"), lis)
            rows = {e["name"]: len(e["rows"]) for e in lis["tables"]}
            summary.append("- shared edits: " + (", ".join(f"`{k}` {v}" for k, v in sorted(rows.items())) or "nothing to send")
                           + ("" if good else " -- **NOT PROVEN: do not commit**"))
            if held_back:
                # [SPEC-LYR-200]: an older player, which would refuse the whole
                # patch for naming a table it does not know.
                words = ", ".join(f"`{x}`" for x in held_back)
                summary.append(f"- **not sent: {words}** -- this node's player is older than the table, "
                               "and receives it once a current player is deployed there")
                say(f"  {name}: NOT SENT {', '.join(held_back)}: its player is older than the table")
            cat, unsupported, parts = None, None, None
            for old in os.listdir(pd):                # nothing of an earlier patch lingers
                if old.startswith("catalogue.") or old == RETIRE_FILE:
                    os.remove(os.path.join(pd, old))
            summary += retire_lines(plan, b, t, name, pd)
            if b.get("catalogue_in_step"):
                # The tables that hold ids, named by what identifies them everywhere
                # [SPEC-NKP-075]: a file by its audio_md5, a passage by its uid alone
                # [IMPL-UID-080]. A player that cannot take that is sent no catalogue,
                # and said so. Until Stage D one older than natural keys was sent the
                # strict patch keyed by the hub's own ids, which reached only a catalogue
                # numbered as the hub's; and one without passage uids, passages by span.
                # No node runs either.
                if ((b.get("natural_keys", 0) or 0) < NATURAL_KEYS_NEEDED
                        or (b.get("passage_uids", 0) or 0) < PASSAGE_UIDS_NEEDED):
                    unsupported = ("its player is older than the patch that names a passage by its uid, "
                                   "and is sent no other: deploy a current build [IMPL-UID-080]")
                else:
                    try:
                        cat = sp.make_values(b["library"], t["library"], exclude=SIGNED_EXCLUDE, natural=True,
                                             omit=SIGNED_OMIT, own=NODE_OWN, node_indexes=b.get("catalogue_indexes"))
                    except sp.NaturalUnsupported as err:
                        unsupported = f"the hub cannot name what changed: {err} [SPEC-NKP-080]"
            if cat is not None:
                size = json_size(cat)
                if size > CATALOGUE_PATCH_MAX:
                    # A Pi has little memory to parse a request in, and the player's own limit is 64 MB. The first
                    # patch after a long gap is mostly cover art, so it goes in parts, staged on the node and
                    # committed there in one transaction [SPEC-NKP-920].
                    try:
                        if size > CATALOGUE_TOTAL_MAX:
                            raise PartsUnsupported(f"the patch is {size / 1048576:.0f} MB, more than the "
                                                   f"{CATALOGUE_TOTAL_MAX >> 30} GB that will be sent")
                        parts = split_catalogue(cat)
                    except PartsUnsupported as err:
                        unsupported = f"the patch is {size / 1048576:.0f} MB and cannot be sent in parts: {err} [SPEC-NKP-930]"
                        cat = None
            if cat is not None and parts is not None:
                man = write_parts(pd, parts)
                crow = table_rows(cat)
                summary.append("- catalogue: " + ", ".join(f"`{k}` {v}" for k, v in sorted(crow.items()))
                               + natural_words(cat)
                               + f", {size / 1048576:.0f} MB in {man['of']} parts, staged on the node and committed there in one "
                                 "transaction [SPEC-NKP-920] (proven by the player's own rehearsal, strictly)")
            elif cat is not None:
                write_json(os.path.join(pd, "catalogue.values.json"), cat)
                crow = table_rows(cat)
                summary.append("- catalogue: " + (", ".join(f"`{k}` {v}" for k, v in sorted(crow.items())) or "nothing to send")
                               + natural_words(cat)
                               + " (proven by the player's own rehearsal, strictly)")
            elif unsupported:
                summary.append(f"- catalogue: **none sent** -- {unsupported}")
                say(f"  {name}: NO CATALOGUE PATCH -- {unsupported}")
            else:
                cs = b.get("catalogue") or {"state": "no-copy"}
                why = b.get("catalogue_blocked") or catalogue_words(cs)
                summary.append(f"- catalogue: **none sent** -- {why} [SPEC-STAR-940]")
            say(f"  {name}: {sum(rows.values())} shared row(s), {'proven' if good else 'NOT PROVEN'}")
            signed[name] = b["signed"]
        else:                                    # the hub, whose pair is here
            for half in ("listener", "library"):
                out = os.path.join(pd, f"{half}.patch.json")
                with contextlib.redirect_stdout(io.StringIO()):
                    sp.make(b[half], t[half], out)
                with open(out, encoding="utf-8") as fh:
                    p = json.load(fh)
                rows = {e["name"]: len(e["rows"]) for e in p["tables"]}
                if not p["tables"]:
                    summary.append(f"- {half}: nothing to send")
                    continue
                good = prove(b[half], out, t[half])
                ok = ok and good
                summary.append(f"- {half}: " + ", ".join(f"`{k}` {v}" for k, v in sorted(rows.items()))
                               + ("" if good else " -- **NOT PROVEN: do not commit**"))
                say(f"  {name} {half}: {sum(rows.values())} row(s), {'proven' if good else 'NOT PROVEN'}")
        summary.append("")
    # [SPEC-PNM-050]: the hub's last names check, as one line. Paths are no part
    # of a round, so it decides nothing here (the maintainer's choice, 2026-12-13);
    # reading it can never fail the round.
    try:
        import check_names  # noqa: E402
        summary += ["**Names:** " + check_names.summary_line(at_root(plan["hub"]["library"])), ""]
    except Exception as e:  # noqa: BLE001
        summary += [f"**Names:** the last check could not be read ({type(e).__name__}: {e})", ""]
    with open(os.path.join(run, "SUMMARY.md"), "w", encoding="utf-8", newline="\n") as fh:
        fh.write("\n".join(summary) + "\n")
    write_json(os.path.join(run, "proven.json"), {"ok": ok, "at": now().isoformat()})
    dplan = {"hub": hub, "signed": signed, "members": members, "prune": plan.get("prune")}
    with open(os.path.join(run, "distribute-plan.json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(dplan, fh, indent=1, sort_keys=True)
    say(f"RESULT patch: {'every patch proven' if ok else 'a patch is NOT PROVEN'}; read {run}/SUMMARY.md")
    return 0 if ok else 1


def member_patch(base, target, out):
    """A member's patch [SPEC-MTR-030]: the shared tables only, as values, and
    proven here -- the phone's own rule applied to a copy of what it uploaded
    must give the merge's shared tables -- before it is offered. With them, the
    tables a phone receives and never authors [SPEC-LYR-215], to a phone whose
    upload says it can take them."""
    tables = meshmod.SHARED + meshmod.RECEIVED
    p = sp.make_member(base, target, tables, received=meshmod.RECEIVED)
    with open(out, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(p, fh, separators=(",", ":"), sort_keys=True)
    rows = {e["name"]: len(e["rows"]) for e in p["tables"]}
    if not rows:
        return True, "- shared edits: nothing to send"
    with tempfile.TemporaryDirectory() as t:
        copy = os.path.join(t, "proof.db")
        shutil.copyfile(base, copy)
        os.chmod(copy, 0o644)
        sp.apply_member(copy, p, tables)
        good = sp.make_member(copy, target, tables, received=meshmod.RECEIVED)["tables"] == []
    return good, ("- shared edits: " + ", ".join(f"`{t}` {k}" for t, k in sorted(rows.items()))
                  + ("" if good else " -- **NOT PROVEN: do not commit**"))


def member_offer(plan, run, name, fp, commit):
    """[REQ-AND-330]: a member is not reached from here. Its patch waits in
    its outbox on the members' channel until it fetches it."""
    say(f"== {name} (a phone, by its next contact) -- {'COMMIT' if commit else 'rehearsal'}")
    with open(os.path.join(run, "patches", name, "member.patch.json"), encoding="utf-8") as fh:
        p = json.load(fh)
    n = sum(len(e["rows"]) for e in p["tables"])
    if not commit:
        say(f"RESULT {name}: {n} row(s) to offer; checked by the phone's own rule when it applies them")
        return 0
    meshmod.put_outbox(meshmod.mesh_dir(at_root(plan["hub"]["library"])), fp, stamp_of(run), p)
    say(f"RESULT {name}: OFFERED -- {n} row(s) wait for it on the members' channel")
    return 0


def stamp_of(run):
    return os.path.basename(os.path.normpath(run))


# ----------------------------------------------------------- a player, signed --
def read_json(path):
    if not os.path.isfile(path):
        return None
    with open(path, encoding="utf-8") as fh:
        return json.load(fh)


def has_rows(p):
    return bool(p and p.get("tables"))


def retire_words(answer, sent: int) -> str:
    """`[SPEC-RTF-030]` A node's answer about the files it was told to retire,
    in words: every outcome counted, and a node that said nothing said so --
    no answer is not "none moved"."""
    if not answer:
        return f"NO ANSWER about the {sent} sent: this player said nothing of them"
    counts: dict[str, int] = {}
    for f in answer.get("files") or []:
        counts[f.get("outcome") or "?"] = counts.get(f.get("outcome") or "?", 0) + 1
    words = ", ".join(f"{n} {k}" for k, n in sorted(counts.items())) or "none"
    told = sum(counts.values())
    return words + ("" if told == sent else f" -- {sent} sent, {told} answered")


HOLD_BYTES = 1 << 20   # [PI3-AIM-170]: a step carrying this much or more holds the node's playback
HOLD_SECS = 600        # a hold's own life, renewed while the step runs, as the Export page's Send's is [PI3-AIM-177]


def step_bytes(pd, parts):
    """What one node's rehearsal or commit carries, in bytes of the patches as written:
    a catalogue in parts by its manifest's total, which a commit may find staged already
    and so not send -- held all the same, since the step applies it while it runs."""
    total = (parts or {}).get("total_bytes", 0) or 0
    for f in ("catalogue.values.json", "listener.values.json"):
        p = os.path.join(pd, f)
        if os.path.exists(p):
            total += os.path.getsize(p)
    return total


def player_step(plan, run, name, player, commit):
    """[SPEC-STAR-100]: one player's rehearsal or commit, by signed request.
    The player applies its own patch, and is not stopped."""
    mdir = mesh_of(plan)
    pd = os.path.join(run, "patches", name)
    lis = read_json(os.path.join(pd, "listener.values.json"))
    cat = read_json(os.path.join(pd, "catalogue.values.json"))
    parts = read_json(os.path.join(pd, "catalogue.parts.json"))
    retire = (read_json(os.path.join(pd, RETIRE_FILE)) or {}).get("files") or []
    say(f"== {name} (signed) -- {'COMMIT' if commit else 'rehearsal: nothing is kept'}")
    if player is None:
        say(f"RESULT {name}: REFUSED -- its player did not answer the members' query")
        return 1
    if not has_rows(lis) and not has_rows(cat) and not parts and not retire:
        say(f"RESULT {name}: nothing to send")
        return 0
    # [PI3-AIM-170]: a step that carries a megabyte or more holds the node's playback
    # while it runs, renewed for as long as it takes [PI3-AIM-177]. Rows alone are a few
    # kilobytes, and are sent without. Until 2026-11-17 only a catalogue in parts was
    # held, for a fixed hour with no renewal: a whole patch of up to 16 MB went to a
    # shared radio with no hold at all -- 10.7 MB to every node in run 20261115T1348Z --
    # and a step longer than the player's one-hour cap lost its hold part way.
    sending = step_bytes(pd, parts)
    hold = (transfer_hold.held(player["address"], player.get("web_port", transfer_hold.LEMPI_DEFAULT_PORT),
                               say=say, seconds=HOLD_SECS, renew=True)
            if sending >= HOLD_BYTES else contextlib.nullcontext())
    # [SPEC-NSH-032]: a commit whose answer is lost is asked again, of a node that says it
    # answers one asked again -- given what it answered the first time, or, still applying
    # it, waiting for it first. Of an older build, never.
    said = (read_json(os.path.join(run, "baselines.json")) or {}).get(name, {})
    again = (said.get("commit_again", 0) or 0) >= COMMIT_AGAIN_NEEDED
    # [SPEC-NSH-096]: its patches and parts gzipped, to a node that says it reads them so;
    # to an older build as they are, and said where it matters.
    gz = (said.get("gzip_requests", 0) or 0) >= GZIP_REQUESTS_NEEDED
    if sending >= HOLD_BYTES:
        say(f"  {name}: {sending / 1048576:.1f} MB of patches, sent "
            + ("gzipped [SPEC-NSH-096]" if gz else "as they are: this build does not say it reads a request gzipped"))
    try:
        with hold:
            extra = None
            if parts:
                sent = stage_parts(plan, run, name, player, parts, pd, gz=gz)
                extra = {"catalogue_parts": {"of": parts["of"], "sha256": [p["sha256"] for p in parts["parts"]]}}
                if sent is None:
                    say(f"  {name}: this run is committed there already, its parts consumed: nothing staged, "
                        "and the commit is asked for its answer [SPEC-NSH-032]")
                else:
                    say(f"  {name}: the catalogue's {parts['of']} parts are staged ({sent} sent now, "
                        f"{parts['of'] - sent} already there)")
            if retire:
                # [SPEC-RTF-020]: moved by the node after its catalogue lands, never sent to a
                # player that did not say it can (`retire_lines`).
                extra = dict(extra or {}, retire=retire)
            got = meshmod.sync_step(mdir, player, "commit" if commit else "rehearse", stamp_of(run),
                                    cat if has_rows(cat) else None, lis if has_rows(lis) else None,
                                    timeout=3600.0 if parts else 600.0, extra=extra, again=commit and again, gz=gz)
    except NODE_FAULTS as err:
        say(f"RESULT {name}: REFUSED -- {type(err).__name__}: {err}")
        return 1
    if got.get("committed_earlier"):
        say(f"  {name}: this run was committed there earlier, and its answer lost on the way back: "
            f"the node's own record of it follows [SPEC-NSH-032]")
    if got.get("finished"):
        say(f"  {name}: {got['finished']} [SPEC-NSH-082]")
    if retire:
        said = retire_words(got.get("retire"), len(retire))
        say(f"  {name}: retired files: {said}")
        if commit:
            try:
                retired.record_answers(at_root(plan["hub"]["library"]), name, stamp_of(run),
                                       (got.get("retire") or {}).get("files") or [])
            except OSError as err:
                say(f"  {name}: NOT RECORDED in sync/retired.json: {err} -- the next run asks about these files again")
    kept = (got.get("listener") or {}).get("kept", 0)
    note = f"; {kept} row(s) it had changed since its snapshot were kept, and travel next time" if kept else ""
    warn = got.get("warning")
    say(f"RESULT {name}: " + (f"COMMITTED {got}" if commit else f"rehearsal CLEAN {got}") + note
        + (f"; WARNING {warn}" if warn else ""))
    return 0


# ---------------------------------------------------------- the hub, here --
_INTERPRETERS = ("python", "pythonw", "py")


def hub_writers(procs, me, excuse=None):
    """Which of `procs` -- `(pid, parent_pid, name, command_line)` -- can write
    the hub's pair: a Python running `console.py`, or a `lempi` player
    [SPEC-STAR-127]. A shell or launcher whose command line merely *names*
    `console.py` cannot, and is not counted. `excuse` is the pid of a console
    that has paused its player and will reload it [SPEC-STAR-126]: it, the
    chain of processes that launched it, and the co-resident `lempi` are not
    counted; any other still is.

    Until 2026-10-14 every process whose command line matched counted. The
    console the Sync page runs from had been started by an agent's Git Bash
    shell, `bash -c "... python tools/console.py ..."`, which waits on it for
    as long as it runs -- so from 2026-10-07 every hub commit refused with
    "process(es) ['16752'] may be using the hub's pair", naming that shell."""
    parent = {pid: ppid for pid, ppid, _n, _c in procs}
    excused = set()
    if excuse:
        p = int(excuse)
        while p and p not in excused:
            excused.add(p)
            p = parent.get(p)
    found = []
    for pid, _ppid, name, cmd in procs:
        if pid == me or pid in excused:
            continue
        stem = os.path.splitext((name or "").lower())[0]
        if stem.startswith("lempi"):
            if excuse:
                continue
        elif not (stem in _INTERPRETERS and re.search(r"console\.py\b", cmd or "")):
            continue
        found.append(str(pid))
    return found


def console_running(excuse=None):
    """The Vipunen console writes to the hub's pair, and so does a player beside
    it; neither must be running while the hub is patched (`hub_writers`).
    None when this cannot be told -- said so."""
    try:
        r = subprocess.run(["powershell", "-NoProfile", "-Command",
                            "Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name, "
                            "CommandLine | ConvertTo-Json -Compress"],
                           capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=60)
        rows = json.loads(r.stdout or "null")
    except (OSError, subprocess.SubprocessError, ValueError):
        return None
    if not rows:
        return None
    rows = rows if isinstance(rows, list) else [rows]
    procs = [(int(p["ProcessId"]), int(p.get("ParentProcessId") or 0), p.get("Name") or "", p.get("CommandLine") or "")
             for p in rows if p.get("ProcessId") is not None]
    return hub_writers(procs, os.getpid(), excuse)


def hub_apply(plan, run, commit, excuse=None):
    hub = plan["hub"]
    pd = os.path.join(run, "patches", hub["name"])
    halves = [h for h in ("listener", "library") if sd.patch_rows(os.path.join(pd, f"{h}.patch.json"))]
    say(f"== {hub['name']} (here) -- {'COMMIT' if commit else 'rehearsal'}")
    if not halves:
        say(f"RESULT {hub['name']}: nothing to send")
        return 0
    if not commit:
        rc = 0
        for h in halves:
            rc |= sp.check(at_root(hub[h]), os.path.join(pd, f"{h}.patch.json"))
        say(f"RESULT {hub['name']}: rehearsal {'CLEAN' if rc == 0 else 'NOT CLEAN'}")
        return rc
    busy = console_running(excuse)
    if busy is None:
        raise SystemExit("cannot tell whether the Vipunen console is running: refusing to patch the hub")
    if busy:
        raise SystemExit(f"process(es) {busy} may be using the hub's pair: close the console first")
    if excuse:
        say(f"  run from the console (pid {excuse}), which has paused its player [SPEC-STAR-126]")
    bk = os.path.join(at_root(plan["backups"]["dir"]), f"pre-sync-{stamp_of(run)}")
    if os.path.exists(bk):
        raise SystemExit(f"{bk} exists: a backup is never written over")
    for h in halves:
        local_backup(at_root(hub[h]), os.path.join(bk, f"{h}.db"))
    say(f"  the hub's pair before this sync: {bk}")
    for h in halves:
        if sp.apply(at_root(hub[h]), os.path.join(pd, f"{h}.patch.json"), commit=False):
            raise SystemExit(f"the hub's {h} patch does not rehearse cleanly; nothing written")
    landed = []
    for h in halves:
        if sp.apply(at_root(hub[h]), os.path.join(pd, f"{h}.patch.json"), commit=True):
            for done in landed:
                sp.restore(os.path.join(bk, f"{done}.db"), at_root(hub[done]))
            raise SystemExit(f"the hub's {h} patch failed; {landed or 'nothing'} restored")
        landed.append(h)
    ok = True
    for h in ("listener", "library"):
        got = {l.split()[0]: l for l in quiet_prints(at_root(hub[h])).splitlines()}
        want = {l.split()[0]: l for l in quiet_prints(targets(plan, run, hub["name"])[h]).splitlines()}
        bad = [t for t in want if got.get(t) != want[t] and not (h == "listener" and t in sd.OWN)]
        if bad and h not in halves:
            # No patch for this half, so its target is the hub's own as the
            # snapshot found it, and a difference can only be the hub edited
            # since -- a catalogue change made while the sync ran. Kept, and
            # sent with the next run. Until 2026-11-01 this failed the commit:
            # a recording swap made on the hub 3 minutes after the snapshot
            # read as `DIFFERS ['flavor', 'passage_recordings']`, on a commit
            # that had landed everywhere.
            say(f"  {h}: no patch for it; {bad} changed here since the snapshot, and were kept "
                "-- the next sync sends them")
            continue
        if bad and h in halves:
            # As on a node: changed here since the snapshot, in rows the
            # patch never named, is kept and reported, not a failure.
            # [SPEC-STAR-129]: decided on the counts themselves. Until 2026-11-17
            # it was decided by " 0 to apply" in the check's printed line, which a
            # check that found rows changed since the commit printed too, and the
            # commit read "verified" with a row not at its target.
            n = sp.tally(at_root(hub[h]), os.path.join(pd, f"{h}.patch.json"))
            if n["apply"] == 0 and n["conflict"] == 0:
                say(f"  {h}: every row the patch names holds its target ({n['already']}); {bad} changed here "
                    "since the snapshot, and were kept")
                continue
            say(f"  {h}: of the rows the patch names, {n['apply']} not at their target and {n['conflict']} "
                f"changed since, read again after the commit -- not verified")
        ok = ok and not bad
        say(f"  {h}: " + ("every governed table identical to the target" if not bad else f"DIFFERS {bad}"))
    if ok and plan.get("prune"):
        parent, keep = os.path.dirname(bk), plan["prune"]["keep"]
        mine = sorted(d for d in os.listdir(parent) if d.startswith("pre-sync-"))
        for old in mine[:-keep]:
            shutil.rmtree(os.path.join(parent, old), onerror=lambda f, p, e: (os.chmod(p, 0o644), f(p)))
            say(f"  pruned {old}")
    say(f"RESULT {hub['name']}: {'COMMITTED and verified' if ok else 'COMMITTED but a table DIFFERS'}")
    return 0 if ok else 1


def one_node(name, step):
    """[SPEC-NSH-092]: one node's step in a stage. A fault in handling it is that node
    refused, said with its kind, and the stage goes on to the next node. Until
    2026-11-16 an exception from one node's step stopped every node after it."""
    try:
        return step()
    except NODE_FAULTS as err:
        say(f"RESULT {name}: REFUSED -- {type(err).__name__}: {err} [SPEC-NSH-092]")
        return 1


def distribute(plan, run, names, commit, excuse=None, bulk=False):
    with open(os.path.join(run, "distribute-plan.json"), encoding="utf-8") as fh:
        dplan = json.load(fh)
    hub = plan["hub"]["name"]
    signed, members = dplan.get("signed", {}), dplan.get("members", {})
    names = [hub] + [n for n in (names or sorted(signed) + sorted(members)) if n != hub]
    if len(names) < 2:
        raise SystemExit("no node chosen: the hub always takes part, but a run needs at least one other node")
    old_player_banner({n: w for n, w in (read_json(os.path.join(run, "old_players.json")) or {}).items() if n in names})
    if commit:
        if bulk:
            kinds = approve_all(run)
            say("  approve-all: " + (", ".join(f"{n} {k}" for k, n in sorted(kinds.items())) or "no item was waiting"))
        gate(run, names)
        n = fetch_links(plan, run)
        if n:
            say(f"  {n} file(s) a repair brings are on the hub [SPEC-LNK-052]")
    state = load_state(plan) if commit else None
    taken = {n["name"]: n.get("taken_at") for n in (read_json(os.path.join(run, "manifest.json")) or {}).get("nodes", [])}
    done = read_json(os.path.join(run, "rehearsal.json")) or {}
    started = {}
    worst = 0
    try:
        up = players_up(plan, [n for n in names if n in signed], started) if any(n in signed for n in names) else {}
        for name in names:
            earlier = None
            if name == hub and commit and (state.get("hub") or {}).get("run") == stamp_of(run):
                # [SPEC-NSH-094]: the hub goes first in every commit, so a commit tried again
                # for the nodes it missed met the hub's own `pre-sync-` backup, refused, and
                # ended before any node was reached (until 2026-11-16). The hub's state
                # names this run only once its commit landed and was verified.
                earlier = state["hub"]
                say(f"== {hub} (here) -- COMMIT")
                say(f"RESULT {hub}: COMMITTED earlier in this run, at {earlier.get('at')}; not applied again")
                rc = 0
            elif name == hub:
                rc = hub_apply(plan, run, commit, excuse)
            elif name in members:
                rc = one_node(name, lambda n=name: member_offer(plan, run, n, members[n], commit))
            elif name in signed:
                rc = one_node(name, lambda n=name: player_step(plan, run, n, up.get(n), commit))
            else:
                say(f"RESULT {name}: not in this run")
                rc = 1
            if not commit:
                done[name] = rc
            if commit and rc == 0 and earlier is None:
                t = targets(plan, run, name)
                old = state["nodes"].get(name, {}) if name != hub else state.get("hub", {})
                lib_sent = old.get("library_sent")
                pdn = os.path.join(run, "patches", name)
                if name == hub or (name in signed and (os.path.exists(os.path.join(pdn, "catalogue.values.json"))
                                                       or os.path.exists(os.path.join(pdn, "catalogue.parts.json")))):
                    lib_sent = os.path.relpath(t["library"], ROOT)
                # [SPEC-STAR-050]: `at` is when the commit landed; `snapshot_at`, when
                # the run took this node's snapshot -- the moment the copy sent describes.
                entry = {"listener_sent": os.path.relpath(t["listener"], ROOT), "library_sent": lib_sent,
                         "at": now().isoformat(), "snapshot_at": taken.get(name), "run": stamp_of(run)}
                if name == hub:
                    state["hub"] = entry
                    lp = os.path.join(run, "merge", "integrity.json")
                    if os.path.exists(lp):
                        ci.mark_committed(links_path(run), read_json(lp)["findings"], stamp_of(run))
                else:
                    state["nodes"][name] = entry
                save_state(plan, state)
            worst = max(worst, rc)
    finally:
        stop_started(plan, started)
        if not commit:
            write_json(os.path.join(run, "rehearsal.json"), done)
    # Whatever the commit's outcome: what it did send is in state.json, and this run is spared for another try.
    if commit and plan.get("keep_runs"):
        prune_runs(plan, plan["keep_runs"], spare=[stamp_of(run)])
    return worst


# ----------------------------------------------------------------- backup --
def retained(dates, keep_daily, keep_monthly):
    """[SPEC-STAR-086]: the newest `keep_daily` days, and the earliest day of
    each of the newest `keep_monthly` months. `dates` are YYYY-MM-DD."""
    ds = sorted(set(dates))
    keep = set(ds[-keep_daily:]) if keep_daily > 0 else set()
    firsts = {}
    for d in ds:
        firsts.setdefault(d[:7], d)
    for m in sorted(firsts)[-keep_monthly:] if keep_monthly > 0 else []:
        keep.add(firsts[m])
    return keep


MESH_FILES = ("node.key", "node.pem", "mesh.key", "roster.json")


def mesh_archive(mdir: str, dest: str) -> None:
    """The hub's mesh keys and roster [SPEC-MTR-110], as an SQLite archive:
    `sqlite3 FILE -Ax` extracts it. An SQLite file so that it is stored,
    mirrored, kept and pruned exactly as the two databases are. Deterministic,
    so an unchanged mesh is the same object and is stored once. Enrolments in
    progress are not kept: they last minutes."""
    c = sqlite3.connect(dest)
    c.execute("CREATE TABLE sqlar(name TEXT PRIMARY KEY, mode INT, mtime INT, sz INT, data BLOB)")
    for name in MESH_FILES:
        with open(os.path.join(mdir, name), "rb") as fh:
            data = fh.read()
        c.execute("INSERT INTO sqlar VALUES (?, ?, 0, ?, ?)", (name, 0o100600, len(data), data))
    c.commit()
    c.close()


# [GDE-INT-120]: each kept object re-read at least this often, here and on the
# mirror. Named by its own SHA-256, so the proof is a re-hash; until 2026-10-15
# none was ever made after the object was stored.
PROVE_DAYS = 6


def proofs(root):
    """When each object was last proven whole, here and on the mirror, and any
    that were not: `<backups>/proven.json`."""
    path = os.path.join(root, "proven.json")
    try:
        with open(path, encoding="utf-8") as fh:
            st = json.load(fh)
    except (OSError, ValueError):
        st = {}
    for k in ("local", "mirror"):
        st.setdefault(k, {})
        st.setdefault(f"{k}_bad", [])
    return st


def save_proofs(root, st):
    path = os.path.join(root, "proven.json")
    with open(path + ".part", "w", encoding="utf-8", newline="\n") as fh:
        json.dump(st, fh, indent=1, sort_keys=True)
    os.replace(path + ".part", path)


def due(st, where, wanted):
    limit = now() - dt.timedelta(days=PROVE_DAYS)
    return sorted(o for o in wanted
                  if not st[where].get(o) or dt.datetime.fromisoformat(st[where][o]) < limit)


def table_rows(patch) -> dict:
    """Rows a patch carries, by table. Summed: a natural table's removals and
    its writes are two entries since 2026-10-31 (`star_patch.make_values`)."""
    out = {}
    for e in patch["tables"]:
        out[e["name"]] = out.get(e["name"], 0) + len(e["rows"])
    return out


def prove_local(root, wanted, st):
    """Re-hash the kept objects whose proof is older than PROVE_DAYS."""
    st["local"] = {o: t for o, t in st["local"].items() if o in wanted}
    st["local_bad"] = [o for o in st["local_bad"] if o in wanted]
    todo = due(st, "local", wanted)
    for o in todo:
        f = os.path.join(root, "objects", f"{o}.db")
        got = sha256(f) if os.path.isfile(f) else None
        if got == o:
            st["local"][o] = now().isoformat()
            if o in st["local_bad"]:
                st["local_bad"].remove(o)
        elif o not in st["local_bad"]:
            st["local_bad"].append(o)
    bad = st["local_bad"]
    say(f"  proven here: {len(todo)} object(s) re-read" + (f"; {len(bad)} NOT WHOLE: "
        + ", ".join(b[:12] for b in bad) if bad else ", all whole"))


def kept_objects(plan):
    """The days kept, and every object one of them names."""
    b = plan["backups"]
    days = os.path.join(at_root(b["dir"]), "days")
    have = sorted(f[:-5] for f in os.listdir(days) if f.endswith(".json")) if os.path.isdir(days) else []
    keep = retained(have, b["keep_daily"], b["keep_monthly"])
    wanted = set()
    for d in keep:
        with open(os.path.join(days, f"{d}.json"), encoding="utf-8") as fh:
            rec = json.load(fh)
        wanted |= {rec["listener"], rec["library"]} | ({rec["mesh"]} if rec.get("mesh") else set())
    return keep, wanted


def mirror_now(plan):
    """The `mirror` command: bring the mirror up to date if it can be reached,
    and say nothing alarming if it cannot [SPEC-STAR-088]. Run every quarter
    hour by the task *Lempi hub mirror*, so a mirror that is off at 03:30 -- as
    `teacherslounge` usually is -- is written when it is next on, not never."""
    keep, wanted = kept_objects(plan)
    if not keep:
        say("  no backup to mirror yet")
        return 0
    return mirror(plan, keep, wanted)


def backup(plan):
    b = plan["backups"]
    root = at_root(b["dir"])
    objs = os.path.join(root, "objects")
    days = os.path.join(root, "days")
    os.makedirs(objs, exist_ok=True)
    os.makedirs(days, exist_ok=True)
    today = now().strftime("%Y-%m-%d")
    entry = os.path.join(days, f"{today}.json")
    if os.path.exists(entry):
        say(f"  today's backup exists: {entry}")
    else:
        rec = {"taken_at": now().isoformat()}
        for h in ("listener", "library"):
            with tempfile.TemporaryDirectory(dir=root) as t:
                copy = os.path.join(t, f"{h}.db")
                local_backup(at_root(plan["hub"][h]), copy)
                h_sha = sha256(copy)
                dst = os.path.join(objs, f"{h_sha}.db")
                if not os.path.exists(dst):
                    shutil.move(copy, dst)
                    seal(dst)
                    say(f"  {h}: stored {h_sha[:12]}, {os.path.getsize(dst) >> 20} MB")
                else:
                    say(f"  {h}: unchanged, {h_sha[:12]} already held")
                rec[h] = h_sha
        # [SPEC-MTR-110]: losing the mesh key means enrolling every member
        # again, so it is kept with the pair it belongs beside.
        mdir = os.path.join(os.path.dirname(at_root(plan["hub"]["library"])), "mesh")
        if os.path.isfile(os.path.join(mdir, "roster.json")):
            with tempfile.TemporaryDirectory(dir=root) as t:
                copy = os.path.join(t, "mesh.db")
                mesh_archive(mdir, copy)
                m_sha = sha256(copy)
                dst = os.path.join(objs, f"{m_sha}.db")
                if not os.path.exists(dst):
                    shutil.move(copy, dst)
                    seal(dst)
                    say(f"  mesh keys and roster: stored {m_sha[:12]}")
                else:
                    say(f"  mesh keys and roster: unchanged, {m_sha[:12]} already held")
                rec["mesh"] = m_sha
        with open(entry, "w", encoding="utf-8", newline="\n") as fh:
            json.dump(rec, fh, indent=1, sort_keys=True)
    # Retention, then the objects nothing refers to any more.
    have = sorted(f[:-5] for f in os.listdir(days) if f.endswith(".json"))
    keep = retained(have, b["keep_daily"], b["keep_monthly"])
    for d in have:
        if d not in keep:
            os.remove(os.path.join(days, f"{d}.json"))
            say(f"  retired the backup of {d}")
    keep, wanted = kept_objects(plan)
    for f in os.listdir(objs):
        if f.endswith(".db") and f[:-3] not in wanted:
            os.chmod(os.path.join(objs, f), 0o644)
            os.remove(os.path.join(objs, f))
    # [SPEC-STAR-084]: only after today's backup is stored, so a snapshot is
    # never the newest copy there is.
    prune_snapshots(plan)
    st = proofs(root)
    prove_local(root, wanted, st)
    save_proofs(root, st)
    rc = mirror(plan, keep, wanted)
    return max(rc, status(plan))


# Every mirror step has a limit, so a host that stops answering costs one
# quarter-hour's run, not the night: the run is said FAILED and the next one
# starts over -- an object is sent whole or not at all (`.part`, then `mv`).
# A short step gets two minutes. A copy or a hash gets two minutes and its
# size at a floor rate, well under what was measured: 1.27 GB went to
# teacherslounge over Wi-Fi in under 3.6 minutes, 2026-10-15 -- 5.9 MB/s or
# better -- so 1 MB/s for copies; and sha256sum reads far faster than that.
MIRROR_SHORT_S = 120
MIRROR_COPY_BPS = 1_000_000
MIRROR_PART_STALE_MIN = 30
MIRROR_HASH_BPS = 20_000_000


def mirror_limit(nbytes, bps):
    """Seconds allowed for a step over `nbytes` at the floor rate `bps`."""
    return MIRROR_SHORT_S + nbytes / bps


def mirror_copy(src, dest, nbytes):
    """`scp` one file, within a limit set by its size; empty standard input,
    as `star_distribute.ssh` has, for the same reason. Raises sd.Failed."""
    limit = mirror_limit(nbytes, MIRROR_COPY_BPS)
    try:
        r = subprocess.run(fleet_ssh.scp(src, dest), capture_output=True, text=True,
                           stdin=subprocess.DEVNULL, timeout=limit)
    except subprocess.TimeoutExpired:
        raise sd.Failed(f"copying {os.path.basename(src)} took longer than {limit:.0f} s")
    if r.returncode != 0:
        raise sd.Failed(f"copying {os.path.basename(src)}: exit {r.returncode} "
                        f"{(r.stdout + r.stderr).strip()[-200:]}")


def mirror(plan, keep, wanted):
    """The same days and objects on the mirror host; an object is sent once,
    so an unchanged catalogue costs nothing after its first night."""
    m = plan["backups"].get("mirror")
    if not m:
        say("  no mirror in the plan")
        return 0
    host, rd = m["host"], m["dir"]
    root = at_root(plan["backups"]["dir"])
    # [SPEC-STAR-088]: a mirror that is off is not a failure, only not yet; it
    # is written when next reachable, and status says when a day is missed.
    # Until 2026-10-15 it was tried at 03:30 alone, when teacherslounge is
    # usually off, and was not written for nearly three weeks.
    rc, _ = sd.ssh(host, "true", quiet=True, timeout=MIRROR_SHORT_S)
    if rc != 0:
        st = proofs(root)
        say(f"  mirror: {host} is not reachable now; it is brought up to date when it next is"
            + (f" (it holds the backup of {st['mirror_newest']})" if st.get("mirror_newest") else ""))
        return 0
    try:
        sd.must(host, f"mkdir -p {rd}/objects {rd}/days", "reach the mirror", quiet=True, timeout=MIRROR_SHORT_S)
        # An interrupted copy leaves its partial behind, read-only as the object
        # it copies, and no later `scp` can write over it: from 2026-10-30 every
        # run failed on one, and the mirror stayed at 2026-10-16. Only one nothing
        # has written to for longer than a copy may take: a run by hand can overlap
        # the task's, and a live copy is not this run's to remove.
        sd.must(host, f"find {rd}/objects -name '*.db.part' -mmin +{MIRROR_PART_STALE_MIN} -delete",
                "clear what an interrupted copy left", quiet=True, timeout=MIRROR_SHORT_S)
        there = set(sd.must(host, f"ls -1 {rd}/objects {rd}/days", "list the mirror", quiet=True,
                            timeout=MIRROR_SHORT_S).split())
        for o in sorted(wanted):
            if f"{o}.db" in there:
                continue
            src = os.path.join(root, "objects", f"{o}.db")
            size = os.path.getsize(src)
            mirror_copy(src, f"{host}:{rd}/objects/{o}.db.part", size)
            got = sd.must(host, f"sha256sum {rd}/objects/{o}.db.part", "hash", quiet=True,
                          timeout=mirror_limit(size, MIRROR_HASH_BPS)).split()[0]
            if got != o:
                raise sd.Failed(f"object {o[:12]} did not arrive intact")
            sd.must(host, f"mv {rd}/objects/{o}.db.part {rd}/objects/{o}.db", "place", quiet=True,
                    timeout=MIRROR_SHORT_S)
            say(f"  mirror: sent {o[:12]}")
        for d in sorted(keep):
            src = os.path.join(root, "days", f"{d}.json")
            mirror_copy(src, f"{host}:{rd}/days/{d}.json", os.path.getsize(src))
        keep_names = " ".join(f"{d}.json" for d in keep)
        want_names = " ".join(f"{o}.db" for o in wanted)
        sd.must(host, f"cd {rd}/days && for f in *.json; do case \" {keep_names} \" in *\" $f \"*) ;; "
                      f"*) rm -f \"$f\" ;; esac; done; cd {rd}/objects && for f in *.db; do "
                      f"case \" {want_names} \" in *\" $f \"*) ;; *) rm -f \"$f\" ;; esac; done; true",
                "prune the mirror", quiet=True, timeout=MIRROR_SHORT_S)
        say(f"  mirror {host}:{rd} holds the same {len(keep)} day(s)")
        # [GDE-INT-120]: its objects re-hashed there, the ones not proven for
        # PROVE_DAYS, in one command; an object whose hash is not its name is
        # said, and stays said until a later run finds it whole.
        st = proofs(root)
        st["mirror"] = {o: t for o, t in st["mirror"].items() if o in wanted}
        st["mirror_bad"] = [o for o in st["mirror_bad"] if o in wanted]
        todo = due(st, "mirror", wanted)
        if todo:
            total = sum(os.path.getsize(os.path.join(root, "objects", f"{o}.db")) for o in todo)
            out = sd.must(host, f"cd {rd}/objects && sha256sum -- " + " ".join(f"{o}.db" for o in todo),
                          "re-read the mirror's objects", quiet=True,
                          timeout=mirror_limit(total, MIRROR_HASH_BPS))
            seen = {}
            for line in out.splitlines():
                sha, _, name = line.partition("  ")
                seen[name.strip()] = sha
            for o in todo:
                if seen.get(f"{o}.db") == o:
                    st["mirror"][o] = now().isoformat()
                    if o in st["mirror_bad"]:
                        st["mirror_bad"].remove(o)
                elif o not in st["mirror_bad"]:
                    st["mirror_bad"].append(o)
        st["mirror_newest"], st["mirror_at"] = max(keep), now().isoformat()
        save_proofs(root, st)
        bad = st["mirror_bad"]
        say(f"  proven on the mirror: {len(todo)} object(s) re-read" + (f"; {len(bad)} NOT WHOLE: "
            + ", ".join(b[:12] for b in bad) if bad else ", all whole"))
        return 1 if bad else 0
    except (sd.Failed, subprocess.SubprocessError, OSError) as err:
        say(f"  MIRROR FAILED: {err}")
        return 1


PASS_DAYS = 30     # [GDE-INT-145]: a node whose oldest read is older has not finished a pass


def node_reports(plan, depth=30):
    """What each node's newest snapshot said of itself, from the newest `depth`
    runs: {name: (run, its entry in that run's baselines.json)}. A node missed
    by the newest run -- off, or skipped -- is read from the one before."""
    runs = at_root(plan["runs"])
    found = run_names(runs)[::-1][:depth]
    out = {}
    for d in found:
        p = os.path.join(runs, d, "baselines.json")
        if not os.path.exists(p):
            continue
        with open(p, encoding="utf-8") as fh:
            for name, b in json.load(fh).items():
                out.setdefault(name, (d, b))
    return out


def node_integrity(plan, depth=30, reports=None):
    """[GDE-INT-145]: each node's file checks as its newest snapshot carried
    them: {name: (run, the summary or None)}. `reports`, where the caller has
    already read node_reports, is used rather than read again: each read opens
    and parses up to `depth` runs' baselines.json."""
    if reports is None:
        reports = node_reports(plan, depth)
    return {name: (run, b.get("integrity")) for name, (run, b) in reports.items()}


def journal_words(jm):
    """[SPEC-STAR-107]: a node's journal modes, as its snapshot gave them."""
    if not jm:
        return "does not report its journal modes"
    said = lambda half: jm.get(half) or "could not be asked"       # noqa: E731
    return f"journal mode: listener {said('listener')}, catalogue {said('library')}"


def journal_stale(name, jm):
    """What about a node's journal modes makes `status` STALE [SPEC-STAR-107]:
    a listener that is not WAL, where one long read -- a snapshot, the hourly
    backup -- refuses every write the player makes [SPEC-STAR-106]; and one that
    could not be asked, the hub then not knowing. A current player sets its own
    listener when it starts, so one still not WAL was held by something else at
    that moment. Never the catalogue: the player only reads it, and on a
    read-only mount -- bose's -- WAL is the outage [BOS-RUN-092]. A build that
    reports nothing is said by `journal_words`, not stale."""
    if not jm:
        return []
    mode = jm.get("listener")
    if mode == "wal":
        return []
    if not mode:
        return [f"{name}'s listener could not be asked its journal mode in its last sync"]
    return [f"{name}'s listener is not in WAL mode ({mode}): a long read there refuses every write. "
            f"Its player sets it at its next start, with nothing else holding the file [SPEC-STAR-107]"]


def integrity_stale(name, ic, at):
    """What about a node's file checks makes `status` STALE: a file not whole, a
    pass not finished in PASS_DAYS, or checks that could not be read -- then the
    hub does not know [GDE-INT-020]. A node switched off is said, not stale; a
    re-tag is said by `integrity_words`, not stale."""
    if ic.get("error"):
        return [f"{name}'s file checks could not be read in its last sync ({ic['error']})"]
    bad = not_whole(ic)
    out = []
    if bad:
        out.append(f"{name} holds {len(bad)} file(s) not whole -- send them again from the Export page")
    if ic.get("rate_kib_per_s") != 0 and ic.get("oldest"):
        t = dt.datetime.fromisoformat(str(ic["oldest"]).replace("Z", "+00:00"))
        age = at - (t if t.tzinfo else t.replace(tzinfo=dt.timezone.utc))   # the player writes UTC
        if age > dt.timedelta(days=PASS_DAYS):
            out.append(f"{name} has not read all its files back in {PASS_DAYS} days "
                       f"(the oldest read {str(ic['oldest'])[:10]})")
    return out


def status(plan):
    """[SPEC-STAR-086]: loud when the backup or its mirror has stopped."""
    b = plan["backups"]
    limit = dt.timedelta(hours=b.get("max_age_hours", 30))
    days = os.path.join(at_root(b["dir"]), "days")
    bad = []
    newest = sorted(f[:-5] for f in os.listdir(days) if f.endswith(".json")) if os.path.isdir(days) else []
    if not newest:
        bad.append("the hub has never been backed up")
    else:
        with open(os.path.join(days, f"{newest[-1]}.json"), encoding="utf-8") as fh:
            age = now() - dt.datetime.fromisoformat(json.load(fh)["taken_at"])
        say(f"  hub backup: newest {newest[-1]}, {age.total_seconds() / 3600:.0f} h old")
        if age > limit:
            bad.append(f"the newest hub backup is {age.days} day(s) old")
    m = b.get("mirror")
    if m:
        # [SPEC-STAR-088]: from what the last successful mirror run recorded,
        # not by asking a host that may be off. Behind is normal for hours --
        # the mirror is written when it is next reachable -- and STALE once the
        # backup it holds is more than `max_age_hours` (48) old: a day missed.
        st = proofs(at_root(b["dir"]))
        held = st.get("mirror_newest")
        mlimit = dt.timedelta(hours=m.get("max_age_hours", 48))
        if not held:
            say("  mirror: never brought up to date since its run was recorded (2026-10-15)")
            bad.append("the mirror has not been brought up to date")
        else:
            try:
                with open(os.path.join(days, f"{held}.json"), encoding="utf-8") as fh:
                    taken = dt.datetime.fromisoformat(json.load(fh)["taken_at"])
            except (OSError, ValueError, KeyError):
                taken = dt.datetime.fromisoformat(held + "T00:00:00+00:00")
            mage = now() - taken
            say(f"  mirror: holds the backup of {held} ({mage.total_seconds() / 3600:.0f} h old), last written "
                f"{st['mirror_at'][:16].replace('T', ' ')} UTC")
            if mage > mlimit:
                # It may be off, or failing: this reads the record, not the host,
                # so it does not say which. `mirror.log` does.
                bad.append(f"the mirror's newest backup is {mage.days} day(s) old -- {m['host']} has not taken "
                           "a newer one: it was off, or the copy is failing (data/backups/mirror.log says which)")
    # [SPEC-STAR-106]: the pair's journal mode. In anything but WAL a long read
    # shuts every write out, and the reverse; a pair put back from a copy, or
    # promoted from a merge, comes back in rollback-journal mode without a word.
    #
    # A half that is not there, or cannot be asked, is STALE and said by name.
    # Until 2026-11-13 an absent one was passed over, and the result line still
    # read "the pair in WAL mode", exit 0 -- for a pair nobody had read, which
    # is how the hub's pair went missing unnoticed on 2026-09-26 (CLAUDE.md
    # §11): a guard that cannot run says so [GDE-DEP-060].
    import pair_journal
    for half in ("listener", "library"):
        named = plan["hub"].get(half)
        if not named:
            say(f"  hub {half}: NOT NAMED in the plan -- its journal mode was not read")
            bad.append(f"the plan names no hub {half}, so its journal mode was not read")
            continue
        mode = pair_journal.mode_of(at_root(named))
        say(f"  hub {half}: journal mode {mode}")
        if mode == "absent":
            bad.append(f"the hub's {half} is not there ({at_root(named)}): its journal mode was not read. "
                       "data/README.md says where the pair is kept")
        elif mode.startswith("unreadable"):
            bad.append(f"the hub's {half} could not be asked its journal mode ({mode[12:]})")
        elif mode != pair_journal.WAL:
            bad.append(f"the hub's {half} is not in WAL mode ({mode}): a long read there shuts out every "
                       f"write. Stop the player, then: python tools/pair_journal.py {named} --wal")
    # [GDE-INT-120]: how recently every kept object was proven whole.
    root = at_root(b["dir"])
    pr = proofs(root)
    for where in ("local", "mirror") if m else ("local",):
        if pr[f"{where}_bad"]:
            bad.append(f"{len(pr[where + '_bad'])} backup object(s) {'here' if where == 'local' else 'on the mirror'} "
                       "are not what they were stored as")
        if pr[where]:
            oldest = min(dt.datetime.fromisoformat(t) for t in pr[where].values())
            say(f"  backups proven {'here' if where == 'local' else 'on the mirror'}: {len(pr[where])} object(s), "
                f"the oldest proof {(now() - oldest).days} day(s) old")
    # [GDE-INT-115]: the library's own files against their records.
    import verify_library
    v = verify_library.newest(at_root(plan["hub"]["library"]))
    if v is None:
        bad.append("the library has never been verified")
    else:
        vt = dt.datetime.fromisoformat(v["checked_at"])
        vage = now() - (vt if vt.tzinfo else vt.astimezone())    # a time with no offset is this PC's
        say(f"  library verified: {v['checked_at'][:16].replace('T', ' ')}, {vage.total_seconds() / 3600:.0f} h ago: "
            + verify_library.summary(v))
        if vage > limit:
            bad.append(f"the library was last verified {vage.days} day(s) ago")
        if not v.get("ok_whole", True):
            bad.append("the library's last verification found damaged, missing or unreadable files")
        if not v.get("sidecars_whole", True):     # [GDE-INT-175]
            bad.append("the library's last verification found a rip log, AccurateRip report or CUE "
                       "changed or missing")
    # [GDE-INT-145]: each speaker's reading of its own files, as its last sync
    # brought it. A build that does not report it is said and not counted
    # stale: during a rollout most nodes are on one, and backup's exit is this.
    # The runs' snapshots are read once for this and the journal modes below.
    reports = node_reports(plan)
    for name, (run, ic) in sorted(node_integrity(plan, reports=reports).items()):
        when = f"{run[:4]}-{run[4:6]}-{run[6:8]} {run[9:11]}:{run[11:13]}Z" if len(run) >= 13 else run
        if ic is None:
            say(f"  {name}: does not report reading its files back (sync of {when})")
            continue
        say(f"  {name}: {integrity_words(ic)} (sync of {when})")
        bad += integrity_stale(name, ic, now())
    # [SPEC-STAR-107]: each node's journal modes, as its last sync brought
    # them. A build that does not report them is said and not counted stale,
    # for the reason above.
    for name, (run, b) in sorted(reports.items()):
        if "signed" not in b:
            continue                # a phone uploads its edits and answers no snapshot
        when = f"{run[:4]}-{run[4:6]}-{run[6:8]} {run[9:11]}:{run[11:13]}Z" if len(run) >= 13 else run
        say(f"  {name}: {journal_words(b.get('journal_mode'))} (sync of {when})")
        bad += journal_stale(name, b.get("journal_mode"))
    runs = at_root(plan["runs"])
    if os.path.exists(os.path.join(runs, "state.json")):
        st = load_state(plan)
        for name, e in sorted(st.get("nodes", {}).items()):
            age = now() - dt.datetime.fromisoformat(e["at"])
            say(f"  {name}: last synced {age.days} day(s) ago")
    for x in bad:
        say(f"  STALE: {x}")
    # Said only where it was read: both halves were asked above, and anything
    # but WAL from either is in `bad`.
    say("RESULT status: " + ("STALE -- " + "; ".join(bad) if bad else "backups current, the pair in WAL mode"))
    return 1 if bad else 0


# ------------------------------------------------------------------ adopt --
# [SPEC-STAR-946]: a node whose catalogue was seeded by hand has no copy last sent,
# and a node with none is never sent a catalogue patch [SPEC-STAR-940] -- so its
# covers, credits and boundaries stay as seeded, whatever the hub corrects. Found
# 2026-10-29 on lrhtpc, seeded the evening before. Adopting takes the node's own
# catalogue, copied on the node through the backup API, as the copy last sent: the
# first patch is then made against exactly what it holds, and its rehearsal proves it.

ADOPT_SCRIPT = """
import hashlib, sqlite3, sys
src, dst = sys.argv[1], sys.argv[2]
# Escaped here, by hand: this runs on the node, where there is no lempi_db.
s = sqlite3.connect("file:" + src.replace("%", "%25").replace("?", "%3f").replace("#", "%23") + "?mode=ro", uri=True)
d = sqlite3.connect(dst)
s.backup(d)
ok = d.execute("PRAGMA integrity_check").fetchone()[0]
d.close()
s.close()
h = hashlib.sha256()
with open(dst, "rb") as fh:
    for chunk in iter(lambda: fh.read(1 << 20), b""):
        h.update(chunk)
print(ok, h.hexdigest())
"""


def adopt(plan, name, library, force=False, tmp="/var/tmp"):
    """Copy `name`'s catalogue `library` (a path on the node) here and record it as the
    copy last sent to it. Refuses a node that already has one unless `force`."""
    node = plan["nodes"].get(name)
    if node is None:
        raise SystemExit(f"{name} is not a node of this plan")
    if not library or not library.startswith("/") or ":" in library or "\\" in library:
        raise SystemExit(f"--library takes the catalogue's absolute path on the node, e.g. /srv/library/library.db; "
                         f"got {library!r}. If it names this PC, a shell rewrote it: from Git Bash, run with "
                         "MSYS_NO_PATHCONV=1")
    state = load_state(plan)
    old = state["nodes"].get(name, {})
    if sent_path(old, "library_sent") and not force:
        raise SystemExit(f"{name} already has a copy last sent ({old['library_sent']}): a sync patches it "
                         "routinely. --force replaces it with what the node holds now")
    host = node["host"]
    t = stamp()
    remote = f"{tmp}/lempi-adopt-{t}.db"
    say(f"{name}: adopting its catalogue {library} as the copy last sent [SPEC-STAR-946]")
    # [GDE-DEP-060]: what is assumed of the node, said before acting on it.
    size = subprocess.run(fleet_ssh.ssh(host, f"stat -c %s {shq(library)} && df -P -B1 {shq(tmp)} | tail -1"),
                          capture_output=True, text=True)
    if size.returncode != 0:
        raise SystemExit(f"cannot read {library} or {tmp} on {host}: {size.stderr.strip() or size.stdout.strip()}")
    lines = size.stdout.split("\n")
    need, free = int(lines[0]), int(lines[1].split()[3])
    if free < need * 1.2:
        raise SystemExit(f"{host}:{tmp} has {free >> 20} MB free, and the copy needs {need >> 20} MB: "
                         "name another folder with --tmp")
    say(f"  {host}: catalogue {need >> 20} MB; copied through the backup API into {tmp}, {free >> 20} MB free")
    try:
        r = subprocess.run(fleet_ssh.ssh(host, f"python3 - {shq(library)} {shq(remote)}"),
                           input=ADOPT_SCRIPT, capture_output=True, text=True, timeout=1800)
        if r.returncode != 0:
            raise SystemExit(f"the copy on {host} failed: {r.stderr.strip()}")
        ok, want = r.stdout.split()
        if ok != "ok":
            raise SystemExit(f"the copy on {host} fails integrity_check: {ok}")
        folder = os.path.join(at_root(plan["runs"]), "adopted", f"{name}-{t}")
        os.makedirs(folder)
        here = os.path.join(folder, "library.db")
        say(f"  integrity_check ok on {host}; fetching it (sha256 {want[:12]})")
        got = subprocess.run(fleet_ssh.scp(f"{host}:{remote}", here), capture_output=True, text=True)
        if got.returncode != 0:
            raise SystemExit(f"fetching the copy failed: {got.stderr.strip()}")
        if sha256(here) != want:
            raise SystemExit(f"the copy fetched is not the one made on {host}: its hash differs. Nothing recorded")
        seal(here)
    finally:
        subprocess.run(fleet_ssh.ssh(host, f"rm -f {shq(remote)}"), capture_output=True)
    # `at` is kept where there is one: a bundle sent since it is then asked about as
    # well, which costs a question and can never miss a row [SPEC-STAR-945].
    state["nodes"][name] = {**old, "library_sent": os.path.relpath(here, ROOT), "adopted": t,
                            "at": old.get("at") or now().isoformat(), "run": old.get("run") or f"adopt-{t}"}
    save_state(plan, state)
    say(f"RESULT {name}: adopted -- {os.path.relpath(here, ROOT)} is the copy last sent; "
        "the next sync's snapshot patches against it, and its rehearsal proves it")
    return 0


def shq(s):
    return "'" + s.replace("'", "'\\''") + "'"


def take(rest, flag, valued=True):
    """Remove `flag` (and its value) from `rest`: its value, or whether it was there."""
    if flag not in rest:
        return (None if valued else False), rest
    i = rest.index(flag)
    if not valued:
        return True, rest[:i] + rest[i + 1:]
    if i + 1 >= len(rest):
        raise SystemExit(f"{flag} takes a value")
    return rest[i + 1], rest[:i] + rest[i + 2:]


def main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 2
    with open(at_root(argv[0]), encoding="utf-8") as fh:
        plan = json.load(fh)
    cmd, rest = argv[1], argv[2:]
    given, rest = take(rest, "--run")
    excuse, rest = take(rest, "--console-pid")
    bulk, rest = take(rest, "--approve-all", valued=False)
    by, rest = take(rest, "--by")
    only, rest = take(rest, "--nodes")
    if only is not None:
        only = [n for n in only.split(",") if n]
    if cmd == "snapshot":
        return snapshot(plan, only)
    if cmd == "backup":
        return backup(plan)
    if cmd == "mirror":
        return mirror_now(plan)
    if cmd == "status":
        return status(plan)
    if cmd == "prune-runs":
        keep, rest = take(rest, "--keep")
        go, rest = take(rest, "--commit", valued=False)
        keep = int(keep) if keep is not None else plan.get("keep_runs")
        if keep is None:
            raise SystemExit("prune-runs needs --keep N, or `keep_runs` in the plan")
        return prune_runs(plan, keep, commit=go)
    if cmd == "prune-snapshots":
        go, rest = take(rest, "--commit", valued=False)
        return prune_snapshots(plan, commit=go)
    if cmd == "adopt":
        library, rest = take(rest, "--library")
        tmp, rest = take(rest, "--tmp")
        force, rest = take(rest, "--force", valued=False)
        if len(rest) != 1:
            raise SystemExit("adopt takes one node: adopt NODE --library /path/on/node/library.db [--force] [--tmp DIR]")
        return adopt(plan, rest[0], library, force, tmp or "/var/tmp")
    if cmd not in ("merge", "items", "verdict", "approve-all", "integrity", "decide", "patch", "rehearse", "commit"):
        print(__doc__)
        return 2
    run = newest_run(plan, given)
    if cmd == "merge":
        return merge(plan, run)
    if cmd == "items":
        return show_items(run)
    if cmd == "integrity":
        return show_links(run)
    if cmd == "decide":
        if len(rest) != 2:
            raise SystemExit("decide takes a finding id (or `all`) and leave | remove | repair:NODE | repair-files:NODE")
        n = decide_link(run, rest[0], rest[1], by or "cli")
        say(f"{n} decision(s): {rest[1]}" + (f"; {len(links_stale(run))} await a new merge -- `patch` merges again"
                                             if links_stale(run) else ""))
        return 0
    if cmd == "verdict":
        if len(rest) != 2:
            raise SystemExit("verdict takes an item id and `approved` or `chose:NODE`")
        x = give_verdict(run, rest[0], rest[1], by or "item")
        say(f"{x['table']} {sm.shown(x['key'])}: {rest[1]}")
        return 0
    if cmd == "approve-all":
        kinds = approve_all(run, by or "approve-all")
        say("approved: " + (", ".join(f"{n} {k}" for k, n in sorted(kinds.items())) or "nothing was waiting"))
        return 0
    if cmd == "patch":
        return patch(plan, run)
    return distribute(plan, run, rest, cmd == "commit", excuse, bulk)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
