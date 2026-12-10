#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Music for a phone, from the Export page, fetched over the members'
channel [REQ-AND-235].

A speaker is sent a bundle over ssh (`send_bundle.py`); a phone has no ssh,
and the hub never reaches into a member [SPEC-PGM-310]. So the Export page
builds the bundle and leaves it waiting for the phone, which fetches it when
a person there says so, and imports it with the importer every bundle goes
through [REQ-AND-230]. One offer per phone at a time; its zip is deleted
once the phone says it imported it.

**Whether it fits is measured against what the import needs at its peak**,
not the bundle's own size -- the maintainer's choice, 2026-10-17. The phone
unpacks the whole bundle into private staging, checks each file, and then
copies its audio into `Music/Lempi/` and its covers into the catalogue; the
staging goes only at the end. Both lie on one partition on a phone without a
card, so the peak is about **twice the unpacked bundle**. The zip itself
never lands on the phone: it is unpacked as it arrives.

Against the free space the phone last reported:
- above `CONFIRM_AT` of it, the export stops until a person confirms;
- above `REFUSE_AT`, it is refused, and no bundle is built.
The phone checks again before it fetches, against what is free then, with
the same two numbers (`HubBundles.kt`).

**Whole-library members** (SPEC088, the maintainer, 2026-12-09). The hub keeps,
per member, whether it holds the phone selection -- the default, and every
phone before it -- or the whole library. A whole-library member is sent
files marked not for phones `[SPEC-WLM-020]`. A member whose music goes to a
card reports two volumes, and each is judged against its own half: staging
inside, placing on the card `[SPEC-WLM-030]`. An export larger than
`BATCH_BYTES` of audio goes as a series of bundles, each built when the one
before it is imported `[SPEC-WLM-040]`.
"""
import hashlib
import json
import os
import secrets
import shutil
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import lempi_db  # noqa: E402
import member_updates  # noqa: E402
import mesh  # noqa: E402
import phone_files  # noqa: E402

CONFIRM_AT = 0.80
REFUSE_AT = 0.99

# [SPEC-WLM-040]: the most audio one bundle of a series carries. Sized so a
# tablet fetching on its own inside Android's ten-minute job window can
# fetch, check and place one with room to spare on home Wi-Fi; a file larger
# than this goes alone. 1 GB at first; the tablet's first bundle, 976 MB,
# took 6.5 min at about 3 MB/s (2026-12-09), leaving 3.5 min of the window,
# so halved: two to a run, each with twice the margin.
BATCH_BYTES = 500_000_000

# [SPEC-WLM-010]: what a member holds. The phone selection is the default.
PHONE = "phone"
LIBRARY = "library"

_busy: dict[str, threading.Thread] = {}


def peak(unpacked_bytes: int) -> int:
    """What importing a bundle of `unpacked_bytes` needs free at its worst
    moment: the staged bundle, and the copy of it being placed."""
    return 2 * int(unpacked_bytes)


def verdict(need: int, available: int | None) -> dict:
    """`ok`, `confirm` (above CONFIRM_AT of what is free), `refuse` (above
    REFUSE_AT), or `unknown` when the phone has never said what is free --
    which is treated as `confirm`, said as itself [GOV-SRC-040]."""
    if not available:
        return {"verdict": "unknown", "ratio": None}
    r = need / available
    return {"verdict": "refuse" if r > REFUSE_AT else "confirm" if r > CONFIRM_AT else "ok", "ratio": round(r, 4)}


def fit(st: dict | None, staging: int, placed: int) -> dict:
    """[SPEC-WLM-030]: `staging` bytes unpacked inside and `placed` bytes of
    audio placed, judged against what the member last said. A member whose
    music goes to a card reports both volumes, and each is judged against its
    own half -- the worse ratio is the verdict. Any other is one volume, as
    every phone was: the two together against what is free, which for one
    bundle is `peak`. `peak_bytes` is always that one-volume sum, so the page
    can say what it is."""
    one = staging + placed
    if st and st.get("music_on_card") and st.get("staging_bytes") and st.get("music_bytes"):
        rs, rm = staging / st["staging_bytes"], placed / st["music_bytes"]
        r = max(rs, rm)
        v = "refuse" if r > REFUSE_AT else "confirm" if r > CONFIRM_AT else "ok"
        return {"verdict": v, "ratio": round(r, 4), "peak_bytes": one, "volumes": 2,
                "staging_ratio": round(rs, 4), "music_ratio": round(rm, 4)}
    return dict(verdict(one, st["available_bytes"] if st else None), peak_bytes=one, volumes=1)


def _dir(mdir: str, fp: str) -> str:
    return os.path.join(mesh.member_dir(mdir, fp), "bundles")


def holds(mdir: str, fp: str) -> dict:
    """[SPEC-WLM-010]: what the hub sends this member -- `phone`, the phone
    selection, unless a person has chosen `library` for it. Kept in the
    hub's own record of the member, never in the signed roster: it is the
    hub's choice about what it sends, which no other member needs."""
    p = os.path.join(mesh.member_dir(mdir, fp), "holds.json")
    if not os.path.isfile(p):
        return {"holds": PHONE, "set_by": None, "set_at": None}
    with open(p, encoding="utf-8") as fh:
        h = json.load(fh)
    return {"holds": LIBRARY if h.get("holds") == LIBRARY else PHONE,
            "set_by": h.get("set_by"), "set_at": h.get("set_at")}


def set_holds(mdir: str, fp: str, value: str, by: str = "person") -> dict:
    if value not in (PHONE, LIBRARY):
        raise ValueError(f"a member holds {PHONE!r} or {LIBRARY!r}, not {value!r}")
    h = {"holds": value, "set_by": by, "set_at": mesh.now()}
    os.makedirs(mesh.member_dir(mdir, fp), exist_ok=True)
    mesh.atomic_write(os.path.join(mesh.member_dir(mdir, fp), "holds.json"), json.dumps(h))
    return h


def report_storage(mdir: str, fp: str, body: dict) -> dict:
    """What the phone says is free, kept with when it said it. Since
    [SPEC-WLM-030] a member placing music on a card also says what is free
    on each side; `available_bytes` stays the smaller, for a page or an app
    that knows only it."""
    s = {"available_bytes": int(body.get("available_bytes") or 0), "reported_at": mesh.now()}
    if body.get("music_on_card"):
        s.update(music_on_card=True, staging_bytes=int(body.get("staging_bytes") or 0),
                 music_bytes=int(body.get("music_bytes") or 0))
    # [SPEC-WLM-080]: the build it runs, and since when -- kept across reports
    # that do not change it, so the page can say when an update arrived.
    if body.get("app_version"):
        prior = storage(mdir, fp) or {}
        s.update(app_version=str(body["app_version"])[:80], app_version_code=int(body.get("app_version_code") or 0))
        same = prior.get("app_version") == s["app_version"]
        s["version_since"] = prior.get("version_since") if same and prior.get("version_since") else s["reported_at"]
        s["previous_version"] = prior.get("previous_version") if same else prior.get("app_version")
    # [SPEC-WLM-085]: why Android last stopped a fetch, and the last fetch
    # that failed, as the member keeps them. Plain strings and numbers only.
    for key, fields in TROUBLES.items():
        t = body.get(key)
        if isinstance(t, dict) and t.get("at"):
            s[key] = {f: (t[f] if isinstance(t[f], (int, float, bool)) else str(t[f])[:300])
                      for f in fields if f in t}
    os.makedirs(mesh.member_dir(mdir, fp), exist_ok=True)
    mesh.atomic_write(os.path.join(mesh.member_dir(mdir, fp), "storage.json"), json.dumps(s))
    return s


TROUBLES = {"last_stop": ("at", "job", "code", "why", "state", "again"),
            "last_failure": ("at", "line")}


def troubles_heard(prior: dict | None, now: dict) -> list[str]:
    """Each stop or failure in `now` that `prior` did not hold, in words, for
    the intake to log once [SPEC-WLM-085]. A member repeats its last of each
    in every report, so only a new `at` is news."""
    lines = []
    for key in TROUBLES:
        t = now.get(key)
        if not t or (prior or {}).get(key, {}).get("at") == t.get("at"):
            continue
        if key == "last_stop":
            again = "; it asked to be run again" if t.get("again") else "; it waits for a tap"
            lines.append(f"Android stopped its {t.get('job', 'fetch')} at {t['at']}: "
                         f"{t.get('why', '?')} ({t.get('state', '?')}){again}")
        else:
            lines.append(f"a fetch failed at {t['at']}: {t.get('line', '?')}")
    return lines


def storage(mdir: str, fp: str) -> dict | None:
    p = os.path.join(mesh.member_dir(mdir, fp), "storage.json")
    if not os.path.isfile(p):
        return None
    with open(p, encoding="utf-8") as fh:
        return json.load(fh)


def _read_set(path: str) -> set:
    if not os.path.isfile(path):
        return set()
    with open(path, encoding="utf-8") as fh:
        return set(json.load(fh))


def held(mdir: str, fp: str) -> set:
    """The files the phone is known to hold: those a catalogue update has
    been delivered for [SPEC-PL-107], and those a bundle from here has.
    Nothing else is assumed, so nothing is left out on a guess.

    The second half was missing at first: the first phone export imported
    its 17 files, and the same selection built again ten minutes later chose
    the same 17 (2026-10-17)."""
    return (_read_set(os.path.join(member_updates._dir(mdir, fp), "delivered.json"))
            | _read_set(os.path.join(_dir(mdir, fp), "delivered.json")))


def plan(db: str, mdir: str, fp: str, like: str) -> dict:
    """What a bundle of the files whose path matches `like` would be, before
    building it: the files, those the phone holds already (left out), the
    audio's size, the peak it needs, and the verdict against what is free."""
    conn = lempi_db.connect(db, lempi_db.ROLE_LIBRARY)
    try:
        rows = conn.execute("SELECT audio_md5, size_bytes FROM files WHERE path LIKE ? ORDER BY path",
                            (like,)).fetchall()
    finally:
        conn.close()
    have = held(mdir, fp)
    # [SPEC-PHF-030]: a file marked not for phones is left out, and counted,
    # so a selection that sends less than it matched says why -- unless this
    # member holds the whole library [SPEC-WLM-020].
    whole = holds(mdir, fp)["holds"] == LIBRARY
    no = set() if whole else phone_files.not_for_phone(db)
    send = [(m, b or 0) for m, b in rows if m not in have and m not in no]
    left_out = sum(1 for m, _ in rows if m not in have and m in no)
    audio = sum(b for _, b in send)
    # [SPEC-WLM-040]: this bundle is the first BATCH_BYTES of what remains, in
    # path order; the rest follows, one bundle at a time.
    batch, size = [], 0
    for m, b in send:
        if batch and size + b > BATCH_BYTES:
            break
        batch.append(m)
        size += b
    st = storage(mdir, fp)
    # Staged: this batch. Placed: everything still to come, which must all fit
    # where music goes. For one batch that is `peak` of it.
    f = fit(st, size, audio)
    return {"matched": len(rows), "held_already": len(rows) - len(send) - left_out,
            "not_for_phone": left_out, "files": len(send), "holds": LIBRARY if whole else PHONE,
            "audio_bytes": audio, "md5s": batch, "batch_files": len(batch), "batch_bytes": size,
            "batches": _batches([b for _, b in send]),
            "available_bytes": st["available_bytes"] if st else None,
            "reported_at": st["reported_at"] if st else None,
            "estimate": True, **f}


def _batches(sizes: list) -> int:
    """How many bundles a series of these files makes [SPEC-WLM-040]."""
    n, size = 0, 0
    for b in sizes:
        if n == 0 or size + b > BATCH_BYTES:
            n, size = n + 1, 0
        size += b
    return n


def _read_status(mdir: str, fp: str) -> dict:
    p = os.path.join(_dir(mdir, fp), "status.json")
    if not os.path.isfile(p):
        return {"state": "none"}
    with open(p, encoding="utf-8") as fh:
        return json.load(fh)


def status(mdir: str, fp: str) -> dict:
    s = _read_status(mdir, fp)
    if fp in _busy and _busy[fp].is_alive() and s.get("state") != "building":
        return {"state": "building"}
    return s


def _write_status(mdir: str, fp: str, s: dict) -> None:
    os.makedirs(_dir(mdir, fp), exist_ok=True)
    mesh.atomic_write(os.path.join(_dir(mdir, fp), "status.json"), json.dumps(s))


def _md5s_path(mdir: str, fp: str, stamp: str) -> str:
    return os.path.join(_dir(mdir, fp), stamp + ".md5s.json")


def _drop(mdir: str, fp: str) -> None:
    """The waiting offer's zip and its list, if any: one offer per phone.

    A zip still being read cannot be removed on Windows, and that must not
    fail the delivery it follows: on 2026-12-09 the tablet fetched one bundle
    twice at once [SPEC-WLM-055], the first copy's word that it imported
    failed with WinError 32 while the second was still streaming. A file
    that will not go now is left, and swept by the next drop -- any zip or
    list here is the waiting offer's or an earlier one's, never one wanted."""
    d = _dir(mdir, fp)
    if not os.path.isdir(d):
        return
    for n in os.listdir(d):
        if n.endswith(".zip") or n.endswith(".md5s.json"):
            try:
                os.remove(os.path.join(d, n))
            except OSError:
                pass   # still open; the next drop takes it


def build(db: str, mdir: str, fp: str, like: str, confirmed: bool) -> dict:
    """Build the bundle and leave it waiting, if it fits. Checked twice: on
    the estimate before anything is built, and on the exact unpacked size
    after, since covers and the payload add to the audio."""
    p = plan(db, mdir, fp, like)
    # The file, not `status`: this very build is the thread `status` would
    # report as building, hiding the series it continues.
    prior = _read_status(mdir, fp).get("series") or {}
    # [SPEC-WLM-040]: where this bundle stands in its series. A bundle that
    # follows one imported carries its number on; any other starts at 1.
    number = prior.get("batch", 0) + 1 if prior.get("query") == like and prior.get("next") else 1
    series = {"query": like, "batch": number, "of": number - 1 + p["batches"],
              "confirmed": bool(confirmed), "files": p["files"], "audio_bytes": p["audio_bytes"],
              "remaining_files": p["files"] - p["batch_files"],
              "remaining_bytes": p["audio_bytes"] - p["batch_bytes"]}
    if number > 1:
        # What the series has delivered so far rides on [SPEC-WLM-060]; the
        # confirmation already does, through `confirmed`.
        series.update({k: prior[k] for k in ("delivered_files", "delivered_bytes", "begun_at") if k in prior})
    base = {"query": like, "files": p["batch_files"], "held_already": p["held_already"],
            "not_for_phone": p["not_for_phone"], "holds": p["holds"], "series": series,
            "available_bytes": p["available_bytes"], "reported_at": p["reported_at"], "made_at": mesh.now()}
    if not p["files"]:
        why = ("no file matches" if not p["matched"]
               else "the phone holds every file that matches" if not p["not_for_phone"]
               else "every file that matches is on the phone or marked not for phones")
        s = dict(base, state="nothing", why=why)
        _write_status(mdir, fp, s)
        return s
    if p["verdict"] == "refuse":
        s = dict(base, state="refused", peak_bytes=p["peak_bytes"], ratio=p["ratio"], volumes=p["volumes"])
        _write_status(mdir, fp, s)
        return s
    if p["verdict"] in ("confirm", "unknown") and not confirmed:
        s = dict(base, state="needs-confirmation", peak_bytes=p["peak_bytes"], ratio=p["ratio"],
                 volumes=p["volumes"], verdict=p["verdict"], estimate=True)
        _write_status(mdir, fp, s)
        return s
    _drop(mdir, fp)
    stamp = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime()) + "-" + secrets.token_hex(3)
    # Built in a short folder, and only the zip moved under the member's:
    # that one's name carries a 64-character fingerprint, and the first phone
    # export, built there, failed on two files at Windows' 260-character
    # limit (2026-10-17). The bundle's own folders are a music library's.
    work = tempfile.mkdtemp(prefix="lb-")
    out = os.path.join(work, "b")
    md5_file = os.path.join(work, "md5s")
    os.makedirs(_dir(mdir, fp), exist_ok=True)
    with open(md5_file, "w", encoding="utf-8", newline="\n") as fh:
        fh.write("\n".join(p["md5s"]) + "\n")
    conn = lempi_db.connect(db, lempi_db.ROLE_LIBRARY)
    try:
        root = member_updates.music_root(conn)
    finally:
        conn.close()
    r = subprocess.run([sys.executable, os.path.join(HERE, "export_bundle.py"), db, "--md5-file", md5_file,
                        "--root", root, "-o", out, "--zip"],
                       capture_output=True, text=True, encoding="utf-8", errors="replace")
    built = out + ".zip"
    if r.returncode != 0 or not os.path.isfile(built):
        shutil.rmtree(work, ignore_errors=True)
        s = dict(base, state="failed", error=(r.stdout + r.stderr).strip()[-600:])
        _write_status(mdir, fp, s)
        return s
    unpacked = sum(os.path.getsize(os.path.join(d, f)) for d, _, fs in os.walk(out) for f in fs)
    zp = os.path.join(_dir(mdir, fp), stamp + ".zip")
    shutil.move(built, zp)                          # the zip is what travels
    shutil.rmtree(work, ignore_errors=True)
    # Exact now: this bundle staged whole, and everything still to come of the
    # series placed -- this bundle's own unpacked size standing for its part.
    v = fit(storage(mdir, fp), unpacked, unpacked + series["remaining_bytes"])
    need = v["peak_bytes"]
    # The phone hashes what arrives as it unpacks it, and imports nothing
    # unless this matches.
    h = hashlib.sha256()
    with open(zp, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    # Which files it carries, kept beside it, for `delivered`.
    mesh.atomic_write(_md5s_path(mdir, fp, stamp), json.dumps(p["md5s"]))
    exact = dict(base, stamp=stamp, bytes=os.path.getsize(zp), sha256=h.hexdigest(),
                 unpacked_bytes=unpacked, peak_bytes=need, volumes=v["volumes"],
                 ratio=v["ratio"], verdict=v["verdict"], estimate=False)
    if v["verdict"] == "refuse":
        os.remove(zp)
        s = dict(exact, state="refused")
    elif v["verdict"] in ("confirm", "unknown") and not confirmed:
        s = dict(exact, state="needs-confirmation")
    else:
        s = dict(exact, state="ready")
    _write_status(mdir, fp, s)
    return s


def start(db: str, mdir: str, fp: str, like: str, confirmed: bool) -> None:
    """Build in the background; the page polls `status`.

    "Building" is written down as well as held in this process: since
    [SPEC-WLM-040] the next bundle of a series is started by the intake,
    when the member says it imported the last, and the console's page and
    the member both read the file. A build this process lost -- killed
    part-way -- would read as building for ever, so it says when it began,
    and the page can cancel it."""
    if fp in _busy and _busy[fp].is_alive():
        return
    prior = status(mdir, fp)
    _write_status(mdir, fp, {"state": "building", "query": like, "started_at": mesh.now(),
                             **({"series": prior["series"]} if prior.get("series") else {})})

    def run():
        try:
            build(db, mdir, fp, like, confirmed)
        except Exception as e:                      # shown on the page, never swallowed
            _write_status(mdir, fp, {"state": "failed", "error": f"{type(e).__name__}: {e}"})
    t = threading.Thread(target=run, daemon=True)
    _busy[fp] = t
    t.start()


def confirm(mdir: str, fp: str, stamp: str) -> bool:
    """A person's yes to a built bundle above CONFIRM_AT. Never past
    REFUSE_AT, which `build` has already refused."""
    s = status(mdir, fp)
    if s.get("state") != "needs-confirmation" or s.get("stamp") != stamp:
        return False
    # A yes to the first bundle of a series is a yes to the series it was
    # judged as [SPEC-WLM-040]: the rest follow without asking again.
    series = dict(s.get("series") or {}, confirmed=True)
    _write_status(mdir, fp, dict(s, state="ready", confirmed_at=mesh.now(), series=series))
    return True


def cancel(mdir: str, fp: str) -> None:
    _drop(mdir, fp)
    _write_status(mdir, fp, {"state": "none", "cancelled_at": mesh.now()})


def offered(mdir: str, fp: str) -> dict:
    """What the phone is shown: a ready offer; that one is on its way --
    being built, or waiting for a yes at the hub -- so the phone can say so
    and ask again; or that there is none. "On its way" read as "none" at
    first, and the phone showed "Nothing waiting" for a bundle being built."""
    s = status(mdir, fp)
    # [SPEC-WLM-050]: what the member holds rides on every answer, so a
    # whole-library member knows to fetch by itself.
    h = holds(mdir, fp)["holds"]
    if s.get("state") in ("building", "needs-confirmation"):
        return {"state": s["state"], "holds": h}
    if s.get("state") != "ready":
        return {"state": "none", "holds": h}
    out = {k: s[k] for k in ("state", "stamp", "files", "bytes", "sha256", "unpacked_bytes", "query")}
    # What importing this one bundle needs, for the member's own check: on
    # one volume twice its unpacked size, as it always was; on two, its
    # unpacked size on each [SPEC-WLM-030]. The hub judged the whole series.
    out.update(peak_bytes=peak(s["unpacked_bytes"]), staging_bytes_needed=s["unpacked_bytes"],
               music_bytes_needed=s["unpacked_bytes"], holds=h)
    if s.get("series"):
        out["series"] = {k: s["series"].get(k) for k in ("batch", "of", "remaining_files", "remaining_bytes")}
    return out


class Sending:
    """[SPEC-WLM-060]: how far the intake has got sending a bundle, written
    where the console can read it -- the two are separate processes. At most
    once a second, and once more at the end, whole or cut off. Without it the
    Export page read "waiting for it to fetch" through the whole download,
    which is what a member that never fetched looks like (2026-12-09)."""

    def __init__(self, mdir: str, fp: str, stamp: str, total: int, peer: str):
        self.path = os.path.join(_dir(mdir, fp), "transfer.json")
        self.rec = {"stamp": stamp, "total_bytes": int(total), "sent_bytes": 0, "peer": peer,
                    "started_at": mesh.now(), "state": "sending"}
        self.t0 = time.monotonic()
        self.last = 0.0
        self._write()

    def _write(self) -> None:
        r = dict(self.rec, updated_at=mesh.now(), seconds=round(time.monotonic() - self.t0, 1))
        try:
            mesh.atomic_write(self.path, json.dumps(r))
        except OSError:
            pass   # a progress line is never worth a failed send

    def sent(self, n: int) -> None:
        self.rec["sent_bytes"] += n
        if time.monotonic() - self.last >= 1.0:
            self.last = time.monotonic()
            self._write()

    def done(self, whole: bool) -> None:
        self.rec["state"] = "sent" if whole else "cut-off"
        self.rec["ended_at"] = mesh.now()
        self._write()


def send_file(src, dst, sending: Sending, chunk: int = 1 << 16) -> None:
    """`shutil.copyfileobj`, telling `sending` as it goes. A send the member
    cuts off is recorded as that, and the error goes on up."""
    try:
        while True:
            b = src.read(chunk)
            if not b:
                break
            dst.write(b)
            sending.sent(len(b))
    except Exception:
        sending.done(whole=False)
        raise
    sending.done(whole=sending.rec["sent_bytes"] == sending.rec["total_bytes"])


def transfer(mdir: str, fp: str) -> dict | None:
    """The last send's record, for the Export page; None if never."""
    p = os.path.join(_dir(mdir, fp), "transfer.json")
    if not os.path.isfile(p):
        return None
    try:
        with open(p, encoding="utf-8") as fh:
            return json.load(fh)
    except (OSError, ValueError):
        return None   # caught mid-rename on Windows: the next poll reads it


def bundle_path(mdir: str, fp: str, stamp: str) -> str | None:
    s = status(mdir, fp)
    if s.get("state") != "ready" or s.get("stamp") != stamp:
        return None
    p = os.path.join(_dir(mdir, fp), stamp + ".zip")
    return p if os.path.isfile(p) else None


def delivered(mdir: str, fp: str, stamp: str, counts: dict, db: str | None = None) -> bool:
    """The phone imported it: the zip goes, and what it said is kept. If it
    was one of a series with more to come, and the library is at hand, the
    next is built now [SPEC-WLM-040] -- that is what lets a member be
    filled with no one at the hub."""
    s = status(mdir, fp)
    if s.get("state") != "ready" or s.get("stamp") != stamp:
        return False
    # Its files are the phone's now, so the next build leaves them out.
    sent = _read_set(_md5s_path(mdir, fp, stamp))
    if sent:
        mesh.atomic_write(os.path.join(_dir(mdir, fp), "delivered.json"),
                          json.dumps(sorted(sent | _read_set(os.path.join(_dir(mdir, fp), "delivered.json")))))
    _drop(mdir, fp)
    series = s.get("series") or {}
    more = bool(series.get("remaining_files")) and db is not None
    if series:
        # [SPEC-WLM-060]: running totals, so the page can say how far the
        # whole series has come and, from its pace so far, how long is left.
        series = dict(series, next=more,
                      delivered_files=series.get("delivered_files", 0) + int(s.get("files") or 0),
                      delivered_bytes=series.get("delivered_bytes", 0) + int(s.get("unpacked_bytes") or 0),
                      begun_at=series.get("begun_at") or s.get("made_at"))
    _write_status(mdir, fp, dict(s, state="delivered", delivered_at=mesh.now(), counts=counts, series=series))
    if more:
        start(db, mdir, fp, series["query"], bool(series.get("confirmed")))
    return True
