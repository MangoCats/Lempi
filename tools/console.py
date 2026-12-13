#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The Vipunen console, read-only half `[SPEC013]`, `[IMPL-SUI-040]`.

Stage 2 of [IMPL003](../docs/IMPL003-vipunen-console-build.md): the views. This
file's own connection to the library stays `mode=ro` throughout -- nothing in
it ever executes a `sqlite3` write -- so the safety claim is structural
rather than promised: a console that cannot open the database for writing
cannot damage a library a player is using, whatever route triggers the
request. That is narrower than "no POST route in this file," which was true
once but no longer is: stage 3's job dispatch and `[REQ-VIS-265]`'s unflag
both hang off `do_POST` below. Neither writes *here* -- a job runs the same
CLI a person would run by hand, against its own connection; unflaging
signals the already-running Lempi to write its own listener state over HTTP,
in `lempi_control.py`, never a `listener_flags` write from this process.

That is what makes it runnable against the live database on day one. The
library is WAL `[SPEC-SUI-082]`, so readers never block the player: browsing
seven thousand files here cannot interrupt a note being played there.

Three views:

  /            library -- what is known, and how it came to be known
  /folder      what is on disk, against what the database claims
  /profile/N   one passage's whole derivation
               (and /passage/UID, which redirects there by the passage's uid,
               for Lempi's own passage page)

    python tools/console.py data/library.db --root "C:/Users/Mango Cat/Music"
"""

import argparse
import html
import http.client
import json
import os
import re
import socketserver
import sqlite3
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler
from urllib.parse import urlparse, parse_qs, unquote

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lempi_db  # noqa: E402  -- split-aware open [IMPL-DBSPLIT-025]
from ingest_folder import AUDIO, walk_music  # noqa: E402  -- one list of what counts as audio, and where
import jobs as jobmod  # noqa: E402
import lempi_control  # noqa: E402  -- process/network side of the handoff
import pending as pendingmod  # noqa: E402  -- what waits for a person [SPEC048]
import mesh as meshmod  # noqa: E402  -- membership [SPEC049]
import programmes as programmesmod  # noqa: E402  -- the hub's programmes [SPEC062]
import member_bundles  # noqa: E402  -- music for a phone, fetched by it [REQ-AND-235]
import phone_files  # noqa: E402  -- which files go to phones [SPEC087]
import sync_console  # noqa: E402  -- the Sync page [SPEC-STAR-120]
import cd_import  # noqa: E402  -- the CD import page [SPEC056]
import analysis_gaps  # noqa: E402  -- the Jobs page's Not analysed list [REQ-LIB-305]
import finish_folder  # noqa: E402  -- the Finish an album page [SPEC-FIN-020]
import local_edition  # noqa: E402  -- an edition MusicBrainz does not have [SPEC-FIN-080]
import portable_names  # noqa: E402  -- names every file system holds [SPEC089]
import artist_folders  # noqa: E402  -- the kept list [SPEC-PNM-120]
import check_names  # noqa: E402  -- the names check, daily [SPEC-PNM-050]

WEB = os.path.join(os.path.dirname(os.path.abspath(__file__)), "console_web")
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def music_folder(conn) -> str | None:
    """The one folder every catalogued file lies under, if there is one and it
    is a folder here -- never a drive's root, which names nothing. Measured
    2026-09-27 on the desktop: all 5,709 under `C:\\Users\\Mango Cat\\Music`."""
    paths = [r[0] for r in conn.execute("SELECT path FROM files")]
    if not paths:
        return None
    try:
        common = os.path.commonpath(paths)
    except ValueError:            # different drives, or mixed absolute and relative
        return None
    if len(paths) == 1:
        common = os.path.dirname(common)
    if not os.path.isdir(common) or os.path.dirname(common) == common:
        return None
    return os.path.normpath(common)


def peer_deploy(remote: str, audio_root: str | None = None) -> dict:
    """What a speaker's commands need, from its configured `user@host:/path`
    `[SPEC-STAR-090]`: where to send a bundle, which library to import it into,
    and the player to ask to reload. The incoming folder sits beside the
    library, as `/srv/library/incoming` does beside `/srv/library/library.db`;
    the player's port is the fleet's (`targets.env`, `LEMPI_PEER_PORT`)."""
    ssh, _, library = remote.partition(":")
    port = fleet_targets()["{{PEER_URL}}"].rsplit(":", 1)[-1]
    return {"ssh": ssh, "library": library,
            "incoming": library.rsplit("/", 1)[0] + "/incoming",
            "url": f"http://{ssh.rpartition('@')[2]}:{port}",
            # The one command that sends and imports a bundle, by its full path:
            # the terminal the page opens starts in the bundle's folder.
            "send_tool": os.path.join(REPO_ROOT, "tools", "send_bundle.py"),
            # Where the audio goes, when not beside the library [SPEC-STAR-094].
            "audio_root": audio_root}


def fleet_targets():
    """Who this console pushes to, as `{{TOKEN}}` -> text.

    **The pages name no machine.** They used to: `export.html` generated
    `ssh pi@lempi02w ...` as literal text, and `profile.html` said "Could not
    check lempi02w" fifteen times. That is deployment configuration living in
    tracked application code -- wrong for anyone else's fleet, and wrong for
    this one the day a host is renamed `[GDE-ARC-033]`.

    Read from `fleet/targets.env` if that exists -- gitignored, this
    household's real hosts -- and otherwise from `fleet-example/targets.env`,
    which is tracked and deliberately generic. So a reader with no fleet sees
    a coherent page, and an operator who copies a command without having
    configured one gets `speaker-a`, which fails immediately, rather than a
    real hostname that might be the wrong real host.

    Same precedence as the player's own options `[GDE-CLI-090]`: the specific
    if defined, the generic otherwise. Read per request rather than cached,
    because editing the file and reloading the page should be the whole
    workflow.
    """
    vals = {}
    for d in ("fleet-example", "fleet"):          # generic first, real wins
        path = os.path.join(ROOT, d, "targets.env")
        try:
            with open(path, encoding="utf-8") as fh:
                for line in fh:
                    line = line.strip()
                    if not line or line.startswith("#") or "=" not in line:
                        continue
                    k, _, v = line.partition("=")
                    vals[k.strip()] = v.strip()
        except OSError:
            continue
    peer = vals.get("LEMPI_PEER_NAME", "speaker-a")
    user = vals.get("LEMPI_PEER_USER", "pi")
    port = vals.get("LEMPI_PEER_PORT", "13491")
    return {
        "{{PEER_NAME}}": peer,
        "{{PEER_SSH}}": f"{user}@{peer}",
        "{{PEER_URL}}": f"http://{peer}:{port}",
        "{{PEER_LIBRARY}}": vals.get("LEMPI_PEER_LIBRARY", "/srv/library/library.db"),
        "{{PEER_INCOMING}}": vals.get("LEMPI_PEER_INCOMING", "/srv/library/incoming"),
        "{{EXAMPLE_PEER}}": vals.get("LEMPI_EXAMPLE_PEER", "speaker-b"),
    }
REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# Vipunen's own port. Different from lempi_control.LEMPI_PORT (5720) because
# they are different services on the same machine, and because
# `[SPEC-SUI-170]` may start the player: colliding would make each look like
# the other's failure.
DEFAULT_PORT = 5730


def already_serving(port: int, timeout: float = 2.0) -> bool:
    """Whether a console is already answering on `port`.

    Asked as an HTTP question, not a socket one, for the same reason
    `lempi_control._lempi_has_vipunen_support` asks its own in HTTP: a socket
    that accepts proves a process holds the port, not that it serves this
    console. `/console.css` is a static asset -- it reads no database, so
    this stays a liveness question rather than a library one.

    Starting a second console on a port the first one owns is refused rather
    than attempted `[REQ-VIS-320]`. On Windows it would otherwise *succeed*
    and leave two live listeners on one address, which is how a Lempi
    launching this console ends up reporting `did not answer within 20s`
    while several consoles sit there bound.
    """
    try:
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
        try:
            conn.request("GET", "/console.css")
            r = conn.getresponse()
            r.read()  # drain -- the body is never inspected, only the status
            return r.status < 400
        finally:
            conn.close()
    except OSError:
        return False


# 71 (characteristic, class) pairs across 18 characteristics is a complete
# vector `[SPEC-SA-040]`. Measured on the four reference tracks, and the number
# the completeness tick compares against.
FULL_FLAVOR = 71

# No "db" here on purpose `[IMPL-SUI-045]`: a connection shared by every
# handler thread is what wedged this console, so there is no longer anywhere
# process-wide to put one. `path` is what handlers open their own from.
STATE = {"path": None, "roots": [], "scan": None, "scanned_at": 0, "jobs": None,
         "build": None, "started_at": None, "port": None,
         "names_check": None,     # the last names check this process ran [SPEC-PNM-050]
         # The two halves as this process actually has them open, read from
         # `PRAGMA database_list` rather than guessed from a filename or
         # re-sniffed from content `[PI-OWE-010]`. A player Vipunen starts must
         # be given BOTH, or it treats whichever single path it got as its
         # listener database -- and Vipunen's path is the catalogue.
         "library": None, "listener": None}


# ---------------------------------------------------------------- database ---

# How long a query waits for a lock before giving up. The player writes the
# listener half continuously and both halves are WAL, so contention is normal
# and momentary. What must not happen is waiting *forever*: an error reaches
# the page as a 500 it can show, where a hang reaches it as nothing at all.
# Generous enough that an ordinary checkpoint is invisible, short enough that
# a person is told rather than left watching a spinner.
BUSY_TIMEOUT = 15.0


def ro(db: str) -> sqlite3.Connection:
    """Read-only, and it must stay that way `[IMPL-SUI-040]`.

    Split or not `[IMPL-DBSPLIT-025]`: `lempi_db.connect` opens the
    catalogue as `main` -- this console is overwhelmingly a library browser
    -- and attaches the listener half for the history, flag and preference
    views that need it. On an unsplit installation it is the same
    `sqlite3.connect` this always was, with nothing attached.

    `role=ROLE_LIBRARY` is not arbitrary: the catalogue is the half this
    page bootstraps nothing in but reads most of, and putting it in `main`
    means a stray `CREATE` here could only ever shadow a *listener* table,
    which this file never writes. The authorizer refuses that too.

    **One connection per request, never one shared by every thread.** This
    used to return a single connection held in `STATE["db"]`, opened with
    `check_same_thread=False` and used by every handler thread at once.
    `sqlite3` serializes access per connection, so that one handle was a
    convoy: any request blocked inside SQLite held it, and every other
    request -- including ones wanting only the catalogue -- queued behind it
    with no timeout of its own. Observed live 2026-09-11 against a console
    launched from Lempi's browse page, stacks taken with `py-spy`: the accept
    loop healthy in `serve_forever`, two handler threads blocked in
    `conn.execute` on the shared handle, and every later connection
    accumulating in a five-deep listen backlog until new ones were refused
    outright. That refusal is what a co-resident Lempi reads as "no Vipunen
    here", so it starts another -- which is how three consoles ended up bound
    to one port.

    The player made the same call the other way and wrote down why
    (`web/mod.rs`: *"A path rather than a connection: `rusqlite`'s is not
    `Sync`, and a request opens its own"*). Vipunen was the odd one out.
    Measured at 1.5 ms warm, against requests that were already costing
    more than that, so the convoy bought nothing.

    `check_same_thread` goes back to `sqlite3`'s own `True`: a connection
    opened here is used and closed by the one thread that asked for it, and
    the stricter default now catches a future handler that tries to share
    one again.
    """
    conn = lempi_db.connect(db, lempi_db.ROLE_LIBRARY, timeout=BUSY_TIMEOUT)
    conn.row_factory = sqlite3.Row
    return conn


def totals(conn) -> dict:
    q = lambda s: conn.execute(s).fetchone()[0]  # noqa: E731
    # `id_checks` is written by the fingerprint pass, not by schema.sql -- a
    # library nothing has ever fingerprinted has no such table at all, and a
    # query naming a missing table fails outright rather than finding nothing
    # `[REQ-LIB-165]`. "Never checked" must not crash the page that would say so.
    have = lempi_db.tables(conn)  # both halves, not just `main` [IMPL-DBSPLIT-025]
    return {
        "files": q("SELECT count(*) FROM files"),
        "passages": q("SELECT count(*) FROM passages"),
        "radio": q("SELECT count(*) FROM passages WHERE kind='radio'"),
        "recordings": q("SELECT count(*) FROM recordings"),
        # The two facets that are Vipunen's business and never the player's.
        "unidentified": q("SELECT count(*) FROM recordings WHERE mbid NOT LIKE '________-____-____-____-____________'"),
        "unchecked": q("SELECT count(*) FROM passages p WHERE p.kind='radio' AND NOT EXISTS "
                       "(SELECT 1 FROM id_checks c WHERE c.passage_id = p.passage_id)")
                     if "id_checks" in have else q("SELECT count(*) FROM passages WHERE kind='radio'"),
        "no_flavor": q("SELECT count(*) FROM passages p JOIN passage_recordings pr USING(passage_id) "
                       "WHERE p.kind='radio' AND NOT EXISTS "
                       "(SELECT 1 FROM flavor f WHERE f.subject_kind = 'recording' AND f.subject_id = pr.mbid)"),
    }


# Every `flavor` lookup here names `subject_kind` as well as `subject_id`, and
# that is load-bearing rather than tidy. The key is
# (subject_kind, subject_id, characteristic, class) and the index repeats that
# prefix `[SPEC-SC-060]`, so a lookup on `subject_id` alone matches neither and
# SQLite scans all 578,452 rows ONCE PER PASSAGE. Measured: >180 s against
# 0.044 s, and the plan goes from SCAN to SEARCH.
#
# This is the same fault `[REQ-LIB-165]` recorded against
# `release_recordings(mbid)` -- "the lookup uses the second column of the
# primary key, so no index applies". It was fixed there with a new index; here
# the prefix column is already known, so naming it costs nothing.
def library(conn, q: str = "", facet: str = "", limit: int = 400) -> list:
    """Rows for the library view.

    Vipunen browses to *inspect*, so every row carries derivation state the
    player's browse deliberately does not show `[SPEC-SUI-020]`: how much
    flavor, whether the id was ever checked, what named it.
    """
    where, args = ["p.kind = 'radio'"], []
    if q:
        where.append("(t.title LIKE ?1 OR t.artist LIKE ?1 OR t.album LIKE ?1 OR r.title LIKE ?1)")
        args.append(f"%{q}%")
    if facet == "unidentified":
        # Not an MBID: `local:audio:`, `local:track:N`, anything malformed.
        # Shape-checked rather than prefix-checked, so a fourth kind is caught
        # too -- the same test `[REQ-LIB-165]` applies.
        where.append("pr.mbid NOT LIKE '________-____-____-____-____________'")
    elif facet == "unchecked":
        where.append("NOT EXISTS (SELECT 1 FROM id_checks c WHERE c.passage_id = p.passage_id)")
    elif facet == "no-flavor":
        where.append("NOT EXISTS (SELECT 1 FROM flavor f WHERE f.subject_kind = 'recording' AND f.subject_id = pr.mbid)")

    sql = f"""
      SELECT p.passage_id, pr.mbid,
             COALESCE(r.title, t.title) AS title, t.artist, t.album,
             p.end_ms - p.start_ms AS len_ms, p.boundary_src,
             (SELECT count(*) FROM flavor f WHERE f.subject_kind = 'recording' AND f.subject_id = pr.mbid) AS flavor,
             (SELECT verdict FROM id_checks c WHERE c.passage_id = p.passage_id) AS verdict
      FROM passages p
      JOIN passage_recordings pr USING (passage_id)
      JOIN files fi USING (file_id)
      LEFT JOIN recordings r ON r.mbid = pr.mbid
      LEFT JOIN file_tags t ON t.file_id = fi.file_id
      WHERE {' AND '.join(where)}
      ORDER BY t.artist IS NULL, t.artist, t.album, p.passage_id
      LIMIT {int(limit)}"""
    return [dict(r) for r in conn.execute(sql, args)]


def flags(conn) -> list:
    """Recordings and passages flagged "for review" from Lempi's own
    play-history page `[REQ-VIS-265]`, newest flag first.

    Read-only, like everything else in this file -- the checkbox that sets
    and clears a flag lives in Lempi, because it is listener state and
    listener state is Lempi's to write `[SPEC-SC-020]`. This only ever looks.

    `listener_flags` may not exist at all on a library no version of Lempi
    carrying this feature has ever opened; that is "nothing flagged yet",
    not a broken page `[REQ-LIB-165]`.
    """
    have = lempi_db.tables(conn)  # both halves, not just `main` [IMPL-DBSPLIT-025]
    if "listener_flags" not in have:
        return []

    out = []
    for kind, subject_id, flagged_at in conn.execute(
            "SELECT subject_kind, subject_id, flagged_at FROM listener_flags "
            "ORDER BY flagged_at DESC"):
        passages, kinds, mbid = [], [], None
        if kind == "recording":
            mbid = subject_id
            for pid, pkind in conn.execute(
                    "SELECT pr.passage_id, p.kind FROM passage_recordings pr "
                    "LEFT JOIN passages p USING (passage_id) WHERE pr.mbid=? "
                    "ORDER BY pr.weight DESC, pr.passage_id", (mbid,)):
                passages.append(pid)
                kinds.append(pkind)
        else:
            # A passage is flagged by its uid [IMPL-UID-060]: found here by it.
            row = conn.execute("SELECT passage_id, kind FROM passages WHERE passage_uid=?", (subject_id,)).fetchone()
            if row:
                pid = row[0]
                passages, kinds = [pid], [row[1]]
                row = conn.execute(
                    "SELECT mbid FROM passage_recordings WHERE passage_id=? "
                    "ORDER BY weight DESC, mbid LIMIT 1", (pid,)).fetchone()
                mbid = row[0] if row else None

        title = artist = None
        if mbid:
            row = conn.execute("SELECT title FROM recordings WHERE mbid=?", (mbid,)).fetchone()
            title = row[0] if row else None
            row = conn.execute(
                "SELECT a.name FROM recording_artists ra JOIN artists a ON a.mbid=ra.artist_mbid "
                "WHERE ra.mbid=? ORDER BY ra.weight DESC LIMIT 1", (mbid,)).fetchone()
            artist = row[0] if row else None
        if title is None and passages:
            # No recording (or the recording carries no title of its own) --
            # the file's own tag is what a listener actually saw play.
            row = conn.execute(
                "SELECT t.title, t.artist FROM passages p JOIN files fi USING(file_id) "
                "LEFT JOIN file_tags t ON t.file_id=fi.file_id WHERE p.passage_id=?",
                (passages[0],)).fetchone()
            if row:
                title, artist = title or row[0], artist or row[1]

        out.append({
            "subject_kind": kind, "subject_id": subject_id, "flagged_at": flagged_at,
            "title": title, "artist": artist, "passages": passages,
            # Beside `passages`, one each: 'radio' or 'album', so a link can
            # say which it opens -- one recording is usually both.
            "passage_kinds": kinds,
            # A passage-keyed flag naming no passage this catalogue holds
            # resolves to nothing at all -- said plainly, not left blank
            # `[SPEC-DF-035]`.
            "resolved": bool(passages),
        })
    return out


def pending_counts(conn) -> dict:
    """How many reviewed decisions are sitting as drafts, not yet folded into
    the library `[REQ-VIS-275]` -- the same three tables `tools/apply_reviews
    .py`/`tools/apply_boundary_reviews.py` already read, counted rather than
    listed: a naive user has no reason to know these tools, or that saving an
    edit in Lempi's own editor is only the first of two deliberate steps
    before it can even be pushed anywhere `[SPEC021 §2]`. Zero for any table
    this library predates -- absence is "nothing pending," not an error.

    `total` is what applying would write, counted as `pending_detail()`
    lists it. Until 2026-11-08 it counted every unapplied id review, so the
    nav pill read 83 over a list of 11: `kept` and `deferred` rewrite
    nothing, and no apply ever clears them. They are `recorded_only`,
    outside the total, for the pill to name on their own.
    """
    have = lempi_db.tables(conn)  # both halves, not just `main` [IMPL-DBSPLIT-025]
    counts = {"id": 0, "boundary": 0, "artist": 0}
    recorded_only = {}
    if "id_reviews" in have:
        counts["id"] = conn.execute(
            "SELECT COUNT(*) FROM id_reviews WHERE applied_at IS NULL "
            "   AND decision = 'reassigned' AND chosen_mbid IS NOT NULL").fetchone()[0]
        recorded_only = {d: n for d, n in conn.execute(
            "SELECT decision, COUNT(*) FROM id_reviews "
            " WHERE applied_at IS NULL AND NOT (decision = 'reassigned' "
            "       AND chosen_mbid IS NOT NULL) GROUP BY decision")}
    for kind, table in (("boundary", "boundary_reviews"), ("artist", "artist_reviews")):
        if table in have:
            counts[kind] = conn.execute(
                f"SELECT COUNT(*) FROM {table} WHERE applied_at IS NULL").fetchone()[0]
    counts["total"] = sum(counts.values())
    counts["recorded_only"] = recorded_only
    return counts


def pending_detail(conn) -> dict:
    """*What* is pending, not just how many `[REQ-VIS-275]`.

    The first half of the two-step apply: a person is shown the exact
    before/after of every edit that is about to be written, from this
    `mode=ro` connection, and only then offered the button that writes it.
    A confirmation that says "apply 4 edits?" asks for consent to something
    unseen; this asks for consent to a list.

    Read-only and re-derived per request. It deliberately does **not** cache:
    what is pending can change under this page (Lempi's own editor is still
    running), and a stale list is precisely the thing that would make the
    second click mean something other than what the first one showed.
    """
    have = lempi_db.tables(conn)
    out = {"boundary": [], "id": [], "artist": []}

    if "boundary_reviews" in have:
        for r in conn.execute(
                # By uid [IMPL-UID-060]. The console's own pages take this
                # catalogue's number, the hub's, where this runs; a link into
                # the player takes the uid [IMPL-UID-072].
                "SELECT p.passage_id, br.passage_uid, br.orig_start_ms, br.orig_end_ms, br.start_ms, br.end_ms, "
                "       br.orig_lead_in_ms, br.lead_in_ms, "
                "       br.orig_lead_out_ms, br.lead_out_ms, br.orig_gain_db, br.gain_db, "
                "       br.orig_fade_in_ms, br.fade_in_ms, br.orig_fade_out_ms, br.fade_out_ms, "
                "       br.orig_fade_in_curve, br.fade_in_curve, "
                "       br.orig_fade_out_curve, br.fade_out_curve, "
                "       br.decided_at, "
                "       (SELECT r.title FROM recordings r "
                "         JOIN passage_recordings pr ON pr.mbid = r.mbid "
                "        WHERE pr.passage_id = p.passage_id "
                "        ORDER BY pr.weight DESC LIMIT 1) AS title "
                "  FROM boundary_reviews br LEFT JOIN passages p ON p.passage_uid = br.passage_uid "
                " WHERE br.applied_at IS NULL "
                " ORDER BY br.decided_at"):
            out["boundary"].append({
                "passage_id": r["passage_id"], "passage_uid": r["passage_uid"], "title": r["title"],
                "span": [r["orig_start_ms"], r["orig_end_ms"], r["start_ms"], r["end_ms"]],
                # Every value `apply_boundary_reviews.py` writes, as [before,
                # after] -- found 2026-10-18: this listed only the span,
                # lead-out and fade-out, so four edits that would each turn
                # a passage down 20 dB showed no gain change at all, and the
                # list that is meant to be "exactly what would be written"
                # was not.
                "lead_in": [r["orig_lead_in_ms"], r["lead_in_ms"]],
                "lead_out": [r["orig_lead_out_ms"], r["lead_out_ms"]],
                "gain_db": [r["orig_gain_db"], r["gain_db"]],
                "fade_in": [r["orig_fade_in_ms"], r["fade_in_ms"]],
                "fade_out": [r["orig_fade_out_ms"], r["fade_out_ms"]],
                "fade_in_curve": [r["orig_fade_in_curve"], r["fade_in_curve"]],
                "fade_out_curve": [r["orig_fade_out_curve"], r["fade_out_curve"]],
                "decided_at": r["decided_at"],
            })

    if "id_reviews" in have:
        # Only a `reassigned` row with a chosen id changes anything:
        # `apply_reviews.py` selects exactly `decision = 'reassigned' AND
        # chosen_mbid IS NOT NULL`. `kept` and `deferred` record a judgement
        # and rewrite nothing, and their `applied_at` therefore stays NULL
        # for ever -- so the raw "pending" count includes rows that no apply
        # will ever clear. Listing those as things about to be written would
        # promise 99 changes and deliver 40, which is worse than not offering
        # the button at all. They are counted separately and explained.
        for r in conn.execute(
                "SELECT p.passage_id, v.passage_uid, v.decision, v.chosen_mbid, v.decided_at, "
                "       (SELECT r.title FROM recordings r WHERE r.mbid = v.chosen_mbid) AS chosen_title "
                "  FROM id_reviews v LEFT JOIN passages p ON p.passage_uid = v.passage_uid "
                " WHERE v.applied_at IS NULL AND v.decision = 'reassigned' "
                "   AND v.chosen_mbid IS NOT NULL "
                " ORDER BY v.decided_at"):
            out["id"].append({
                "passage_id": r["passage_id"], "passage_uid": r["passage_uid"], "decision": r["decision"],
                "chosen_mbid": r["chosen_mbid"], "chosen_title": r["chosen_title"],
                "decided_at": r["decided_at"],
            })
        out["id_recorded_only"] = {
            d: n for d, n in conn.execute(
                "SELECT decision, COUNT(*) FROM id_reviews "
                " WHERE applied_at IS NULL AND NOT (decision = 'reassigned' "
                "       AND chosen_mbid IS NOT NULL) GROUP BY decision")}

    if "artist_reviews" in have:
        for r in conn.execute(
                "SELECT recording_mbid, artist_name, decided_at "
                "  FROM artist_reviews WHERE applied_at IS NULL ORDER BY decided_at"):
            out["artist"].append({
                "recording_mbid": r["recording_mbid"], "artist_name": r["artist_name"],
                "decided_at": r["decided_at"],
            })

    out["counts"] = {k: len(v) for k, v in out.items() if isinstance(v, list)}
    out["total"] = sum(out["counts"].values())
    return out


def passage_by_uid(conn, uid: str) -> int | None:
    """This library's own number for the passage with `uid`, or `None`
    `[SPEC-HOLD-045]`. Lempi's passage page names a passage by uid
    `[IMPL-UID-072]`, and this console's profile by number, so the link
    between them is a uid and the number is found here, on the machine
    that owns it. A library from before uids has no column, and no answer."""
    try:
        row = conn.execute("SELECT passage_id FROM passages WHERE passage_uid = ?1", (uid,)).fetchone()
    except sqlite3.OperationalError:
        return None
    return row[0] if row else None


def profile(conn, pid: int) -> dict:
    """One passage's whole derivation `[SPEC-SUI-040]`.

    Per-characteristic provenance is shown because it is stored per
    characteristic `[SPEC-SC-060]`: an aggregate "flavor: yes" would hide a
    mixture that measurably costs retrieval accuracy `[SPEC-FD-145]`.
    """
    p = conn.execute(
        "SELECT p.*, f.audio_md5, f.path, f.format, f.duration_ms, f.size_bytes "
        "FROM passages p JOIN files f USING(file_id) WHERE p.passage_id = ?", (pid,)).fetchone()
    if p is None:
        return {}
    creds = [dict(r) for r in conn.execute(
        "SELECT * FROM passage_recordings WHERE passage_id = ? ORDER BY mbid", (pid,))]
    recs = []
    for c in creds:
        r = conn.execute("SELECT * FROM recordings WHERE mbid = ?", (c["mbid"],)).fetchone()
        flav = [dict(x) for x in conn.execute(
            "SELECT characteristic, class, value, source, accuracy FROM flavor "
            "WHERE subject_kind='recording' AND subject_id = ? ORDER BY characteristic, class",
            (c["mbid"],))]
        recs.append({
            "credit": c,
            "recording": dict(r) if r else None,
            "flavor": flav,
            # Provenance is per characteristic, so a single source string would
            # be a claim the data does not support. Count them instead.
            "flavor_sources": sorted({x["source"] for x in flav}),
            "artists": [dict(a) for a in conn.execute(
                "SELECT ra.artist_mbid, ra.weight, ra.source, ar.name FROM recording_artists ra "
                "LEFT JOIN artists ar ON ar.mbid = ra.artist_mbid WHERE ra.mbid = ?", (c["mbid"],))],
        })
    return {
        "passage": dict(p),
        "tags": dict(conn.execute("SELECT * FROM file_tags WHERE file_id = ?",
                                  (p["file_id"],)).fetchone() or {}),
        "recordings": recs,
        "cached": conn.execute(
            "SELECT count(*) FROM lowlevel_cache WHERE audio_md5 = ? AND start_ms = ? AND end_ms = ?",
            (p["audio_md5"], p["start_ms"], p["end_ms"])).fetchone()[0],
        "check": dict(conn.execute("SELECT * FROM id_checks WHERE passage_id = ?",
                                   (pid,)).fetchone() or {}),
        # What each stage decided, and what it rejected. Written since the
        # migration and read by nothing until now `[SPEC-SC-100]`.
        "decisions": [dict(d) for d in conn.execute(
            "SELECT stage, outcome, confidence, detail, decided_at FROM ingest_decisions "
            "WHERE audio_md5 = ? ORDER BY decided_at", (p["audio_md5"],))],
        # A saved-but-not-yet-applied edit `[REQ-VIS-275]` -- distinct from
        # `boundary_src == 'manual'`, which only ever shows an edit already
        # folded in. This is the state that looked identical to "pushed" from
        # this very page until it wasn't: Lempi's editor commits a draft here
        # and changes nothing else, so a naive glance at this profile has no
        # way to tell "edited" from "edited, but only as far as the draft."
        "pending": _pending_for_passage(conn, pid, [c["mbid"] for c in creds]),
    }


def _pending_for_passage(conn, pid: int, mbids: list) -> dict:
    have = lempi_db.tables(conn)  # both halves, not just `main` [IMPL-DBSPLIT-025]
    out = {}
    if "id_reviews" in have:
        row = conn.execute(
            "SELECT decided_at FROM id_reviews WHERE applied_at IS NULL "
            " AND passage_uid = (SELECT passage_uid FROM passages WHERE passage_id = ?1)", (pid,)
        ).fetchone()
        if row:
            out["id"] = {"decided_at": row[0]}
    if "boundary_reviews" in have:
        row = conn.execute(
            "SELECT decided_at FROM boundary_reviews WHERE applied_at IS NULL "
            " AND passage_uid = (SELECT passage_uid FROM passages WHERE passage_id = ?1)", (pid,)
        ).fetchone()
        if row:
            out["boundary"] = {"decided_at": row[0]}
    if "artist_reviews" in have and mbids:
        placeholders = ",".join("?" * len(mbids))
        row = conn.execute(
            f"SELECT decided_at FROM artist_reviews "
            f"WHERE recording_mbid IN ({placeholders}) AND applied_at IS NULL "
            f"ORDER BY decided_at DESC LIMIT 1", mbids).fetchone()
        if row:
            out["artist"] = {"decided_at": row[0]}
    return out


def _peek(remote: str, kind: str, anchor_args: list, timeout: float = 12.0) -> dict:
    """One `remote_peek.py` subprocess call `[SPEC-DF-116]`. Never this
    process's own connection reaching across the network -- a subprocess,
    the same posture every write/read-adjacent action in this console
    already takes -- and never allowed to hang past `timeout`: a check that
    cannot run must not stop someone from working `[SPEC-DF-118]`.
    """
    tools = os.path.dirname(os.path.abspath(__file__))
    try:
        r = subprocess.run(
            [sys.executable, os.path.join(tools, "remote_peek.py"), remote, "--kind", kind, *anchor_args],
            capture_output=True, text=True, timeout=timeout)
    except (subprocess.TimeoutExpired, OSError) as e:
        return {"ok": False, "error": f"{type(e).__name__}: {e}"}
    text = (r.stdout or "").strip()
    if not text:
        return {"ok": False, "error": (r.stderr or f"no output, exited {r.returncode}").strip()[:300]}
    try:
        return json.loads(text.splitlines()[-1])
    except json.JSONDecodeError as e:
        return {"ok": False, "error": f"unparseable reply: {e}"}


def remote_status(conn, pid: int) -> dict:
    """A targeted remote read at the moment a profile is opened
    `[SPEC-DF-116..118]` -- never a database copy, never a block. Checks the
    two identities this page can actually hand off to Lempi's own editors
    (id review, boundary editing); an artist-review divergence is not
    offered here because this page never offers one to accept either.
    """
    remote = STATE["jobs"].get_remote()
    if not remote:
        return {"remote": None}   # nothing configured -- nothing to check against

    p = conn.execute(
        "SELECT p.passage_uid, p.start_ms, p.end_ms, p.lead_in_ms, p.lead_out_ms, p.gain_db "
        "FROM passages p WHERE p.passage_id = ?1", (pid,)).fetchone()
    if p is None:
        return {"remote": remote, "reachable": False, "error": "no such passage"}
    if not p["passage_uid"]:
        return {"remote": remote, "reachable": False, "error": "this passage has no uid yet"}
    # The remote's copy, by uid, whatever its span there has become
    # [IMPL-UID-074]; its number is never asked for.
    anchor = {"passage_uid": p["passage_uid"]}
    anchor_args = ["--passage-uid", p["passage_uid"]]
    local_mbid = conn.execute(
        "SELECT mbid FROM passage_recordings WHERE passage_id=?1 ORDER BY weight DESC, mbid LIMIT 1",
        (pid,)).fetchone()

    reachable = True
    checks = {}
    for kind, local_value in (
        ("id_review", {"mbid": local_mbid[0] if local_mbid else None}),
        ("boundary_review", {"start_ms": p["start_ms"], "end_ms": p["end_ms"],
                              "lead_in_ms": p["lead_in_ms"], "lead_out_ms": p["lead_out_ms"],
                              "gain_db": p["gain_db"]}),
    ):
        result = _peek(remote, kind, anchor_args)
        if not result.get("ok"):
            reachable = False
            continue
        current = result.get("current")
        checks[kind] = {"current": current, "local": local_value,
                         "diverged": current is not None and current != local_value}
    return {"remote": remote, "reachable": reachable, "anchor": anchor, "checks": checks}


def passage_flag_subjects(conn, pid: int) -> list:
    """Every `listener_flags` subject that plausibly names this passage --
    its own passage-keyed row, plus every recording currently linked to it
    `[SPEC-DF-112]`'s own `clear_flags_for()` already establishes this same
    shape for the same reason: a listener may have flagged it before it had
    a recording at all, or under one it has since moved away from. Read-only
    here; shared by the sync-status check and the unflag action below so
    the two can never disagree about what "flagged" means for this passage.
    """
    row = conn.execute("SELECT passage_uid FROM passages WHERE passage_id=?1", (pid,)).fetchone()
    subjects = [("passage", row[0])] if row and row[0] else []   # by uid [IMPL-UID-060]
    for row in conn.execute(
            "SELECT DISTINCT mbid FROM passage_recordings WHERE passage_id=?1", (pid,)):
        subjects.append(("recording", row[0]))
    return subjects


def passage_flagged_locally(conn, subjects: list) -> bool:
    have = lempi_db.tables(conn)  # both halves, not just `main` [IMPL-DBSPLIT-025]
    if "listener_flags" not in have:
        return False
    return any(
        conn.execute("SELECT 1 FROM listener_flags WHERE subject_kind=?1 AND subject_id=?2",
                     (kind, sid)).fetchone()
        for kind, sid in subjects)


def flag_sync_status(conn, pid: int) -> dict:
    """Is this passage flagged locally, on the remote, and does that match
    what this page already shows -- the display `[REQ-VIS-265]`'s checkbox
    needs before offering to clear it everywhere at once.

    "Shown" is never fetched separately: this process only ever renders a
    passage from its own local database, so whatever a person is looking at
    on this very page *is* `local` at the moment it loaded. The only
    genuinely open question a live check can answer is whether the remote
    still agrees -- `[SPEC-DF-115]`'s own point, that lempi02w's flags can
    change with no involvement from Vipunen at all.
    """
    subjects = passage_flag_subjects(conn, pid)
    local = passage_flagged_locally(conn, subjects)
    remote = STATE["jobs"].get_remote()
    unknown = {"local": local, "remote": None, "reachable": False, "remote_held": None, "remote_mbids": []}
    if not remote:
        return unknown

    uid = next((sid for kind, sid in subjects if kind == "passage"), None)
    if uid is None:
        return unknown
    # By uid [IMPL-UID-074], with the listener half beside the catalogue
    # [SPEC-DF-124]: until both, this read failed against every split peer.
    anchor_args = ["--passage-uid", uid]
    # Recorded as `host:/path`, as the remote is; the peek takes the path, on
    # the host the remote names -- the remote pull's own reading.
    listener = STATE["jobs"].get_remote_listener()
    if listener:
        anchor_args += ["--remote-listener", listener.partition(":")[2] or listener]
    result = _peek(remote, "passage_flag", anchor_args)
    if not result.get("ok"):
        return unknown
    current = result.get("current") or {}
    remote_mbids = []
    try:
        remote_mbids = json.loads(current.get("remote_mbids") or "[]")
    except (ValueError, TypeError):
        pass  # malformed reply from an old remote_peek.py -- treated as "none known"
    return {"local": local, "remote": bool(current.get("flagged")), "reachable": True,
            "remote_held": bool(current.get("held")), "remote_mbids": remote_mbids}


# ------------------------------------------------------------------ system ---
# Which running instance is this, and a way to stop it `[SPEC-SUI-210..212]`.
# Grew directly out of a real incident: two stale `console.py` processes were
# both alive against the same library, both bound to :5730 via a Windows
# `SO_REUSEADDR` quirk, and telling them apart took forensic process-listing
# by hand -- exactly the question this page exists to answer at a glance.

def build_info(repo_root: str) -> dict:
    """The commit (and working-tree state) this *process* loaded its source
    from at startup -- not a live `git status`, a snapshot `[SPEC-SUI-211]`.
    This tool has no compiled build to embed a version into; the checkout it
    runs from is the closest honest equivalent, and it cannot change under a
    process already running from it.
    """
    def git(*args):
        try:
            r = subprocess.run(["git", *args], cwd=repo_root, capture_output=True,
                               text=True, timeout=5)
        except OSError:
            return None
        return r.stdout.strip() if r.returncode == 0 else None

    commit = git("rev-parse", "HEAD")
    if commit is None:
        # Not a git checkout, or git isn't on PATH -- said plainly, the same
        # posture as every other capability here that can be absent
        # `[SPEC-DF-095]`, not a page that silently omits the section.
        return {"available": False}
    status = git("status", "--porcelain")
    dirty_files = status.count("\n") + 1 if status else 0
    return {
        "available": True,
        "commit": commit,
        "commit_short": git("rev-parse", "--short", "HEAD"),
        "branch": git("rev-parse", "--abbrev-ref", "HEAD"),
        "commit_date": git("show", "-s", "--format=%cI", "HEAD"),
        "commit_subject": git("show", "-s", "--format=%s", "HEAD"),
        "dirty": None if status is None else dirty_files > 0,
        "dirty_files": dirty_files,
    }


def import_inbox() -> str:
    """The rip inbox the ripper writes into `[SPEC-CDI-020]`."""
    return cd_import.inbox(STATE["jobs"].sidecar, (STATE["roots"] or [""])[0])


def import_state() -> dict:
    """The import page's whole view `[SPEC056]`: where rips land, the music
    folder albums are filed in, the ripper's setup, and the rips found."""
    inbox = import_inbox()
    return {"inbox": inbox, "inbox_exists": os.path.isdir(inbox),
            "music_root": (STATE["roots"] or [""])[0], "setup": cd_import.setup(inbox),
            "rips": cd_import.scan(inbox)}


def split_files(conn, q: str, limit: int = 40) -> list:
    """Library files matching `q` by path, artist or album, longest first,
    with how many tracks each already holds `[SPEC-CDI-060]`. A search, not a
    list of guesses: the library's long single-passage files turned out to be
    long songs, not unsplit albums (2026-09-29)."""
    q = (q or "").strip()
    if len(q) < 2:
        return []
    like = f"%{q}%"
    rows = conn.execute(
        "SELECT f.file_id, f.path, f.duration_ms, t.artist, t.album, "
        "       (SELECT COUNT(*) FROM passages p WHERE p.file_id = f.file_id AND p.kind = 'radio') "
        "FROM files f LEFT JOIN file_tags t ON t.file_id = f.file_id "
        "WHERE f.path LIKE ?1 OR t.artist LIKE ?1 OR t.album LIKE ?1 "
        "ORDER BY f.duration_ms DESC LIMIT ?2", (like, limit)).fetchall()
    return [{"file_id": r[0], "path": r[1], "duration_ms": r[2], "artist": r[3], "album": r[4],
             "tracks": r[5]} for r in rows]


def file_passages(conn, path: str) -> list:
    """A file's tracks as the split left them, each with the title it was
    identified as -- for the page's links into the player's editor."""
    rows = conn.execute(
        "SELECT p.passage_id, p.start_ms, p.end_ms, "
        "       (SELECT r.title FROM passage_recordings pr JOIN recordings r ON r.mbid = pr.mbid "
        "        WHERE pr.passage_id = p.passage_id LIMIT 1), p.passage_uid "
        "FROM passages p JOIN files f ON f.file_id = p.file_id "
        "WHERE f.path = ?1 AND p.kind = 'radio' ORDER BY p.start_ms", (path,)).fetchall()
    # The uid, for the link into the player's editor [IMPL-UID-072].
    return [{"passage_id": r[0], "start_ms": r[1], "end_ms": r[2], "title": r[3], "passage_uid": r[4]}
            for r in rows]


def system_status() -> dict:
    runner = STATE["jobs"]
    active = None
    current = runner.current if runner else None
    if current is not None:
        j = runner.job(current)
        if j:
            active = {"job_id": j["job_id"], "kind": j["kind"], "target": j["target"], "state": j["state"]}
    return {
        "build": STATE["build"],
        "pid": os.getpid(),
        "started_at": STATE["started_at"],
        "port": STATE["port"],
        "db_path": STATE["path"],
        "roots": STATE["roots"],
        "active_job": active,
        # [SPEC-PNM-050]: the last names check, this process's own or, before
        # its first finishes, the one kept beside the pair.
        "names_check": STATE.get("names_check") or check_names.load(STATE["library"] or STATE["path"]),
    }


# [SPEC-PGM-310]: how often the console hands the players a programme they do not yet
# have -- a player that was off when it was assigned gets it within the hour.
PROGRAMME_PUSH_S = 3600


def hand_programmes(mdir: str, only: str | None = None) -> None:
    """Hand the players their assigned programmes, saying what each did, in
    the console's own output. Never raises: it runs in a thread of its own."""
    try:
        for name, line in programmesmod.push_for(STATE["path"], mdir, only).items():
            print(f"programmes: {name}: {line}", flush=True)
    except Exception as e:  # noqa: BLE001 -- a thread's failure is said, not lost
        print(f"programmes: the hand-over failed: {e}", flush=True)


def _programme_loop(mdir: str) -> None:
    while True:
        hand_programmes(mdir)
        time.sleep(PROGRAMME_PUSH_S)


# [SPEC-PNM-050]: the names check, at start and daily. It reports, on the
# System page and in `names-check.json` beside the pair, which an export and a
# star-sync round print as one line; nothing waits on it (the maintainer's
# choice, 2026-12-13).
NAMES_CHECK_S = 24 * 3600


def run_names_check() -> dict:
    """One run of the check, kept and said. Never raises."""
    root = (STATE["roots"] or [""])[0]
    library = STATE["library"] or STATE["path"]
    names = os.environ.get("LEMPI_ARTIST_NAMES") or os.path.join(os.path.dirname(os.path.abspath(library)),
                                                                 "artist_names.db")
    try:
        r = check_names.outcome(root, library, names, artist_folders.KEPT)
    except Exception as e:  # noqa: BLE001 -- a thread's failure is said, not lost
        r = check_names.shaped(root, library, error=f"{type(e).__name__}: {e}")
    STATE["names_check"] = r
    try:
        check_names.save(r, library)
    except OSError as e:
        print(f"names check: could not keep the result beside the pair: {e}", flush=True)
    print(check_names.summary_line(library) if r.get("state") != "cannot run"
          else f"names check: COULD NOT RUN -- {r.get('error')}", flush=True)
    return r


def _names_loop() -> None:
    while True:
        run_names_check()
        time.sleep(NAMES_CHECK_S)


def _shutdown_soon(httpd) -> None:
    """Off the request-handling thread, on purpose `[SPEC-SUI-212]`:
    `BaseServer.shutdown()` blocks until `serve_forever()`'s own loop (the
    main thread) returns, and calling it from that same loop would deadlock.
    A short delay lets the triggering request's own response actually reach
    the browser before the socket that would carry it stops accepting more.
    """
    time.sleep(0.3)
    httpd.shutdown()


# ----------------------------------------------------------------- handoff ---
# Reaching the player's own pages from inside Vipunen's workflow `[SPEC-SUI-140]`,
# `[SPEC-SUI-135]`. Vipunen never asks Lempi anything about the *library* it is
# running -- only the operating system, whether the port answers at all
# `[SPEC-SUI-025]`, `[SPEC-SUI-170]`, plus one narrow capability probe
# `[SPEC-SUI-213]` a socket alone cannot answer. The round trip closes through
# the shared database on Vipunen's next scan, not through this connection
# `[SPEC-SUI-145]`.
#
# The process/network primitives live in `lempi_control.py`, not here --
# reaching the player's own process, and signaling it to write, is a
# different concern than reading this file's own (`mode=ro`) connection, and
# keeping them apart is what makes this file's safety claim structural again.
# `unflag_everywhere` below stays a thin wrapper: the *read* side -- which
# subjects, whether a remote is configured, what it currently thinks -- is
# this file's own, resolved from `conn`; only the actual signal to each
# Lempi crosses into `lempi_control`.

def unflag_everywhere(conn, pid: int) -> dict:
    """Clear every plausible flag on this passage, locally and on the
    remote, in one action `[REQ-VIS-265]`. See `lempi_control.unflag_everywhere`
    for how the clear itself happens; this resolves what to clear.
    """
    subjects = passage_flag_subjects(conn, pid)
    remote = STATE["jobs"].get_remote()
    status = flag_sync_status(conn, pid) if remote else None
    return lempi_control.unflag_everywhere(subjects, remote, status)


def unflag_subject_everywhere(kind: str, subject_id: str) -> dict:
    """Clear exactly this `(kind, subject_id)` flag, with no passage to
    resolve through at all `[REQ-VIS-265]` -- the Flags list's own row is
    the primary key already, straight from `listener_flags`, including a
    row `flags()` reports as "no longer resolvable" and which
    `unflag_everywhere` above therefore has no passage to anchor through.
    See `lempi_control.unflag_subject_everywhere` for how the clear itself
    happens and what it cannot promise for a `passage`-kind flag.
    """
    return lempi_control.unflag_subject_everywhere(kind, subject_id, STATE["jobs"].get_remote())


# -------------------------------------------------------------------- scan ---

def scan(conn, roots: list) -> dict:
    """The cheap pass `[SPEC-SUI-060]`: stat, do not hash.

    Hashing 7,232 files costs about nine minutes at the measured 74 ms each
    `[SPEC-RLK-070]`, which is not a page load. `size_bytes` and `mtime` exist
    in the schema for exactly this -- "cheap change detection only"
    `[SPEC-SC-030]`.

    **Every verdict here is provisional and says so.** Only a hash separates
    `unknown` from `elsewhere`, or `changed` from `corrupt` `[SPEC-RLK-055]`,
    and a page that reported those without hashing would be asserting what it
    had not observed -- the hazard `[SPEC-RLK-140]` names. Resolving them is a
    job, and jobs are stage 3.
    """
    t0 = time.time()
    # Paths are compared with the platform's own case rules -- `normcase` is a
    # no-op on POSIX and folds on Windows. That is correct here and is NOT the
    # trap `[SPEC-RLK-020]` describes: that hazard is about paths crossing
    # between platforms, and nothing in this view is ever transported.
    def key(p):
        return os.path.normcase(os.path.normpath(p))

    disk = {}
    for root in roots:
        # Not a retired file: it is not new music to induct [SPEC-RTF-040].
        for dp, _, names in walk_music(root):
            for n in names:
                if n.lower().endswith(AUDIO):
                    full = os.path.join(dp, n)
                    try:
                        st = os.stat(full)
                    except OSError:
                        continue
                    disk[key(full)] = (full, st.st_size, st.st_mtime)

    rows = {}
    for r in conn.execute("SELECT file_id, audio_md5, path, size_bytes, mtime FROM files"):
        rows[key(r["path"])] = r

    here = changed = 0
    unclaimed, missing = [], []
    for k, (full, size, _mtime) in disk.items():
        r = rows.get(k)
        if r is None:
            # By path alone this is unknown. Its hash may yet match a row whose
            # own path is stale, which would make it `moved` -- not decidable
            # here, and not guessed at.
            unclaimed.append(full)
        elif r["size_bytes"] == size:
            here += 1
        else:
            # The bytes changed. A retag changes size and leaves `audio_md5`
            # untouched `[SPEC-DF-020]`; corruption changes both. Same
            # observation, opposite meanings, and only a hash tells them apart.
            changed += 1
    for k, r in rows.items():
        if k not in disk:
            missing.append(r["path"])

    return {
        "roots": roots,
        "walked_ms": int((time.time() - t0) * 1000),
        "on_disk": len(disk),
        "rows": len(rows),
        # `assumed`, never `verified`: passed on size and mtime, not hashed.
        "assumed_here": here,
        "changed": changed,
        "unclaimed": sorted(unclaimed),
        "missing": sorted(missing),
        "verified": 0,
        "note": "cheap pass: nothing was hashed, so nothing here is verified",
    }


def completeness(conn) -> dict:
    """Library-wide stage coverage -- the view stage 0 proved was needed.

    A backlog of 136 unchecked passages sat invisible until a run stumbled over
    it `[IMPL-SUI-025]`. Nothing reported it because nothing asked.
    """
    t = totals(conn)
    return {
        "radio": t["radio"],
        "with_flavor": t["radio"] - t["no_flavor"],
        "id_checked": t["radio"] - t["unchecked"],
        "identified": t["radio"] - conn.execute(
            "SELECT count(*) FROM passages p JOIN passage_recordings pr USING(passage_id) "
            "WHERE p.kind='radio' AND pr.mbid NOT LIKE "
            "'________-____-____-____-____________'").fetchone()[0],
        "amplitude": conn.execute(
            "SELECT count(*) FROM passages WHERE kind='radio' AND lead_in_ms IS NOT NULL"
        ).fetchone()[0],
    }


# ------------------------------------------------------------------ server ---

class Handler(BaseHTTPRequestHandler):
    server_version = "VipunenConsole/0.1"

    def log_message(self, fmt, *args):  # quieter than the default
        if "--verbose" in sys.argv:
            super().log_message(fmt, *args)

    def json_body(self) -> dict | None:
        """The request's JSON body, or None when it is not JSON."""
        raw = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        try:
            v = json.loads(raw or b"{}")
        except ValueError:
            return None
        return v if isinstance(v, dict) else None

    def send_json(self, obj, code=200):
        body = json.dumps(obj, ensure_ascii=False, default=str).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def _same_origin(self) -> bool:
        """Refuse a cross-site request to the loopback console
        `[SPEC-SEC-040]`. The console binds `127.0.0.1` only, so a
        legitimate caller is same-origin. A browser sets `Origin` on every
        POST, and a cross-site page carries a foreign one -- so an `Origin`
        that is present and not ours is refused. `Host` must name loopback
        too, which turns away a DNS-rebinding name that resolves here.

        Requiring `application/json` is *not* the gate: the console's own
        no-body POSTs (shutdown, job stop, mesh accept) send no content type,
        and it is precisely those the Origin check has to cover -- a bodyless
        cross-site POST needs no CORS preflight. A non-browser client (curl,
        the tests) sends no `Origin` and an explicit loopback `Host`, and is
        allowed: the threat is a visited web page, which cannot forge either.
        """
        port = STATE.get("port")
        ours = {f"http://127.0.0.1:{port}", f"http://localhost:{port}"}
        ok_hosts = {f"127.0.0.1:{port}", f"localhost:{port}"}
        origin = self.headers.get("Origin")
        if origin is not None and origin not in ours:
            return False
        host = (self.headers.get("Host") or "").strip().lower()
        return host in ok_hosts

    # Class-level default so the attribute always exists, whatever order a
    # future handler does things in -- `_close_db` must never be the thing
    # that raises while unwinding someone else's exception.
    _conn = None

    # This request's own connection, opened on first use `[IMPL-SUI-045]`.
    #
    # Lazy rather than opened up front, for two reasons. Most routes here
    # serve a static file or read `STATE["jobs"]` and touch no library at
    # all, so opening one for them would be pure cost. And `stream()` sits
    # among the API routes but runs for up to fifteen minutes -- opening a
    # connection before the dispatch below would pin one open for that whole
    # time, which is the very thing this change exists to stop.
    def _db(self):
        if self._conn is None:
            self._conn = ro(STATE["path"])
        return self._conn

    def _close_db(self):
        if self._conn is not None:
            self._conn.close()
            self._conn = None

    def send_pending_audio(self, sha: str):
        """A waiting file, to listen to before deciding [REQ-AND-289]. Ranges
        honoured, so the page's player can seek."""
        pdir = pendingmod.pending_dir(STATE["library"] or STATE["path"])
        match = [e for e in pendingmod.entries(pdir) if e["sha"] == sha]
        if not match or not os.path.isfile(match[0]["audio"]):
            return self.send_error(404)
        path = match[0]["audio"]
        size = os.path.getsize(path)
        start, end = 0, size - 1
        rng = self.headers.get("Range", "")
        if rng.startswith("bytes="):
            a, _, b = rng[6:].partition("-")
            start = int(a) if a else max(0, size - int(b or 0))
            end = int(b) if a and b else end
        self.send_response(206 if rng else 200)
        self.send_header("Content-Type", "audio/mpeg" if path.lower().endswith(".mp3") else "application/octet-stream")
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Length", str(end - start + 1))
        if rng:
            self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
        self.end_headers()
        with open(path, "rb") as fh:
            fh.seek(start)
            left = end - start + 1
            while left > 0:
                chunk = fh.read(min(left, 1 << 16))
                if not chunk:
                    break
                self.wfile.write(chunk)
                left -= len(chunk)

    def send_file(self, name, ctype):
        path = os.path.join(WEB, name)
        if not os.path.isfile(path):
            return self.send_error(404)
        with open(path, "rb") as fh:
            body = fh.read()
        for token, value in fleet_targets().items():
            body = body.replace(token.encode(), value.encode())
        # **The player's address is resolved, never typed into the page**
        # `[GDE-CLI-090]`, `[GDE-ARC-033]`. `jobs.html` used to carry
        # `http://127.0.0.1:5720` as literal text, so a fleet that had moved
        # off the default port handed the operator a prefilled field that was
        # quietly wrong. `lempi_control.LEMPI_PORT` is already on the
        # resolution chain -- `LEMPI_PORT` if set, else the guarded default
        # mirrored from `default_port!` -- so substituting here means the
        # field follows the port wherever it goes, including for a reader who
        # never knew there was a default.
        if b"{{PLAYER_URL}}" in body:
            url = "http://127.0.0.1:%d" % lempi_control.LEMPI_PORT
            body = body.replace(b"{{PLAYER_URL}}", url.encode())
        self.send_response(200)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-cache")
        self.end_headers()
        self.wfile.write(body)

    # -- the Sync page [SPEC-STAR-120..128] --------------------------------
    # Thin on purpose: everything that decides anything is `star_sync.py`'s,
    # reached through `sync_console.py`, and the stages are jobs.

    def _sync_get(self, p, qs):
        plan, why = sync_console.load_plan()
        if plan is None:
            return self.send_json({"plan": False, "why": why})
        run = sync_console.newest(plan)
        one = lambda k, d="": (qs.get(k) or [d])[0]                       # noqa: E731
        if p == "/api/sync/state":
            return self.send_json(dict(sync_console.state(plan), plan=True))
        if run is None:
            return self.send_json({"error": "there is no run yet: take a snapshot"}, code=404)
        if p == "/api/sync/items":
            try:
                return self.send_json(sync_console.items_page(
                    run, self._db(), kind=one("kind") or None, table=one("table") or None, node=one("node") or None,
                    status=one("status") or None, after=int(one("after", "0")), limit=min(int(one("limit", "100")), 500)))
            except SystemExit as err:
                return self.send_json({"error": str(err)}, code=404)
        if p == "/api/sync/summary":
            return self.send_json(sync_console.summary(run))
        if p == "/api/sync/integrity":                     # [SPEC-LNK-060]
            return self.send_json(sync_console.links_page(run))
        return self.send_error(404)

    def _sync_post(self, p):
        plan, why = sync_console.load_plan()
        if plan is None:
            return self.send_json({"error": why}, code=409)
        run = sync_console.newest(plan)
        body = self.json_body()
        if body is None:
            return self.send_json({"error": "expected a JSON object"}, code=400)
        if p == "/api/sync/stage":
            target, why = sync_console.stage_target(plan, run, body.get("stage", ""), list(body.get("nodes") or []))
            if target is None:
                return self.send_json({"error": why}, code=409)
            return self.send_json({"job_id": STATE["jobs"].submit("star-sync", target)})
        if p == "/api/sync/channel/start":
            # A phone's patch is fetched, not sent [REQ-AND-330]: start what it is fetched from.
            try:
                return self.send_json(sync_console.start_channel(plan))
            except SystemExit as err:
                return self.send_json({"error": str(err)}, code=409)
        if run is None:
            return self.send_json({"error": "there is no run yet: take a snapshot"}, code=404)
        try:
            if p == "/api/sync/verdicts":
                return self.send_json(sync_console.set_verdicts(run, body.get("verdicts") or {}))
            if p == "/api/sync/approve-all":
                return self.send_json({"approved": sync_console.ss.approve_all(run, "approve-all")})
            if p == "/api/sync/integrity":
                return self.send_json(sync_console.set_links(run, body))
        except SystemExit as err:
            return self.send_json({"error": str(err)}, code=409)
        return self.send_error(404)

    # GET only. There is no `do_POST` in this file and that is the stage 2
    # safety claim in its most direct form `[IMPL-SUI-040]`.
    def do_GET(self):
        u = urlparse(self.path)
        p, qs = u.path, parse_qs(u.query)
        self._conn = None
        # A GET is guarded too `[SPEC-SEC-050]`: without the Host check a
        # DNS-rebinding page (Host = the attacker's name, resolving to 127.0.0.1)
        # could read the library, the real `user@host` peers, job logs and audio.
        # A page load and a same-origin fetch pass; a foreign Host or Origin does
        # not. `/api/handoff/ensure` was moved to POST so an `<img>` (which sends
        # no Origin) cannot start a player. Three GETs still run ssh to the
        # *stored* peers -- `/api/profile/*/remote`, `/api/profile/*/flag`,
        # `/api/peers/reachable` -- so an `<img>` can still trigger those (no
        # attacker-chosen host, so the effect is a peer ssh, not command
        # execution) `[SPEC-SEC-050]`. They go away with the ssh removal
        # that closes C1 links 2-3; until then they are known exceptions.
        if not self._same_origin():
            return self.send_json({"error": "cross-site request refused"}, code=403)
        try:
            if p == "/":
                return self.send_file("index.html", "text/html; charset=utf-8")
            if p == "/folder":
                return self.send_file("folder.html", "text/html; charset=utf-8")
            if p.startswith("/profile/"):
                return self.send_file("profile.html", "text/html; charset=utf-8")
            if p == "/finish":
                return self.send_file("finish.html", "text/html; charset=utf-8")
            if p == "/api/finish/folders":
                # [SPEC-FIN-020]: every folder with a track still unnamed or
                # not yet analyzed, newest first.
                return self.send_json(finish_folder.folders(self._db()))
            if p == "/api/finish/status":
                folder = (qs.get("folder") or [""])[0].strip()
                if not folder:
                    return self.send_json({"error": "name a folder"}, code=400)
                return self.send_json(finish_folder.status(
                    self._db(), folder, finish_folder.works_cache_for(STATE["path"])))
            if p == "/api/finish/tracks":
                # [SPEC-FIN-085]: each file as the local-edition form shows it.
                folder = (qs.get("folder") or [""])[0].strip()
                if not folder:
                    return self.send_json({"error": "name a folder"}, code=400)
                return self.send_json(finish_folder.tracks(self._db(), folder))
            m = re.fullmatch(r"/passage/([0-9a-f]{32})", p)
            if m:
                # From Lempi's passage page, by uid [SPEC-HOLD-045]: on to
                # this passage's profile, under the number this library gives it.
                pid = passage_by_uid(self._db(), m.group(1))
                if pid is None:
                    return self.send_error(404, "No passage in this library has that uid")
                self.send_response(302)
                self.send_header("Location", f"/profile/{pid}")
                self.send_header("Content-Length", "0")
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                return
            if p == "/console.css":
                return self.send_file("console.css", "text/css; charset=utf-8")
            if p == "/console.js":
                return self.send_file("console.js", "application/javascript; charset=utf-8")

            if p == "/intake":
                return self.send_file("intake.html", "text/html; charset=utf-8")
            if p == "/api/intake":
                # What waits for a person [REQ-AND-289], [SPEC048]: each file's
                # note as the intake and `pending.py identify` wrote it.
                pdir = pendingmod.pending_dir(STATE["library"] or STATE["path"])
                decided = {w: len([n for n in os.listdir(os.path.join(pdir, w)) if n.endswith(".json")])
                           if os.path.isdir(os.path.join(pdir, w)) else 0 for w in pendingmod.DONE}
                return self.send_json({"waiting": pendingmod.entries(pdir), "decided": decided,
                                       "root": (STATE["roots"] or [""])[0], "folder": pdir})
            if p == "/api/export/phones":
                # [REQ-AND-235]: the mesh's phones, what each last said it has
                # free, and the bundle waiting for it, if any.
                mdir = meshmod.mesh_dir(STATE["library"] or STATE["path"])
                if not meshmod.initialised(mdir):
                    return self.send_json({"phones": [], "confirm_at": member_bundles.CONFIRM_AT,
                                           "refuse_at": member_bundles.REFUSE_AT,
                                           "batch_bytes": member_bundles.BATCH_BYTES})
                phones = [{"fingerprint": m["fingerprint"], "name": m["name"],
                           "storage": member_bundles.storage(mdir, m["fingerprint"]),
                           "holds": member_bundles.holds(mdir, m["fingerprint"]),
                           "offer": member_bundles.status(mdir, m["fingerprint"]),
                           "transfer": member_bundles.transfer(mdir, m["fingerprint"])}
                          for m in meshmod.roster(mdir)["members"] if m["role"] == "phone"]
                return self.send_json({"phones": phones, "confirm_at": member_bundles.CONFIRM_AT,
                                       "refuse_at": member_bundles.REFUSE_AT,
                                           "batch_bytes": member_bundles.BATCH_BYTES})
            if p == "/api/programmes":
                # [SPEC-PGM-440]: the hub's library of programmes, which node
                # runs which, and the programme the hub's own player runs now,
                # the one a person may keep as a version.
                c = programmesmod.connect(STATE["path"])
                try:
                    mdir = meshmod.mesh_dir(STATE["library"] or STATE["path"])
                    mesh_ok = meshmod.initialised(mdir)
                    out = programmesmod.standing(c, mdir if mesh_ok else None, STATE["path"])
                finally:
                    c.close()
                out["members"] = ([{k: m[k] for k in ("fingerprint", "name", "role")}
                                   for m in meshmod.roster(mdir)["members"]] if mesh_ok else [])
                try:
                    name, slots = programmesmod.read_listener(STATE["listener"])
                    out["hub_player"] = {"name": name, "slots": len(slots),
                                         "fingerprint": programmesmod.fingerprint(slots), "file": STATE["listener"],
                                         "unflavored": programmesmod.unflavored(STATE["path"], slots)}
                except Exception as e:
                    out["hub_player"] = {"error": f"{STATE['listener']}: {e}"}
                return self.send_json(out)
            if p == "/api/mesh":
                # [SPEC049]: the roster and the enrolments in progress, read
                # from `mesh/` beside the library. Written only by jobs.
                mdir = meshmod.mesh_dir(STATE["library"] or STATE["path"])
                if not meshmod.initialised(mdir):
                    return self.send_json({"initialised": False})
                r = meshmod.roster(mdir)
                return self.send_json({
                    "initialised": True, "mesh": {k: r["mesh"][k] for k in ("name", "fingerprint")},
                    "version": r["version"],
                    # What the hub sends each phone [SPEC-WLM-010], beside it.
                    "members": [dict({k: m[k] for k in ("fingerprint", "name", "role", "enrolled_at")},
                                     **({"holds": member_bundles.holds(mdir, m["fingerprint"])["holds"],
                                         # The build it last said it runs [SPEC-WLM-080].
                                         "runs": {k: (member_bundles.storage(mdir, m["fingerprint"]) or {}).get(k)
                                                  for k in ("app_version", "app_version_code", "version_since")}}
                                        if m["role"] == "phone" else {}))
                                for m in r["members"]],
                    "sessions": meshmod.sessions(mdir)})
            if p == "/api/mesh/discover":
                # [SPEC050]: who answers on this network segment. Read-only,
                # and a list only: nothing is enrolled because it answered.
                import discovery
                mdir = meshmod.mesh_dir(STATE["library"] or STATE["path"])
                members = ({m["fingerprint"] for m in meshmod.roster(mdir)["members"]}
                           if meshmod.initialised(mdir) else set())
                found = discovery.query("candidates")
                online = {}
                if meshmod.initialised(mdir):
                    import base64
                    r = meshmod.roster(mdir)
                    online = {a["fingerprint"]: a["address"] for a in discovery.query(
                        "members", mesh_fp=r["mesh"]["fingerprint"], key=base64.b64decode(r["discovery_key"]))}
                return self.send_json({"candidates": [dict(a, member=a["fingerprint"] in members) for a in found],
                                       "online": online, "asked_at": time.strftime("%H:%M:%S")})
            if p.startswith("/intake/audio/"):
                return self.send_pending_audio(p.rsplit("/", 1)[-1])
            if p == "/api/totals":
                return self.send_json({"totals": totals(self._db()),
                                       "coverage": completeness(self._db())})
            if p == "/api/pending":
                return self.send_json(pending_counts(self._db()))
            if p == "/api/pending/detail":
                # Step one of two. Read-only, and the only thing that makes
                # the second step meaningful `[REQ-VIS-275]`.
                return self.send_json(pending_detail(self._db()))
            if p == "/api/library":
                return self.send_json(library(
                    self._db(), q=(qs.get("q") or [""])[0],
                    facet=(qs.get("facet") or [""])[0]))
            if p.startswith("/api/profile/") and p.endswith("/remote"):
                pid = int(p.split("/")[3])
                return self.send_json(remote_status(self._db(), pid))
            if p.startswith("/api/profile/") and p.endswith("/flag"):
                pid = int(p.split("/")[3])
                return self.send_json(flag_sync_status(self._db(), pid))
            if p.startswith("/api/profile/"):
                pid = int(p.rsplit("/", 1)[-1])
                d = profile(self._db(), pid)
                return self.send_json(d) if d else self.send_error(404)
            if p == "/jobs":
                return self.send_file("jobs.html", "text/html; charset=utf-8")
            if p == "/import":
                return self.send_file("import.html", "text/html; charset=utf-8")
            if p == "/api/import/guide":
                # [SPEC-CDI-070]: GUIDE037, rendered for the panel -- one source.
                return self.send_json({"html": cd_import.guide_html(), "anchors": cd_import.ANCHORS})
            if p == "/api/import/files":
                # [SPEC-CDI-060]: the album files a person can split, by what
                # they type -- the library's own files, read only.
                return self.send_json(split_files(self._db(), (qs.get("q") or [""])[0]))
            if p == "/api/import/split/passages":
                return self.send_json(file_passages(self._db(), (qs.get("file") or [""])[0]))
            if p == "/api/import/state":
                # [SPEC-CDI-025..035]: the ripper's setup ticked off, and the rips in
                # the inbox. Read-only: a refresh every few seconds is harmless.
                return self.send_json(import_state())
            if p == "/export":
                return self.send_file("export.html", "text/html; charset=utf-8")
            if p == "/phone":
                return self.send_file("phone.html", "text/html; charset=utf-8")
            if p == "/api/phone/files":
                # [SPEC-PHF-040]: the library's files, read here as every view
                # reads them, each with its choice from the sidecar.
                try:
                    return self.send_json(phone_files.browse(
                        self._db(), STATE["path"], (qs.get("q") or [""])[0], (qs.get("show") or ["all"])[0],
                        int((qs.get("offset") or ["0"])[0]), int((qs.get("limit") or ["200"])[0])))
                except ValueError as e:
                    return self.send_json({"error": str(e)}, code=400)
            if p == "/flags":
                return self.send_file("flags.html", "text/html; charset=utf-8")
            if p == "/api/flags":
                return self.send_json(flags(self._db()))
            if p == "/mesh":
                return self.send_file("mesh.html", "text/html; charset=utf-8")
            if p == "/programmes":
                return self.send_file("programmes.html", "text/html; charset=utf-8")
            if p == "/sync":
                return self.send_file("sync.html", "text/html; charset=utf-8")
            if p.startswith("/api/sync/"):
                return self._sync_get(p, qs)
            if p == "/api/peers":
                # `active` is which peer a pull reads, and it is not a column:
                # `remote_config.sync_remote` has always been that, and giving
                # the radio group its own second source of truth is how the two
                # come to disagree. Derived, so they cannot.
                active = STATE["jobs"].get_remote()
                peers = STATE["jobs"].list_peers()
                for peer in peers:
                    peer["active"] = (peer["remote"] == active)
                return self.send_json(peers)
            if p == "/api/peers/reachable":
                # Asked separately from the list, and never as part of it: a
                # peer that is down costs this route two seconds, and the list
                # itself has to stay instant or the page cannot render before
                # the slowest node on the shelf answers. Probed in parallel
                # for the same reason.
                peers = STATE["jobs"].list_peers()
                out = {}
                threads = []

                def probe(peer):
                    out[peer["name"]] = lempi_control.peer_reachable(peer["remote"])

                for peer in peers:
                    t = threading.Thread(target=probe, args=(peer,), daemon=True)
                    t.start()
                    threads.append(t)
                for t in threads:
                    t.join(timeout=4)
                return self.send_json(out)
            if p == "/system":
                return self.send_file("system.html", "text/html; charset=utf-8")
            if p == "/api/system":
                return self.send_json(system_status())
            if p == "/api/remote":
                return self.send_json({"remote": STATE["jobs"].get_remote()})
            if p == "/api/jobs":
                return self.send_json(STATE["jobs"].recent())
            if p == "/api/verify/last":
                # [GDE-INT-115]: the newest verification of the library, as kept.
                import verify_library
                return self.send_json({"last": verify_library.newest(STATE["library"])})
            if p == "/api/analysis/missing":
                # What flavor and amplitude analysis have not reached, by album
                # folder -- counted by each tool's own rule, so the list names
                # only what Analyse what's missing can clear. Read-only.
                return self.send_json(analysis_gaps.missing(self._db()))
            if p.startswith("/api/jobs/") and p.endswith("/stream"):
                return self.stream(int(p.split("/")[3]))
            if p.startswith("/api/jobs/"):
                d = STATE["jobs"].job(int(p.rsplit("/", 1)[-1]))
                return self.send_json(d) if d else self.send_error(404)
            if p == "/api/folder/scan":
                # Read-only and idempotent, so GET rather than the POST the
                # route sketch showed: a refresh must be harmless, and the
                # expensive half (hashing) is a job, not this.
                if STATE["scan"] is None or "refresh" in qs:
                    STATE["scan"] = scan(self._db(), STATE["roots"])
                    STATE["scanned_at"] = time.time()
                return self.send_json(STATE["scan"])
            self.send_error(404)
        except BrokenPipeError:
            pass
        except Exception as e:  # a failed query must report, never render empty
            self.send_json({"error": f"{type(e).__name__}: {e}"}, code=500)
        finally:
            # Whatever happened, this request's connection goes back. Held
            # open it would be the old shared handle again, one per thread.
            self._close_db()

    # Server-sent events, not a WebSocket. A job emits progress in one
    # direction and takes its commands as POSTs, so a duplex socket would be
    # machinery for a direction nothing uses `[SPEC-SUI-030]`.
    def stream(self, job_id: int):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        after, idle = 0, 0
        try:
            while idle < 900:            # ~15 min of nothing, then let go
                evs = STATE["jobs"].events_since(job_id, after)
                for e in evs:
                    after = e["event_id"]
                    self.wfile.write(f"data: {json.dumps(e, default=str)}\n\n".encode())
                    self.wfile.flush()
                    if e["kind"] == "done":
                        return
                idle = 0 if evs else idle + 1
                time.sleep(1)
        except (BrokenPipeError, ConnectionAbortedError, ConnectionResetError):
            pass          # the page went away; the job does not care

    # Stage 3's writes. Note what is NOT here: nothing in this file opens the
    # library for writing. These start jobs, and the jobs run the same CLIs a
    # person runs `[SPEC-SUI-015]`.
    def do_POST(self):
        u = urlparse(self.path)
        p = u.path
        self._conn = None
        if not self._same_origin():
            return self.send_json({"error": "cross-site request refused"}, code=403)
        # [SPEC-STAR-126]: while the hub's own pair is patched from here, this
        # console writes nothing of its own. A job's stop, and the sync page's
        # own routes, still answer.
        if sync_console.locked() and not (p.startswith("/api/sync/") or p.startswith("/api/jobs/")):
            return self.send_json({"error": "the console is patching the hub's pair for a star sync; "
                                            "try again when it has finished"}, code=409)
        try:
            if p.startswith("/api/sync/"):
                return self._sync_post(p)
            if p == "/api/phone/file":
                # [SPEC-PHF-040]: one file's choice, written to the sidecar by
                # `phone_files`, never to the library. The file must be one
                # the library holds, so a stale page cannot record a stranger.
                b = self.json_body() or {}
                md5 = str(b.get("audio_md5") or "").strip().lower()
                if not isinstance(b.get("to_phone"), bool):
                    return self.send_json({"error": "to_phone must be true or false"}, code=400)
                if not self._db().execute("SELECT 1 FROM files WHERE audio_md5 = ?", (md5,)).fetchone():
                    return self.send_json({"error": "no such file in the library"}, code=404)
                return self.send_json(phone_files.set_file(STATE["path"], md5, b["to_phone"]))
            if p.startswith("/api/profile/") and p.endswith("/accept-remote"):
                # [SPEC-DF-116..117]'s one deliberate exception to "the
                # console never writes the library" -- the anchor is
                # resolved server-side, fresh, from `pid`, never trusted from
                # the client, so a stale page cannot aim a write at the
                # wrong row.
                pid = int(p.split("/")[3])
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                payload = json.loads(body or b"{}") or {}
                kind, value = payload.get("kind"), payload.get("value")
                if kind not in ("id_review", "boundary_review") or not isinstance(value, dict):
                    return self.send_json(
                        {"error": "expected {kind: id_review|boundary_review, value: {...}}"}, code=400)
                row = self._db().execute(
                    "SELECT passage_uid FROM passages WHERE passage_id=?1", (pid,)).fetchone()
                if row is None or not row["passage_uid"]:
                    return self.send_json({"error": f"no such passage, or none with a uid: {pid}"}, code=404)
                anchor = {"passage_uid": row["passage_uid"]}   # by uid [IMPL-UID-074]
                target = json.dumps({"kind": kind, "anchor": anchor, "value": value})
                return self.send_json({"job_id": STATE["jobs"].submit("accept-remote", target)})
            if p.startswith("/api/profile/") and p.endswith("/unflag"):
                # Not a job `[SPEC-SUI-080]`: unlike every write that model
                # wraps, nothing here spawns a Python tool against a
                # database at all -- both writes happen inside Lempi's own
                # process, over HTTP, synchronously, in the same request/
                # response cycle `_peek()`'s own remote check already uses.
                pid = int(p.split("/")[3])
                if self._db().execute("SELECT 1 FROM passages WHERE passage_id=?1",
                                      (pid,)).fetchone() is None:
                    return self.send_json({"error": f"no such passage: {pid}"}, code=404)
                return self.send_json(unflag_everywhere(self._db(), pid))
            if p == "/api/flags/unflag":
                # The Flags list's own "unflag" button `[REQ-VIS-265]` --
                # given directly, not resolved through a passage, so a row
                # `flags()` already reports as "no longer resolvable" can
                # still be cleared. See `unflag_subject_everywhere`'s own
                # doc for what it can and cannot promise for a
                # `passage`-kind subject specifically.
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                payload = json.loads(body or b"{}") or {}
                kind, subject_id = payload.get("kind"), payload.get("subject_id")
                if kind not in ("recording", "passage") or not subject_id:
                    return self.send_json(
                        {"error": "expected {kind: recording|passage, subject_id: ...}"}, code=400)
                return self.send_json(unflag_subject_everywhere(kind, str(subject_id)))
            if p == "/api/import/inbox":
                # [SPEC-CDI-020]: the one folder rips go into, chosen once.
                path = (self.json_body() or {}).get("path", "").strip()
                if not path or not os.path.isabs(path):
                    return self.send_json({"error": "a full folder path, please"}, code=400)
                cd_import.set_inbox(STATE["jobs"].sidecar, path)
                return self.send_json(import_state())
            if p == "/api/import/preview":
                # [SPEC-CDI-040]: a loose rip gets its own folder, then the
                # preview job looks it up -- nothing encoded, nothing written.
                rid = (self.json_body() or {}).get("id", "")
                try:
                    folder = cd_import.stage(import_inbox(), rid)
                except (ValueError, OSError) as e:
                    return self.send_json({"error": str(e)}, code=400)
                job = STATE["jobs"].submit("cd-preview", json.dumps({"folder": folder}))
                # Staging moved a loose rip into its own folder: its id is now
                # that folder's CUE, which the page re-keys its open card to.
                new_id = cd_import.staged_id(import_inbox(), folder, rid)
                return self.send_json({"job_id": job, "folder": folder, "id": new_id})
            if p == "/api/import/add":
                # [SPEC-CDI-050]: the chosen edition and folder name, relative
                # to the music folder and never out of it.
                b = self.json_body() or {}
                root = (STATE["roots"] or [""])[0]
                folder, name = b.get("folder", ""), (b.get("into") or "").strip()
                inbox = os.path.abspath(import_inbox())
                if not folder or os.path.commonpath([os.path.abspath(folder), inbox]) != inbox:
                    return self.send_json({"error": "not a rip in the inbox"}, code=400)
                if not root or not name or os.path.isabs(name) or ".." in name.replace("\\", "/").split("/"):
                    return self.send_json({"error": "the album folder must be a name inside the music folder"},
                                          code=400)
                # [SPEC-NAM-070]: `makedirs` would make one, and the album would
                # be filed somewhere nothing else looks.
                if not os.path.isdir(root):
                    return self.send_json({"error": f"the music folder {root!r} does not exist -- check the "
                                           "console's --root and that its drive is connected; nothing was moved"},
                                          code=400)
                # [SPEC-PNM-020]: each part spelled as a folder already there
                # spells it, so `Alice in Chains` lands in `Alice In Chains`
                # and the catalogue records the disk's spelling.
                into = os.path.join(root, *portable_names.place(root, re.split(r"[\\/]+", name)))
                # [SPEC-CDI-096]: the occasions ticked for the whole disc --
                # only the known ones, and only when ticked.
                occasions = [o for o in b.get("occasions") or [] if o in ("christmas", "childrens")]
                job = STATE["jobs"].submit("cd-rip", json.dumps(
                    {"folder": folder, "release": b.get("release") or None, "into": into,
                     "occasions": occasions,
                     # [SPEC-CDI-047]: a second copy only when asked, in so many words.
                     "duplicate_ok": b.get("duplicate_ok") is True,
                     # [SPEC-RIP-114]: the whole disc as one passage, when ticked.
                     "whole_disc": b.get("whole_disc") is True,
                     # [SPEC-SIL-060]: silent tracks as tracks, when unticked.
                     "silence_as_tracks": b.get("silence_as_tracks") is True,
                     # [SPEC-RIP-092]: each hidden span ticked to be joined to
                     # its track, by its start; whole numbers only.
                     "fold": [s for s in b.get("fold") or [] if isinstance(s, int) and not isinstance(s, bool)],
                     # [SPEC-AGN-035]: into an earlier rip's folder, the tracks
                     # kept from it, as chosen on the card; absent, the logs decide.
                     "keep_earlier": [n for n in b["keep_earlier"] if isinstance(n, int) and not isinstance(n, bool)]
                     if isinstance(b.get("keep_earlier"), list) else None}))
                return self.send_json({"job_id": job, "into": into})
            if p in ("/api/import/split/find", "/api/import/split/preview", "/api/import/split/commit"):
                # [SPEC-CDI-060]: find the album's release; show the cuts; split.
                b = self.json_body() or {}
                path = b.get("file") or ""
                if not self._db().execute("SELECT 1 FROM files WHERE path = ?1", (path,)).fetchone():
                    return self.send_json({"error": "that file is not in the library"}, code=400)
                if p.endswith("/find"):
                    job = STATE["jobs"].submit("split-find", json.dumps({"file": path, "query": b.get("query")}))
                    return self.send_json({"job_id": job})
                expect = str(b.get("expect") or "")
                if not re.fullmatch(r"\d+(\.\d+)?(,\d+(\.\d+)?)*", expect):
                    return self.send_json({"error": "the track lengths, in seconds, separated by commas"}, code=400)
                kind = "split-preview" if p.endswith("/preview") else "segment-dao"
                job = STATE["jobs"].submit(kind, json.dumps({"file": path, "expect": expect}))
                return self.send_json({"job_id": job})
            if p == "/api/induct/propose":
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                folder = (json.loads(body or b"{}") or {}).get("folder", "")
                if not folder or not os.path.isdir(folder):
                    return self.send_json({"error": f"not a folder: {folder}"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit("propose", folder)})
            if p.startswith("/api/programmes/"):
                # [SPEC-PGM-440]: a person keeps the hub player's programme as
                # a version, and assigns one to a node. A phone is handed it
                # when it asks; a player at once, in the background, signed on
                # its own port [SPEC-PGM-310].
                b = self.json_body() or {}
                c = programmesmod.connect(STATE["path"])
                try:
                    if p == "/api/programmes/from-listener":
                        recorded, slots = programmesmod.read_listener(STATE["listener"])
                        name = str(b.get("name") or recorded or "").strip()
                        if not name:
                            return self.send_json({"error": "the hub's player runs an unnamed programme; name it"},
                                                  code=400)
                        return self.send_json(programmesmod.store(c, name, slots, f"the hub's player, {STATE['listener']}"))
                    if p in ("/api/programmes/assign", "/api/programmes/unassign"):
                        mdir = meshmod.mesh_dir(STATE["library"] or STATE["path"])
                        fp = str(b.get("member") or "")
                        if not meshmod.initialised(mdir) or not meshmod.member(mdir, fp):
                            return self.send_json({"error": "not a member of this mesh"}, code=400)
                        if p.endswith("/unassign"):
                            return self.send_json({"ok": programmesmod.unassign(c, fp)})
                        out = programmesmod.assign(c, fp, str(b.get("programme") or ""))
                        if meshmod.member(mdir, fp)["role"] == "player":
                            threading.Thread(target=hand_programmes, args=(mdir, fp), daemon=True).start()
                        return self.send_json(out)
                except ValueError as e:
                    return self.send_json({"error": str(e)}, code=400)
                finally:
                    c.close()
                return self.send_json({"error": "unknown"}, code=404)
            if p.startswith("/api/mesh/"):
                # [SPEC049]. Creating the mesh is a job. Accept, reject and
                # remove are done here and at once: they touch the mesh files,
                # never the library, and one queued behind a waiting invitation
                # was never reached -- found 2026-09-28, the console's job queue
                # being one at a time. An invitation waits minutes for two
                # people, so it runs as its own process, not as a job.
                parts = p.strip("/").split("/")
                hexish = lambda s: bool(s) and all(c in "0123456789abcdef" for c in s)  # noqa: E731
                mdir = meshmod.mesh_dir(STATE["library"] or STATE["path"])
                if parts[2:] == ["init"]:
                    n = int(self.headers.get("Content-Length") or 0)
                    b = json.loads(self.rfile.read(n) or b"{}") if 0 < n < 4096 else {}
                    if not str(b.get("mesh", "")).strip():
                        return self.send_json({"error": "name the mesh"}, code=400)
                    args = ["init", "--mesh", str(b["mesh"]).strip()]
                    if str(b.get("name", "")).strip():
                        args += ["--name", str(b["name"]).strip()]
                    return self.send_json({"job_id": STATE["jobs"].submit("mesh", json.dumps(args))})
                # After a change the roster goes to every player, in the
                # background: a player keeps the version it holds until told
                # [SPEC-MTR-120], and after a removal it is found by the
                # discovery key it still holds.
                def push(key=None):
                    threading.Thread(target=meshmod.push_roster, args=(mdir, key), daemon=True).start()
                try:
                    if len(parts) == 5 and parts[2] == "enrol" and parts[4] in ("accept", "reject") and hexish(parts[3]):
                        s = (meshmod.accept if parts[4] == "accept" else meshmod.reject)(mdir, parts[3])
                        if s["state"] == "accepted":
                            push()
                        return self.send_json({"state": s["state"]})
                    if len(parts) == 5 and parts[2] == "member" and parts[4] == "remove" and hexish(parts[3]):
                        import base64
                        before = base64.b64decode(meshmod.roster(mdir)["discovery_key"])
                        v = meshmod.remove(mdir, parts[3])["version"]
                        push(before)
                        return self.send_json({"version": v})
                except SystemExit as e:
                    return self.send_json({"error": str(e)}, code=409)
                if parts[2:] == ["invite"]:
                    n = int(self.headers.get("Content-Length") or 0)
                    b = json.loads(self.rfile.read(n) or b"{}") if 0 < n < 4096 else {}
                    address, port = str(b.get("address", "")), int(b.get("port") or 5720)
                    if not address or not all(c in "0123456789." for c in address):
                        return self.send_json({"error": "not an address"}, code=400)
                    logs = os.path.join(mdir, "invites")
                    os.makedirs(logs, exist_ok=True)
                    log = os.path.join(logs, f"{address}.log")
                    with open(log, "w", encoding="utf-8") as fh:
                        subprocess.Popen([sys.executable, "-u", os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                                                             "mesh.py"),
                                          STATE["library"] or STATE["path"], "invite", address, "--port", str(port)],
                                         stdout=fh, stderr=subprocess.STDOUT, cwd=ROOT)
                    return self.send_json({"inviting": address, "log": log})
                return self.send_json({"error": "unknown"}, code=404)
            if p.startswith("/api/intake/"):
                # A person's decision on a waiting file, run as a job: the
                # same `pending.py` command a person could type [SPEC-SUI-015].
                parts = p.split("/")
                if len(parts) != 5 or parts[4] not in ("identify", "induct", "reject", "repair"):
                    return self.send_json({"error": "unknown"}, code=404)
                sha, action = parts[3], parts[4]
                if not all(ch in "0123456789abcdef" for ch in sha) or len(sha) != 64:
                    return self.send_json({"error": "not a byte hash"}, code=400)
                root = (STATE["roots"] or [""])[0]
                if action == "induct" and not os.path.isdir(root):
                    return self.send_json({"error": "no music folder: start the console with --root"}, code=400)
                target = json.dumps({"sha": sha, "action": action, "root": root})
                return self.send_json({"job_id": STATE["jobs"].submit("pending", target)})
            if p.startswith("/api/induct/") and p.endswith("/commit"):
                job_id = int(p.split("/")[3])
                prev = STATE["jobs"].job(job_id)
                # Confirm the plan that was read, not the folder as it is now
                # `[SPEC-SUI-070]`.
                if not prev or prev["kind"] != "propose" or prev["state"] != "done":
                    return self.send_json({"error": "no completed proposal to confirm"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit("induct", prev["target"])})
            if p == "/api/reanalyze":
                # No propose/plan step, unlike fresh induction `[SPEC-SUI-070]`
                # -- this folder is already known, there is no "new files
                # discovered" surprise to preview, only whether to retry what
                # `identify` already gave up on `[SPEC-SUI-214]`.
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                folder = (json.loads(body or b"{}") or {}).get("folder", "")
                if not folder or not os.path.isdir(folder):
                    return self.send_json({"error": f"not a folder: {folder}"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit("reanalyze", folder)})
            if p == "/api/verify/run":
                # [GDE-INT-115]: the library's files against their records, now.
                return self.send_json({"job_id": STATE["jobs"].submit("verify-library", "")})
            if p == "/api/analysis/run":
                # The whole library's missing flavor and amplitude, one job; never
                # `reanalyze`, which would re-fingerprint every passage as well.
                # With `folder`, one album's: the import page's *Finish analyzing*
                # for an add whose analysis did not finish [REQ-LIB-307].
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                folder = (json.loads(body or b"{}") or {}).get("folder", "") or ""
                if folder and not os.path.isdir(folder):
                    return self.send_json({"error": f"not a folder: {folder}"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit("analyze-missing", folder)})
            if p == "/api/analyze-amplitude":
                # `[SPEC-SA-075]`, deliberately opt-in -- see `jobs.py`'s own
                # `SKIPPED` entry for why this is never part of `/api/reanalyze`
                # or fresh induction. `folder` is optional here (unlike
                # `/api/reanalyze`'s own required one): an empty/absent value
                # means the whole library, matching `analyze_amplitude.py`'s
                # own CLI default.
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                folder = (json.loads(body or b"{}") or {}).get("folder", "") or ""
                if folder and not os.path.isdir(folder):
                    return self.send_json({"error": f"not a folder: {folder}"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit("analyze-amplitude", folder)})
            if p == "/api/passage-hold":
                # [SPEC-HOLD-010]: hold one passage back from the Program
                # Director, or let it go. A person's own decision, so it writes
                # at once -- through passage_hold.py, as a job, since this
                # process never writes the library itself.
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                req = json.loads(body or b"{}") or {}
                passage_id, hold = req.get("passage_id"), req.get("hold")
                if not isinstance(passage_id, int) or passage_id <= 0 or not isinstance(hold, bool):
                    return self.send_json({"error": "needs passage_id and hold (true or false)"}, code=400)
                target = json.dumps({"passage_id": passage_id, "hold": hold,
                                     "why": str(req.get("why") or "").strip()[:200]})
                return self.send_json({"job_id": STATE["jobs"].submit("passage-hold", target)})
            if p == "/api/analyze-flavor":
                # Scoped to one passage, not a folder -- refreshing flavor
                # after a boundary edit is a per-passage question, and
                # re-running extraction over an entire folder just to reach
                # one changed passage would redo work on everything else
                # that is already cached and unaffected.
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                passage_id = (json.loads(body or b"{}") or {}).get("passage_id")
                if not isinstance(passage_id, int) or passage_id <= 0:
                    return self.send_json({"error": f"not a passage id: {passage_id!r}"}, code=400)
                return self.send_json(
                    {"job_id": STATE["jobs"].submit("analyze-flavor", str(passage_id))})
            if p == "/api/release/suggest":
                # Discovery only `[SPEC-SUI-215]` -- never touches
                # passage_recordings, so no confirmation step belongs here.
                # `query` is optional -- the "browse" half of the feature:
                # a person overriding the algorithm's own guessed search.
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                payload = json.loads(body or b"{}") or {}
                folder = payload.get("folder", "")
                if not folder or not os.path.isdir(folder):
                    return self.send_json({"error": f"not a folder: {folder}"}, code=400)
                target = json.dumps({"folder": folder, "query": payload.get("query") or None})
                return self.send_json({"job_id": STATE["jobs"].submit("suggest-release", target)})
            if p == "/api/release/accept":
                # The write half `[SPEC-SUI-215]` -- the one place this
                # feature touches the library, and only for whichever
                # release the operator actually picked, never automatically.
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                payload = json.loads(body or b"{}") or {}
                folder, release_mbid = payload.get("folder", ""), payload.get("release_mbid", "")
                if not folder or not os.path.isdir(folder):
                    return self.send_json({"error": f"not a folder: {folder}"}, code=400)
                if not release_mbid:
                    return self.send_json({"error": "no release_mbid given"}, code=400)
                target = json.dumps({"folder": folder, "release_mbid": release_mbid})
                return self.send_json({"job_id": STATE["jobs"].submit("accept-release", target)})
            if p == "/api/finish/run":
                # [SPEC-FIN-050]: the edition a person picked, and everything
                # that follows from it, as one job. The pick is the decision;
                # the job writes, through the tools, never this process.
                payload = self.json_body() or {}
                folder = str(payload.get("folder") or "").strip()
                release_mbid = str(payload.get("release_mbid") or "").strip().lower()
                if not folder or not os.path.isdir(folder):
                    return self.send_json({"error": f"not a folder: {folder}"}, code=400)
                # Or an edition MusicBrainz does not have, as the person named
                # it [SPEC-FIN-080]: its shape checked here, its fit to the
                # folder by the tool, which says why it refuses.
                local = None
                if payload.get("local") is not None:
                    local, why = local_edition.clean_spec(payload["local"])
                    if local is None:
                        return self.send_json({"error": why}, code=400)
                elif not finish_folder.MBID.match(release_mbid):
                    return self.send_json({"error": "release_mbid must be a MusicBrainz release id"}, code=400)
                if not finish_folder.status(self._db(), folder)["files"]:
                    return self.send_json({"error": f"no catalogued file lies directly in {folder}"}, code=400)
                target = json.dumps({"folder": os.path.normpath(folder), "local": local}, ensure_ascii=False)                     if local is not None else json.dumps({"folder": os.path.normpath(folder),
                                                          "release_mbid": release_mbid})
                return self.send_json({"job_id": STATE["jobs"].submit("finish-folder", target)})
            if p.startswith("/api/jobs/") and p.endswith("/stop"):
                return self.send_json({"stopped": STATE["jobs"].stop(int(p.split("/")[3]))})
            if p == "/api/remote":
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                remote = ((json.loads(body or b"{}") or {}).get("remote") or "").strip()
                if not remote or ":" not in remote:
                    return self.send_json({"error": "expected user@host:/path/to/listener.db"}, code=400)
                STATE["jobs"].set_remote(remote)
                return self.send_json({"remote": remote})
            if p == "/api/remote/pull":
                # Direction one `[SPEC-DF-109]`: lempi02w's own flags, resolved
                # against this library. A count of flags on recordings or
                # passages that do not exist here yet is the job's own
                # `result`, not an error.
                remote = STATE["jobs"].get_remote()
                if not remote:
                    return self.send_json({"error": "no remote configured yet"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit("remote-pull", remote)})
            if p == "/api/apply-reviews":
                # Step two of two `[REQ-LIB-175]`. The caller names the kinds
                # it just displayed, so this can never apply something the
                # person was not shown -- and `confirmed` must be explicit,
                # so a bare POST (a stray fetch, a replayed request, anything
                # automated) does nothing. Never chained to another job:
                # deliberate is the whole point of the button.
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                payload = json.loads(body or b"{}") or {}
                kinds = [k for k in (payload.get("kinds") or [])
                         if k in ("boundary", "id", "artist")]
                if not payload.get("confirmed"):
                    return self.send_json(
                        {"error": "not confirmed -- review the pending edits first"}, code=400)
                if not kinds:
                    return self.send_json({"error": "no review kinds named"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit(
                    "apply-reviews", json.dumps({"kinds": kinds}))})
            if p.startswith("/api/peers/") and p.endswith("/enabled"):
                # The push checkbox. Separate from `/activate` on purpose:
                # included-in-a-push and read-for-a-pull are different
                # questions about the same peer, and one node is commonly
                # one and not the other.
                name = unquote(p.split("/")[3])
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                payload = json.loads(body or b"{}") or {}
                STATE["jobs"].set_peer_enabled(name, bool(payload.get("enabled")))
                return self.send_json({"ok": True, "name": name,
                                       "enabled": bool(payload.get("enabled"))})
            if p == "/api/remote/push-all":
                # Every ticked peer, one job `[SPEC-MESH-090]`. The names are
                # resolved here rather than in the job so the log says what
                # was asked for even if a peer is deleted while it runs.
                names = [pe["name"] for pe in STATE["jobs"].peers_for_push()]
                if not names:
                    return self.send_json(
                        {"error": "no peers are ticked for push"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit(
                    "remote-push-all", json.dumps(names)), "peers": names})
            if p == "/api/remote/push":
                # Direction two `[SPEC-DF-108..112]`: whatever review edits
                # have accumulated locally, landed on the remote through its
                # own sqlite3 CLI. Batched -- only ever run on request.
                remote = STATE["jobs"].get_remote()
                if not remote:
                    return self.send_json({"error": "no remote configured yet"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit("remote-push", remote)})
            if p == "/api/peers":
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                payload = json.loads(body or b"{}") or {}
                name = (payload.get("name") or "").strip()
                remote = (payload.get("remote") or "").strip()
                # Optional: only a peer that has actually split
                # (`[IMPL002 §7.4]`) has a second path at all -- absent or
                # blank both mean "same file as remote", not an error.
                remote_listener = (payload.get("remote_listener") or "").strip() or None
                # Optional too: the speaker's own music folder, where a send
                # puts the audio [SPEC-STAR-094]. Absent keeps what is
                # recorded; blank clears it, back to beside the library.
                audio_root = payload.get("audio_root")
                if audio_root is not None:
                    audio_root = str(audio_root).strip()
                    if audio_root and not audio_root.startswith("/"):
                        return self.send_json({"error": "audio_root must be an absolute path on the speaker"},
                                              code=400)
                if not name or not remote or ":" not in remote:
                    return self.send_json(
                        {"error": "expected {name, remote: user@host:/path/to/library.db, "
                                  "remote_listener: user@host:/path/to/listener.db (optional)}"}, code=400)
                STATE["jobs"].upsert_peer(name, remote, remote_listener, audio_root)
                return self.send_json({"name": name, "remote": remote, "remote_listener": remote_listener,
                                       "audio_root": audio_root})
            if p.startswith("/api/peers/") and p.endswith("/delete"):
                name = p.split("/")[3]
                STATE["jobs"].delete_peer(name)
                return self.send_json({"deleted": name})
            if p.startswith("/api/peers/") and p.endswith("/activate"):
                # [SPEC-MESH-092]: this is the only thing that changes what
                # remote-pull/remote-push/sync-preferences act on -- those
                # three jobs are untouched, still reading remote_config.
                name = p.split("/")[3]
                remote = STATE["jobs"].activate_peer(name)
                if remote is None:
                    return self.send_json({"error": f"no such peer: {name}"}, code=404)
                return self.send_json({"remote": remote})
            if p == "/api/mesh/diff":
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                payload = json.loads(body or b"{}") or {}
                peer = next((pr for pr in STATE["jobs"].list_peers()
                             if pr["name"] == payload.get("peer")), None)
                if peer is None:
                    return self.send_json({"error": f"no such peer: {payload.get('peer')}"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit("mesh-diff", peer["remote"])})
            if p == "/api/mesh/resolve":
                # `key`/`choice`/`value` are resolved server-side into one
                # `target` for the job [SPEC-MESH-098] -- the client sends a
                # peer *name*, resolved to its remote here rather than
                # trusted, the same posture accept-remote already takes
                # toward its own anchor.
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                payload = json.loads(body or b"{}") or {}
                peer = next((pr for pr in STATE["jobs"].list_peers()
                             if pr["name"] == payload.get("peer")), None)
                if peer is None:
                    return self.send_json({"error": f"no such peer: {payload.get('peer')}"}, code=400)
                if payload.get("table") not in ("recordings", "passages") or not payload.get("key"):
                    return self.send_json({"error": "expected {peer, table, key, choice|value}"}, code=400)
                if "choice" in payload:
                    if payload["choice"] not in ("local", "peer"):
                        return self.send_json({"error": "choice must be 'local' or 'peer'"}, code=400)
                    target = json.dumps({"peer": peer["remote"], "table": payload["table"],
                                          "key": payload["key"], "choice": payload["choice"]})
                elif "value" in payload and isinstance(payload["value"], dict):
                    target = json.dumps({"peer": peer["remote"], "table": payload["table"],
                                          "key": payload["key"], "value": payload["value"]})
                else:
                    return self.send_json({"error": "expected choice: local|peer, or value: {...}"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit("mesh-resolve", target)})
            if p == "/api/remote/sync-preferences":
                # `[SPEC030]`: both directions in one job, last-write-wins by
                # `updated_at`, not a pull/push pair -- `listener_preferences`
                # has no baseline to fast-forward against, only a current
                # value and a timestamp.
                remote = STATE["jobs"].get_remote()
                if not remote:
                    return self.send_json({"error": "no remote configured yet"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit("sync-preferences", remote)})
            if p == "/api/export/send":
                # [SPEC-STAR-090]: send a built bundle to one speaker and import
                # it -- a dry run, or with "apply" the real thing. The speaker
                # is a configured name, resolved here; the bundle must be one
                # this console built for it, in out/missing-<peer>-<job>/bundle.
                req = self.json_body() or {}
                peers = {pr["name"]: pr for pr in STATE["jobs"].list_peers()}
                name = req.get("peer")
                if name not in peers:
                    return self.send_json({"error": f"no such speaker: {name}"}, code=400)
                bundle = os.path.abspath(str(req.get("bundle") or ""))
                out = os.path.abspath(os.path.join(REPO_ROOT, "out"))
                folder = os.path.basename(os.path.dirname(bundle))
                if (os.path.commonpath([bundle, out]) != out or os.path.basename(bundle) != "bundle"
                        or not folder.startswith(f"missing-{name}-")
                        or not os.path.isfile(os.path.join(bundle, "payload.json"))):
                    return self.send_json({"error": "not a bundle built for that speaker"}, code=400)
                job = STATE["jobs"].submit("send-bundle", json.dumps(
                    {"peer": name, "remote": peers[name]["remote"], "bundle": bundle,
                     "apply": req.get("apply") is True,
                     # The speaker's own music folder, as configured [SPEC-STAR-094].
                     "audio_root": peers[name].get("audio_root")}))
                return self.send_json({"job_id": job})
            if p.startswith("/api/export/phone/"):
                # [REQ-AND-235]: a bundle for a phone, left for it to fetch.
                # Checked against what the phone last said is free before
                # anything is built: above CONFIRM_AT a person must say yes,
                # above REFUSE_AT it is refused. Nothing reaches the phone.
                b = self.json_body() or {}
                mdir = meshmod.mesh_dir(STATE["library"] or STATE["path"])
                fp = str(b.get("member") or "")
                m = meshmod.member(mdir, fp) if meshmod.initialised(mdir) else None
                if not m or m["role"] != "phone":
                    return self.send_json({"error": "not a phone in this mesh"}, code=400)
                if p == "/api/export/phone/holds":
                    # [SPEC-WLM-010]: the whole library, or the phone selection,
                    # set from the Mesh page or this one. The hub's own record of
                    # the member; nothing is sent to it until a bundle is built.
                    try:
                        return self.send_json(member_bundles.set_holds(mdir, fp, str(b.get("holds") or "")))
                    except ValueError as e:
                        return self.send_json({"error": str(e)}, code=400)
                q = str(b.get("q") or "").strip()
                if p in ("/api/export/phone/plan", "/api/export/phone/build") and not q:
                    return self.send_json({"error": "type something to select by first"}, code=400)
                # `*` is everything [SPEC-WLM-040]: what a whole-library member
                # is filled with, as a series.
                like = "%" if q == "*" else f"%{q}%"
                if p == "/api/export/phone/plan":
                    out = member_bundles.plan(STATE["path"], mdir, fp, like)
                    out.pop("md5s")
                    return self.send_json(out)
                if p == "/api/export/phone/build":
                    member_bundles.start(STATE["path"], mdir, fp, like, b.get("confirmed") is True)
                    return self.send_json({"state": "building"})
                if p == "/api/export/phone/confirm":
                    if member_bundles.confirm(mdir, fp, str(b.get("stamp") or "")):
                        return self.send_json({"ok": True})
                    return self.send_json({"error": "no such bundle waiting for a yes"}, code=409)
                if p == "/api/export/phone/cancel":
                    member_bundles.cancel(mdir, fp)
                    return self.send_json({"ok": True})
                return self.send_json({"error": "unknown"}, code=404)
            if p == "/api/export/missing":
                # [SPEC-STAR-090]: for each speaker named, what it lacks, as a
                # bundle. Names are resolved to their configured remote here,
                # never taken from the page; nothing is sent to any of them.
                req = self.json_body() or {}
                peers = {pr["name"]: pr for pr in STATE["jobs"].list_peers()}
                names = [n for n in req.get("peers") or [] if isinstance(n, str)]
                unknown = [n for n in names if n not in peers]
                if not names or unknown:
                    return self.send_json({"error": f"no such speaker: {', '.join(unknown)}" if unknown
                                           else "choose at least one speaker"}, code=400)
                out = []
                for n in names:
                    job = STATE["jobs"].submit("export-missing", json.dumps(
                        {"peer": n, "remote": peers[n]["remote"]}))
                    out.append({"peer": n, "job_id": job,
                                **peer_deploy(peers[n]["remote"], peers[n].get("audio_root"))})
                return self.send_json({"jobs": out})
            if p == "/api/export/bundle":
                # A GUI over `export_bundle.py` `[IMPL007 Stage 4]`. `q`
                # becomes a `LIKE` pattern the same way `library()`'s own
                # search already works, not a second query language.
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                q = ((json.loads(body or b"{}") or {}).get("q") or "").strip()
                if not q:
                    return self.send_json({"error": "type something to select by first"}, code=400)
                return self.send_json({"job_id": STATE["jobs"].submit("export-bundle", f"%{q}%")})
            if p == "/api/system/shutdown":
                # Refused while a job is running, not just discouraged --
                # `remote-push` briefly stops lempi02w's own player mid-sync
                # `[SPEC-DF-111]`, and killing this process between that
                # `systemctl stop` and its own `systemctl start` would leave
                # the appliance silent with nothing left running to restart
                # it `[SPEC-SUI-212]`. Every job kind is refused, not only
                # that one -- the console has no way to tell "safe to
                # interrupt" apart from "not" any more cheaply than asking
                # whether one is running at all.
                active = system_status()["active_job"]
                if active:
                    return self.send_json(
                        {"error": f"{active['kind']} (job {active['job_id']}) is still running -- "
                                  f"stop it or wait for it to finish before shutting down"}, code=409)
                print(f"[system] shutdown requested via console UI (pid {os.getpid()})", flush=True)
                self.send_json({"ok": True, "message": "shutting down"})
                threading.Thread(target=_shutdown_soon, args=(self.server,), daemon=True).start()
                return
            if p == "/api/handoff/ensure":
                # A POST, not a GET `[SPEC-SEC-050]`: it starts a player
                # process, so it must not be reachable by a cross-site `<img>`,
                # which sends no Origin. Still idempotent -- asking twice when a
                # player is already there costs nothing, the common case.
                return self.send_json(lempi_control.ensure_lempi(
                    db_path=STATE["path"], vipunen_build=STATE["build"],
                    listener_path=STATE["listener"], library_path=STATE["library"]))
            if p == "/api/export/open-terminal":
                # An action, not a query -- POST, the same reasoning
                # `/api/jobs/:id/stop` already follows: it is not read-only
                # or idempotent to run twice, since a process starts each time.
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                d = (json.loads(body or b"{}") or {}).get("dir", "")
                return self.send_json(lempi_control.open_terminal(d))
            self.send_error(404)
        except Exception as e:
            self.send_json({"error": f"{type(e).__name__}: {e}"}, code=500)
        finally:
            self._close_db()


class Server(socketserver.ThreadingTCPServer):
    daemon_threads = True
    # POSIX needs this to rebind a port still in `TIME_WAIT` from the previous
    # run. Windows means something else entirely by the same flag: there it
    # permits a *second live* socket to bind an address another process is
    # already listening on, silently, and then routes connections between them
    # unpredictably. Measured on 2026-09-11 -- four consoles bound
    # `127.0.0.1:5730` at once, and in the state that started this
    # investigation three were `LISTENING` while every connect was refused
    # outright. `already_serving()` is the deliberate check that replaces it;
    # this flag must not be the thing that decides.
    allow_reuse_address = os.name != "nt"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("db")
    ap.add_argument("--root", action="append", default=[], help="audio root; repeatable")
    ap.add_argument("--port", type=int, default=DEFAULT_PORT)
    ap.add_argument("--verbose", action="store_true")
    args = ap.parse_args()

    if not os.path.isfile(args.db):
        print(f"no such database: {args.db}", file=sys.stderr)
        return 1
    # Before the database, because opening it is the expensive half and this
    # is the likelier failure: a console is usually already running.
    if already_serving(args.port):
        print(f"a console is already serving on 127.0.0.1:{args.port} -- "
              f"open http://127.0.0.1:{args.port}/ , or use --port for a second one",
              file=sys.stderr)
        return 1
    STATE["path"] = os.path.abspath(args.db)
    # Whatever the shell left of it. A `~/Music` that reached here unexpanded
    # was a relative folder named `~`: 33 albums filed inside the repository,
    # and 235 library rows naming them that way, 2026-11-03 to 11-05
    # [SPEC-NAM-070].
    # Nor whitespace at either end: a `--root` ending in a CR, from a CRLF line a
    # launcher read back, was a folder that does not exist on every restart
    # from 2026-11-20 to 12-01, and this warning printed it invisibly. No
    # Windows folder name ends in one; trimmed, and said, never silently.
    STATE["roots"] = []
    for given in args.root:
        if given != given.strip():
            print(f"NOTE: --root {given!r} trimmed to {given.strip()!r}", file=sys.stderr)
        STATE["roots"].append(os.path.abspath(os.path.expanduser(given.strip())))
    for r in STATE["roots"]:
        if not os.path.isdir(r):
            print(f"WARNING: audio root {r!r} is not a folder; a CD rip will not be added until it is", file=sys.stderr)
    # Beside the library, named after it, exactly as the id-check sidecar is.
    sidecar = os.path.splitext(STATE["path"])[0] + ".console.db"
    STATE["jobs"] = jobmod.Runner(STATE["path"], sidecar, roots=STATE["roots"])
    STATE["port"] = args.port
    STATE["started_at"] = time.strftime("%Y-%m-%dT%H:%M:%S")
    STATE["build"] = build_info(REPO_ROOT)

    # Opened, read and closed here: the startup banner is the one library
    # question asked outside a request, and nothing should hold a connection
    # for the life of the process `[IMPL-SUI-045]`.
    boot = ro(STATE["path"])
    try:
        t = totals(boot)
        # `main` is the catalogue (role=ROLE_LIBRARY); the listener half is
        # the attached one, or `main` again when nothing is split.
        attached = {row[1]: row[2] for row in boot.execute("PRAGMA database_list")}
        STATE["library"] = attached.get("main") or STATE["path"]
        STATE["listener"] = attached.get(lempi_db.ALIAS[lempi_db.ROLE_LISTENER],
                                         STATE["library"])
        # [SPEC-PNM-110]: the artists' recorded folders, beside the pair. Its
        # jobs -- the CD import, induction -- inherit the environment.
        os.environ.setdefault("LEMPI_ARTIST_NAMES",
                              os.path.join(os.path.dirname(os.path.abspath(STATE["library"])), "artist_names.db"))
        derived = None if STATE["roots"] else music_folder(boot)
    finally:
        boot.close()
    print(f"library: {t['files']:,} files, {t['radio']:,} radio passages")
    if STATE["roots"]:
        print(f"roots:   {', '.join(STATE['roots'])}")
    elif derived:
        # Lempi's Settings starts the console with no --root [REQ-VIS-325]:
        # it has no music folder of its own to name. The catalogue does, where
        # every file it holds lies under one folder -- said here, so a wrong
        # one is a visible line rather than a silent choice [GDE-DEP-060].
        STATE["roots"] = [derived]
        STATE["jobs"].roots = [derived]
        print(f"roots:   {derived}  (none given; every catalogued file lies under it)")
    else:
        print("roots:   none given, and the catalogue's files share no one folder; "
              "the folder view has nothing to walk, and nothing can be inducted")
    # Loopback only. It holds no write lock today, but it reads a private
    # library and stage 3 gives it one `[SPEC-SUI-010]`.
    print(f"jobs:    {sidecar}")
    b = STATE["build"]
    if b["available"]:
        print(f"build:   {b['commit_short']} ({b['branch']}, {b['commit_date']})"
              + (f" -- {b['dirty_files']} uncommitted file(s)" if b["dirty"] else ""))
    else:
        print("build:   not a git checkout (or git not on PATH) -- /system will say so too")
    print(f"pid:     {os.getpid()}")
    print(f"console: http://127.0.0.1:{args.port}/   (library opened read-only)")
    mdir = meshmod.mesh_dir(STATE["library"] or STATE["path"])
    if meshmod.initialised(mdir):
        print(f"programmes: handed to the players that lack theirs now, and every {PROGRAMME_PUSH_S // 60} min")
        threading.Thread(target=_programme_loop, args=(mdir,), daemon=True).start()
    print(f"names:   checked now and every {NAMES_CHECK_S // 3600} h; the System page shows it [SPEC-PNM-050]")
    threading.Thread(target=_names_loop, daemon=True).start()
    with Server(("127.0.0.1", args.port), Handler) as httpd:
        try:
            httpd.serve_forever()
        except KeyboardInterrupt:
            print("\nstopped")
    return 0


if __name__ == "__main__":
    sys.exit(main())
