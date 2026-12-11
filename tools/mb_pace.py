#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""One pace for every request this machine makes to MusicBrainz `[SPEC-MBP-010]`.

MusicBrainz asks for at most one request a second, per IP address, and blocks
an address that keeps going faster. The tools here each slept a second after
their own requests: no margin, and nothing between them, so two tools, or two
steps of one console job, could ask back to back. Every request now waits
here first, for **1.2 s** after the last one this machine made -- the limit
with a fifth to spare `[SPEC-MBP-020]` -- whichever process made it.

The last request's time is kept in one small file, `pace_file()`, locked while
it is read and moved on, so separate processes share it `[SPEC-MBP-030]`. The
player's own MusicBrainz search, on the review page, waits on the same file
(`player/src/web/musicbrainz.rs`). Each caller reserves the next free moment
and then sleeps until it outside the lock, so waiting callers queue in turn
rather than holding one another.

Only a request to musicbrainz.org waits. A test's own server, reached through
`LEMPI_MUSICBRAINZ_URL`, has no limit to keep, and the Cover Art Archive and
AcoustID keep their own `[SPEC-MBP-040]`.

    import mb_pace
    mb_pace.wait(url)       # before every request, retries included

**And one fetch on top of it** `[SPEC-MBP-050]`: `get(url)` for JSON, or
`get_text(url)` for the body as it came, each paced, retried and identified
the same way. Until 2026-12-10 `fetch_releases.py` and `fetch_chosen_tracks.py`
each had the same twenty lines, `fetch_works.py` a variant that retried a 400
as readily as a 503, and `pending.py` none at all. Eight more tools borrowed
`fetch_releases.get`, and seven tools still kept a wait of their own beside the
pace, waiting about twice as long as `[SPEC-MBP-010]` says they wait.

    doc = mb_pace.get(f"{MB}/release/{rid}?fmt=json")    # None: no such id
"""
from __future__ import annotations

import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

# MusicBrainz's published rate, and the margin over it the maintainer set on
# 2026-11-19: a fifth, so a slow clock or a request timed at the edge of the
# second never reads to their counter as two in one second.
LIMIT_S = 1.0
MARGIN = 0.2
MIN_INTERVAL_S = LIMIT_S * (1 + MARGIN)

# A reservation further ahead than this is not a queue of waiting callers but
# a clock that was set back: forgotten, rather than waited out for hours.
STALE_AHEAD_S = 60.0


def pace_file() -> str:
    """Where the last request's time is kept: `LEMPI_MB_PACE_FILE`, else one
    file per user -- `%LOCALAPPDATA%\\Lempi\\musicbrainz.pace` on Windows,
    `$XDG_CACHE_HOME/lempi/` (or `~/.cache/lempi/`) elsewhere. The player
    computes the same path. Not the temporary folder: a shell can set its own,
    and two processes that disagree on it would not share the pace."""
    override = os.environ.get("LEMPI_MB_PACE_FILE")
    if override:
        return override
    if sys.platform == "win32" and os.environ.get("LOCALAPPDATA"):
        return os.path.join(os.environ["LOCALAPPDATA"], "Lempi", "musicbrainz.pace")
    base = os.environ.get("XDG_CACHE_HOME") or os.path.join(os.path.expanduser("~"), ".cache")
    return os.path.join(base, "lempi", "musicbrainz.pace")


def paced(url: str) -> bool:
    """Whether `url` is MusicBrainz's own, and so waits."""
    host = (urllib.parse.urlsplit(url).hostname or "").lower()
    return host == "musicbrainz.org" or host.endswith(".musicbrainz.org")


def _lock(fd: int) -> None:
    if sys.platform == "win32":
        import msvcrt
        while True:
            try:
                os.lseek(fd, 0, os.SEEK_SET)
                msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)
                return
            except OSError:
                time.sleep(0.02)
    import fcntl
    fcntl.flock(fd, fcntl.LOCK_EX)


def _unlock(fd: int) -> None:
    if sys.platform == "win32":
        import msvcrt
        os.lseek(fd, 0, os.SEEK_SET)
        msvcrt.locking(fd, msvcrt.LK_UNLCK, 1)
        return
    import fcntl
    fcntl.flock(fd, fcntl.LOCK_UN)


def reserve(path: str | None = None, interval: float = MIN_INTERVAL_S, now: float | None = None) -> float:
    """Take the next free moment, at least `interval` after the last one taken
    on this machine, and record it. Returns that moment, in `time.time()`
    seconds; the caller sleeps until it."""
    path = path or pace_file()
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    fd = os.open(path, os.O_RDWR | os.O_CREAT, 0o644)
    try:
        _lock(fd)
        try:
            os.lseek(fd, 0, os.SEEK_SET)
            raw = os.read(fd, 64).decode("ascii", "replace").strip()
            now = time.time() if now is None else now
            try:
                last = float(raw)
            except ValueError:
                last = None     # a new file, or one a crash left half-written
            if last is not None and last > now + STALE_AHEAD_S:
                last = None
            slot = now if last is None else max(now, last + interval)
            os.lseek(fd, 0, os.SEEK_SET)
            os.ftruncate(fd, 0)
            os.write(fd, f"{slot:.3f}".encode("ascii"))
        finally:
            _unlock(fd)
    finally:
        os.close(fd)
    return slot


def wait(url: str, path: str | None = None, interval: float = MIN_INTERVAL_S) -> float:
    """Wait before asking `url`, if it is MusicBrainz's; returns the seconds
    waited. Call it before every request, a retry included: a retry is a
    request too."""
    if not paced(url):
        return 0.0
    delay = reserve(path, interval) - time.time()
    if delay > 0:
        time.sleep(delay)
        return delay
    return 0.0


# Who is asking, as MusicBrainz asks every client to say: an application name,
# a version and a way to reach its maintainer.
AGENT = "Lempi-Vipunen/0.1 ( https://github.com/MangoCats/Lempi )"

# What a retry can cure: their documented "slow down" (503, and 429), and a
# server error that is gone a moment later. Anything else -- a 400, a 401 --
# is the request's own fault and is the same on every attempt.
RETRY_CODES = frozenset({429, 500, 502, 503, 504})


def get_text(url: str, tries: int = 4, timeout: float = 30) -> str | None:
    """The body of `url`, paced like every request here; `None` when there is
    no such thing (404 -- an id gone, or merged away). A busy or failing
    server, or the network, is tried `tries` times, two, four and eight
    seconds apart; the last failure is raised, so a caller can tell "nothing
    there" from "nobody answered".

    503 is their documented "slow down", and over a long run it is routine
    rather than exceptional -- one in five on the first trial of the release
    scan. Backing off is the difference between a complete scan and one with
    holes that look exactly like missing data."""
    req = urllib.request.Request(url, headers={"User-Agent": AGENT})
    for attempt in range(tries):
        try:
            wait(url)       # every attempt is a request [SPEC-MBP-010]
            with urllib.request.urlopen(req, timeout=timeout) as r:
                return r.read().decode("utf-8")
        except urllib.error.HTTPError as e:
            if e.code == 404:
                return None
            if e.code in RETRY_CODES and attempt < tries - 1:
                time.sleep(2 ** attempt * 2)
                continue
            raise
        except (urllib.error.URLError, TimeoutError):
            if attempt < tries - 1:
                time.sleep(2 ** attempt * 2)
                continue
            raise
    return None


def get(url: str, tries: int = 4, timeout: float = 30) -> dict | None:
    """`url`'s JSON, through `get_text`: `None` for a 404, raised on failure."""
    body = get_text(url, tries, timeout)
    return None if body is None else json.loads(body)
