#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for tools/member_bundles.py [REQ-AND-235]: a bundle for a phone is
measured by the peak its import needs against what the phone said is free;
above 80% it stops for a yes, above 99% it is refused and nothing is built;
files the phone holds are left out; and the zip goes once it is imported."""
import json
import os
import sqlite3
import sys
import tempfile
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import member_bundles as mb  # noqa: E402
import member_updates  # noqa: E402
import mesh  # noqa: E402
from test_export_bundle import SCHEMA  # noqa: E402

FAILED = []


def check(cond, msg):
    print(("ok   " if cond else "FAIL ") + msg)
    if not cond:
        FAILED.append(msg)


def main() -> int:
    v = mb.verdict
    check(v(80, 100)["verdict"] == "ok" and v(81, 100)["verdict"] == "confirm",
          "80% of what is free goes ahead; above it stops for a yes")
    check(v(99, 100)["verdict"] == "confirm" and v(100, 100)["verdict"] == "refuse",
          "99% still asks; above it is refused")
    check(v(10, None)["verdict"] == "unknown" and v(10, 0)["verdict"] == "unknown",
          "a phone that never said what it has free is unknown, not ok")
    check(mb.peak(1000) == 2000, "the peak is the staged bundle and the copy being placed")

    tmp = tempfile.mkdtemp()
    db = os.path.join(tmp, "library.db")
    music = os.path.join(tmp, "Music")
    os.makedirs(music)
    c = sqlite3.connect(db)
    c.executescript(SCHEMA)
    for i, (md5, name, size) in enumerate((("a" * 32, "Alpha.wav", 4000), ("b" * 32, "Beta.wav", 6000)), 1):
        p = os.path.join(music, name)
        with open(p, "wb") as fh:
            fh.write(os.urandom(size))
        c.execute("INSERT INTO files VALUES (?,?,?,?,1.0,'wav',1000,'t','t')", (i, md5, p, size))
        c.execute("INSERT INTO passages VALUES (?,?,'radio',0,1000,NULL,NULL,NULL,'x')", (i, i))
    c.commit()
    c.close()
    mdir = mesh.mesh_dir(db)
    mesh.init(mdir, "Test", "desktop")
    fp = "cd" * 32

    p = mb.plan(db, mdir, fp, "%.wav")
    check(p["files"] == 2 and p["audio_bytes"] == 10000 and p["peak_bytes"] == 20000 and p["verdict"] == "unknown",
          f"a plan before the phone said anything: {p['files']} files, {p['audio_bytes']} bytes, unknown")
    s = mb.build(db, mdir, fp, "%.wav", confirmed=False)
    check(s["state"] == "needs-confirmation" and s.get("estimate") and "stamp" not in s,
          "unknown free space stops for a yes before anything is built")

    mb.report_storage(mdir, fp, {"available_bytes": 19_000})
    s = mb.build(db, mdir, fp, "%.wav", confirmed=True)
    check(s["state"] == "refused" and not any(f.endswith(".zip") for _, _, fs in os.walk(mdir) for f in fs),
          "above 99% it is refused even with a yes, and no zip is left")

    os.makedirs(member_updates._dir(mdir, fp), exist_ok=True)
    with open(os.path.join(member_updates._dir(mdir, fp), "delivered.json"), "w", encoding="utf-8") as fh:
        json.dump({"b" * 32: "digest"}, fh)
    mb.report_storage(mdir, fp, {"available_bytes": 1_000_000})
    p = mb.plan(db, mdir, fp, "%.wav")
    check(p["files"] == 1 and p["held_already"] == 1 and p["md5s"] == ["a" * 32] and p["verdict"] == "ok",
          "a file the phone holds is left out, and the rest fits")
    s = mb.build(db, mdir, fp, "%.wav", confirmed=False)
    zp = os.path.join(mb._dir(mdir, fp), s.get("stamp", "") + ".zip")
    check(s["state"] == "ready" and not s["estimate"] and os.path.isfile(zp)
          and s["peak_bytes"] == 2 * s["unpacked_bytes"] and s["unpacked_bytes"] > 4000,
          f"it fits: built, measured exactly, and waiting: {s.get('unpacked_bytes')} unpacked")
    names = zipfile.ZipFile(zp).namelist()
    check(any(n.startswith("audio/") and n.endswith("Alpha.wav") for n in names)
          and not any(n.endswith("Beta.wav") for n in names), f"the zip carries what was chosen: {names}")
    o = mb.offered(mdir, fp)
    check(o["state"] == "ready" and o["stamp"] == s["stamp"] and mb.bundle_path(mdir, fp, s["stamp"]) == zp,
          "the phone is offered it, by its stamp")

    mb.report_storage(mdir, fp, {"available_bytes": int(s["peak_bytes"] / 0.9)})
    s2 = mb.build(db, mdir, fp, "%.wav", confirmed=False)
    check(s2["state"] == "needs-confirmation" and not s2["estimate"] and not os.path.isfile(zp)
          and mb.offered(mdir, fp) == {"state": "needs-confirmation", "holds": "phone"},
          "a new build replaces the old offer; built at 90% it waits for a yes, and the phone is told so, "
          "with nothing it could fetch")
    check(not mb.confirm(mdir, fp, "20990101T000000Z-000000") and mb.confirm(mdir, fp, s2["stamp"])
          and mb.offered(mdir, fp)["state"] == "ready", "a yes names the bundle it is for, and then it is offered")
    check(mb.delivered(mdir, fp, s2["stamp"], {"imported": 1})
          and not os.path.isfile(os.path.join(mb._dir(mdir, fp), s2["stamp"] + ".zip"))
          and mb.status(mdir, fp)["state"] == "delivered" and mb.offered(mdir, fp)["state"] == "none",
          "imported: the zip goes, and nothing more is offered")
    check(not mb.delivered(mdir, fp, s2["stamp"], {}), "a second word for the same bundle is refused")
    # The first phone export: imported, then the same selection built again
    # chose the same files (2026-10-17).
    again = mb.plan(db, mdir, fp, "%.wav")
    check(again["files"] == 0 and again["held_already"] == 2,
          f"what a bundle delivered counts as held: the same selection again finds nothing ({again['files']} file(s))")
    s3 = mb.build(db, mdir, fp, "%.wav", confirmed=False)
    check(s3["state"] == "nothing" and "holds every file" in s3["why"], "and building it says so, building nothing")
    check(not any(f.endswith(".md5s.json") for f in os.listdir(mb._dir(mdir, fp))),
          "no list of a delivered bundle's files is left beside it")
    mb._write_status(mdir, fp, {"state": "needs-confirmation", "stamp": "x"})
    check(mb.offered(mdir, fp) == {"state": "needs-confirmation", "holds": "phone"},
          "one waiting for a yes at the hub is told to the phone as that, not as nothing")
    mb._busy[fp] = type("T", (), {"is_alive": lambda self: True})()
    check(mb.offered(mdir, fp) == {"state": "building", "holds": "phone"}, "and one being built, as being built")
    del mb._busy[fp]
    mb.cancel(mdir, fp)

    # A deep music folder: the first phone export failed in Windows' 260-character
    # limit, building under the member's folder, whose name is a 64-character
    # fingerprint (2026-10-17, "browne": 2 of 24 files at 262 and 265).
    deep = os.path.join(music, "A" * 60, "B" * 60)
    os.makedirs(deep)
    long_src = os.path.join(deep, "C" * 50 + ".wav")
    with open(long_src, "wb") as fh:
        fh.write(os.urandom(3000))
    c = sqlite3.connect(db)
    c.execute("INSERT INTO files VALUES (3,?,?,3000,1.0,'wav',1000,'t','t')", ("e" * 32, long_src))
    c.execute("INSERT INTO passages VALUES (3,3,'radio',0,1000,NULL,NULL,NULL,'x')")
    c.commit()
    c.close()
    in_member_dir = os.path.join(mb._dir(mdir, fp), "20261018T000000Z-abcdef", "audio",
                                 os.path.relpath(long_src, music))
    s = mb.build(db, mdir, fp, "%CCCC%", confirmed=True)
    check(s["state"] == "ready" and os.path.isfile(os.path.join(mb._dir(mdir, fp), s["stamp"] + ".zip")),
          f"a file whose place under the member's folder would be {len(os.path.abspath(in_member_dir))} "
          f"characters is bundled all the same: {s.get('state')} {s.get('error', '')[-120:]}")
    mb.cancel(mdir, fp)

    whole_library(db, mdir)

    # Over the members' channel, as the phone does it, with an enrolled key.
    import http.client
    import ssl
    import threading
    import intake
    from test_mesh import Candidate
    from test_programmes import enrol
    srv = intake.serve_members(mdir, "127.0.0.1", 0, db=db)
    port = srv.server_address[1]
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    hub_pem = mesh.pem_of(mesh.hub_certificate(mdir))
    phone = Candidate(tmp, "phone")
    enrol(port, mdir, phone)
    st, out, _ = phone.call(port, "POST", "/member/storage", {"available_bytes": 50_000_000},
                            present=True, pin=hub_pem)
    check(st == 200 and mb.storage(mdir, phone.fp)["available_bytes"] == 50_000_000,
          "the phone says what it has free")
    st, out, _ = phone.call(port, "GET", "/member/bundle", present=True, pin=hub_pem)
    check(st == 200 and out == {"state": "none", "holds": "phone"}, "nothing waits until the Export page builds it")
    s = mb.build(db, mdir, phone.fp, "%.wav", confirmed=False)
    st, out, _ = phone.call(port, "GET", "/member/bundle", present=True, pin=hub_pem)
    check(st == 200 and out["state"] == "ready" and out["stamp"] == s["stamp"] and out["peak_bytes"] == s["peak_bytes"],
          "then it is offered, with the peak the phone checks again")
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.check_hostname = False
    ctx.load_verify_locations(cadata=hub_pem)
    ctx.load_cert_chain(phone.cert_path, phone.key_path)
    conn = http.client.HTTPSConnection("127.0.0.1", port, context=ctx, timeout=10)
    conn.request("GET", f"/member/bundle/{s['stamp']}.zip")
    r = conn.getresponse()
    body = r.read()
    conn.close()
    import hashlib
    check(r.status == 200 and len(body) == s["bytes"] and hashlib.sha256(body).hexdigest() == out["sha256"],
          f"the zip streams whole, and is the one whose hash was offered: {len(body)} of {s['bytes']} bytes")
    st, out, _ = phone.call(port, "POST", f"/member/bundle/{s['stamp']}/imported", {"imported": 2},
                            present=True, pin=hub_pem)
    check(st == 200 and mb.status(mdir, phone.fp)["state"] == "delivered", "its word that it imported ends it")
    # [SPEC-WLM-020]: a whole-library member is offered nothing to remove.
    import phone_files
    phone_files.set_file(db, "a" * 32, False)
    st, out, _ = phone.call(port, "GET", "/member/phone-files", present=True, pin=hub_pem)
    check(st == 200 and out["count"] == 1, "a phone-selection member is told of the file marked not for phones")
    mb.set_holds(mdir, phone.fp, mb.LIBRARY)
    st, out, _ = phone.call(port, "GET", "/member/phone-files", present=True, pin=hub_pem)
    check(st == 200 and out["count"] == 0 and out["not_for_phone"] == [],
          "a whole-library member is told of none, so its Mesh screen offers to remove nothing")
    st, out, _ = phone.call(port, "GET", "/member/bundle", present=True, pin=hub_pem)
    check(st == 200 and out.get("holds") == "library", "and every answer about bundles says what it holds")
    srv.shutdown()

    print(f"\n{len(FAILED)} failure(s)")
    return 1 if FAILED else 0


def whole_library(db: str, mdir: str) -> None:
    """[SPEC-WLM-010]..[SPEC-WLM-040], on the two files `main` made: Alpha
    (4,000 bytes) and Beta (6,000)."""
    import phone_files
    import time
    fp = "ef" * 32
    check(mb.holds(mdir, fp)["holds"] == mb.PHONE, "a member holds the phone selection until a person chooses")
    try:
        mb.set_holds(mdir, fp, "everything")
        check(False, "only phone or library may be chosen")
    except ValueError:
        check(True, "only phone or library may be chosen")

    # The filter: Beta is marked not for phones.
    phone_files.set_file(db, "b" * 32, False)
    mb.report_storage(mdir, fp, {"available_bytes": 10_000_000})
    p = mb.plan(db, mdir, fp, "%a.wav")
    check(p["files"] == 1 and p["not_for_phone"] == 1 and p["holds"] == "phone",
          "the phone selection leaves out a file marked not for phones")
    h = mb.set_holds(mdir, fp, mb.LIBRARY)
    p = mb.plan(db, mdir, fp, "%a.wav")
    check(h["set_by"] == "person" and p["files"] == 2 and p["not_for_phone"] == 0 and p["holds"] == "library",
          "the whole library sends it, and counts none left out")

    # [SPEC-WLM-030]: one volume against the sum; two, each against its half.
    one = mb.fit({"available_bytes": 1000}, 400, 450)
    check(one["volumes"] == 1 and one["peak_bytes"] == 850 and one["verdict"] == "confirm",
          "on one volume the staged bundle and the music placed are one sum: 85% asks")
    two = mb.fit({"available_bytes": 1000, "music_on_card": True, "staging_bytes": 1000, "music_bytes": 100_000},
                 400, 450)
    check(two["volumes"] == 2 and two["verdict"] == "ok" and two["staging_ratio"] == 0.4,
          "with music on a card the same bundle is 40% inside and under 1% on the card: it goes")
    full = mb.fit({"available_bytes": 1000, "music_on_card": True, "staging_bytes": 100_000, "music_bytes": 1000},
                  400, 1500)
    check(full["verdict"] == "refuse", "a card too small for what is placed refuses, whatever is free inside")
    mb.report_storage(mdir, fp, {"available_bytes": 999, "music_on_card": True,
                                 "staging_bytes": 999, "music_bytes": 5000})
    st = mb.storage(mdir, fp)
    check(st["music_on_card"] and st["staging_bytes"] == 999 and st["music_bytes"] == 5000,
          "a card member's report keeps both volumes")
    mb.report_storage(mdir, fp, {"available_bytes": 10_000_000, "music_on_card": True,
                                 "staging_bytes": 10_000_000, "music_bytes": 10_000_000})

    # [SPEC-WLM-080]: the build a member runs, and since when.
    a = mb.report_storage(mdir, fp, {"available_bytes": 1, "app_version": "0.1+aaaaaaa", "app_version_code": 700})
    b = mb.report_storage(mdir, fp, {"available_bytes": 1, "app_version": "0.1+aaaaaaa", "app_version_code": 700})
    check(a["version_since"] == a["reported_at"] and b["version_since"] == a["version_since"]
          and not b.get("previous_version"),
          "a build reported again keeps the time it was first heard")
    c = mb.report_storage(mdir, fp, {"available_bytes": 1, "app_version": "0.1+bbbbbbb", "app_version_code": 701})
    check(c["app_version_code"] == 701 and c["version_since"] == c["reported_at"]
          and c["previous_version"] == "0.1+aaaaaaa",
          "a new build is heard as new, with the one it replaced")

    # [SPEC-WLM-085]: a stop and a failure, logged once each, then quiet.
    stop = {"at": "2026-12-10T00:00:00Z", "job": "transfer", "code": 7, "why": "the network went",
            "state": "screen off, 80% on power, no network", "again": True, "extra": "x" * 9}
    fail = {"at": "2026-12-10T00:01:00Z", "line": "fetching bundle 2 of 9 failed: Connection reset"}
    d0 = mb.storage(mdir, fp)
    d = mb.report_storage(mdir, fp, {"available_bytes": 1, "last_stop": stop, "last_failure": fail})
    heard = mb.troubles_heard(d0, d)
    check(len(heard) == 2 and "transfer" in heard[0] and "run again" in heard[0] and "Connection reset" in heard[1]
          and "extra" not in d["last_stop"],
          "a member's stop and failure are kept, and heard")
    e = mb.report_storage(mdir, fp, {"available_bytes": 1, "last_stop": stop, "last_failure": fail})
    check(mb.troubles_heard(d, e) == [], "the same stop and failure, reported again, are not heard again")
    f2 = dict(fail, at="2026-12-10T00:05:00Z")
    g = mb.report_storage(mdir, fp, {"available_bytes": 1, "last_stop": stop, "last_failure": f2})
    check(mb.troubles_heard(e, g) == [f"a fetch failed at {f2['at']}: {f2['line']}"],
          "a new failure is heard, and the old stop is not")
    mb.report_storage(mdir, fp, {"available_bytes": 10_000_000, "music_on_card": True,
                                 "staging_bytes": 10_000_000, "music_bytes": 10_000_000})

    # [SPEC-WLM-040]: a series. Batches of 5,000 bytes make Alpha and Beta two.
    saved, mb.BATCH_BYTES = mb.BATCH_BYTES, 5000
    try:
        p = mb.plan(db, mdir, fp, "%a.wav")
        check(p["batches"] == 2 and p["batch_files"] == 1 and p["md5s"] == ["a" * 32],
              f"10,000 bytes in batches of 5,000 is a series of two, Alpha first ({p['batches']})")
        s = mb.build(db, mdir, fp, "%a.wav", confirmed=False)
        check(s["state"] == "ready" and s["files"] == 1 and s["series"]["batch"] == 1 and s["series"]["of"] == 2
              and s["series"]["remaining_files"] == 1, "the first bundle carries one file and knows one more follows")
        o = mb.offered(mdir, fp)
        check(o["series"]["batch"] == 1 and o["staging_bytes_needed"] == o["unpacked_bytes"]
              and o["peak_bytes"] == 2 * o["unpacked_bytes"],
              "the member is offered it with what this one bundle needs, on one volume or two")
        check(mb.delivered(mdir, fp, s["stamp"], {"imported": 1}, db), "imported, with the library at hand")
        deadline = time.time() + 30
        while mb.status(mdir, fp)["state"] == "building" and time.time() < deadline:
            time.sleep(0.1)
        s2 = mb.status(mdir, fp)
        check(s2["state"] == "ready" and s2["series"]["batch"] == 2 and s2["files"] == 1
              and s2["series"]["remaining_files"] == 0,
              f"the next is built by itself: bundle {s2.get('series', {}).get('batch')} of 2, the last")
        check(s2["series"].get("delivered_files") == 1 and s2["series"].get("delivered_bytes", 0) > 4000
              and s2["series"].get("begun_at") == s["made_at"],
              "[SPEC-WLM-060] what the series delivered so far rides on to the next bundle, with when it began")

        # [SPEC-WLM-060]: the intake's record of sending a bundle.
        import io
        zp2 = mb.bundle_path(mdir, fp, s2["stamp"])
        sink = io.BytesIO()
        with open(zp2, "rb") as fh:
            mb.send_file(fh, sink, mb.Sending(mdir, fp, s2["stamp"], os.path.getsize(zp2), "tablet"), chunk=1000)
        t = mb.transfer(mdir, fp)
        check(t["state"] == "sent" and t["sent_bytes"] == t["total_bytes"] == len(sink.getvalue())
              and t["stamp"] == s2["stamp"] and t["peer"] == "tablet",
              "a whole send is recorded as sent, every byte counted")

        class Gone(io.BytesIO):
            def write(self, b):
                if self.tell() > 1500:
                    raise ConnectionResetError("the member went")
                return super().write(b)
        try:
            with open(zp2, "rb") as fh:
                mb.send_file(fh, Gone(), mb.Sending(mdir, fp, s2["stamp"], os.path.getsize(zp2), "tablet"), chunk=1000)
            check(False, "a send the member cuts off raises")
        except ConnectionResetError:
            t = mb.transfer(mdir, fp)
            check(t["state"] == "cut-off" and 0 < t["sent_bytes"] < t["total_bytes"],
                  f"a send the member cuts off is recorded as cut off, at {t['sent_bytes']} of {t['total_bytes']}")
        check(mb.delivered(mdir, fp, s2["stamp"], {"imported": 1}, db)
              and mb.status(mdir, fp)["state"] == "delivered" and not mb.status(mdir, fp)["series"]["next"],
              "and the last, imported, ends the series with nothing building")
        again = mb.plan(db, mdir, fp, "%a.wav")
        check(again["files"] == 0 and again["held_already"] == 2, "both are held now")

        # [SPEC-WLM-055]: a zip still being read when its delivery is told. On
        # Windows it cannot be removed yet; the delivery must not fail for it.
        fp3 = "cd" * 31 + "ef"
        mb.set_holds(mdir, fp3, mb.LIBRARY)
        mb.report_storage(mdir, fp3, {"available_bytes": 10_000_000})
        s3 = mb.build(db, mdir, fp3, "%a.wav", confirmed=False)
        zp3 = os.path.join(mb._dir(mdir, fp3), s3["stamp"] + ".zip")
        with open(zp3, "rb"):   # a second download, still streaming
            ok = mb.delivered(mdir, fp3, s3["stamp"], {"imported": 1})
        check(ok and mb.status(mdir, fp3)["state"] == "delivered",
              "a delivery is recorded though its zip is still open elsewhere")
        mb._drop(mdir, fp3)
        check(not os.path.isfile(zp3), "and the zip left behind goes at the next drop")
        mb.cancel(mdir, fp3)

        # A yes to a series is a yes to all of it.
        fp2 = "ab" * 32
        mb.set_holds(mdir, fp2, mb.LIBRARY)
        s = mb.build(db, mdir, fp2, "%a.wav", confirmed=False)
        check(s["state"] == "needs-confirmation" and s["series"]["of"] == 2 and "stamp" not in s,
              "a member that never said what is free waits for a yes, series and all, before building")
        s = mb.build(db, mdir, fp2, "%a.wav", confirmed=True)
        check(s["state"] == "ready" and s["series"]["confirmed"],
              "built anyway, the yes is kept with the series, for the bundles that follow")
        mb.cancel(mdir, fp2)
        check(mb.status(mdir, fp2)["state"] == "none" and not mb.status(mdir, fp2).get("series"),
              "cancelling ends the series")
    finally:
        mb.BATCH_BYTES = saved
    phone_files.set_file(db, "b" * 32, True)


if __name__ == "__main__":
    sys.exit(main())
