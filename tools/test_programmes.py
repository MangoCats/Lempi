#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for tools/programmes.py [SPEC062]: the hub's fingerprint is the
player's, a version is content the hub has held, and an assigned member is
handed its programme over the members' channel and says what it runs."""
import hashlib
import json
import os
import secrets
import sqlite3
import sys
import tempfile
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import intake  # noqa: E402
import mesh  # noqa: E402
import programmes as pg  # noqa: E402
from test_mesh import Candidate  # noqa: E402

FAILED = []


def check(cond, msg):
    print(("ok   " if cond else "FAIL ") + msg)
    if not cond:
        FAILED.append(msg)


def slot(name, start, seeds):
    return {"name": name, "start": start, "seeds": list(seeds)}


def enrol(port, mdir, phone):
    """The enrolment test_mesh walks through, start to accept."""
    st, out, seen = phone.call(port, "POST", "/enrol/start",
                               {"certificate": phone.pem, "name": "Pixel", "role": "phone"})
    sid, commit = out["session"], out["commit"]
    nonce_c = secrets.token_hex(16)
    st, out, _ = phone.call(port, "POST", "/enrol/nonce", {
        "session": sid, "nonce": nonce_c, "signature": phone.sign(f"lempi-enrol|{sid}|{commit}|{nonce_c}")})
    code = mesh.code(seen, phone.fp, out["nonce"], nonce_c)
    phone.call(port, "POST", "/enrol/confirm",
               {"session": sid, "signature": phone.sign(f"lempi-confirm|{sid}|{code}")})
    mesh.accept(mdir, sid)


def test_player_hand_over(c, mdir, tmp):
    """[SPEC-PGM-310] for a player, which has no client for the members'
    channel: the hub hands it the programme signed on its own port, records
    its signed answer, and hands it again only while it lacks the current
    version. A local server plays the player's part (`programme_node.rs`)."""
    import http.server
    from cryptography.hazmat.primitives import serialization
    player = Candidate(tmp, "box")
    r = mesh.roster(mdir)
    r["members"].append(mesh.member_entry(mesh.cert_from_pem(player.pem), "player", "Box"))
    mesh.publish(mdir, r)
    mesh_pub = serialization.load_pem_public_key(mesh.roster(mdir)["mesh"]["public_key"].encode())
    mode, seen = {"v": "current"}, []
    # What the stand-in player runs and holds, as `programme_node.rs` keeps it.
    node = {"current": {"name": None, "source": "node", "hub_version": None, "fingerprint": "e" * 64},
            "waiting": None}

    class Player(http.server.BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            req = json.loads(body["request"])
            seen.append((self.path, req, mesh.verify(mesh_pub, body["request"].encode(), body["signature"])))
            if mode["v"] == "old":
                out, code = json.dumps({"error": "unknown"}).encode(), 409
            else:
                p, outcome = req["programme"], None
                if p is not None:
                    fp = pg.fingerprint(p["slots"])
                    node["waiting"] = {"name": p["name"], "hub_version": p["version"], "fingerprint": fp, "kept": False}
                    outcome = "asking"
                result = {"outcome": outcome, "current": node["current"], "waiting": node["waiting"]}
                ans = json.dumps({"op": req["op"], "nonce": req["nonce"], "node": req["node"], "result": result})
                out, code = json.dumps({"answer": ans, "signature": player.sign(ans)}).encode(), 200
            self.send_response(code)
            self.send_header("Content-Length", str(len(out)))
            self.end_headers()
            self.wfile.write(out)

    srv = http.server.HTTPServer(("127.0.0.1", 0), Player)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    where = {"fingerprint": player.fp, "address": "127.0.0.1", "web_port": srv.server_address[1]}
    real = mesh.sync_players
    mesh.sync_players = lambda _mdir: {player.fp: where}
    try:
        pg.assign(c, player.fp, "WKMP")
        said = pg.push(c, mdir, player.fp)
        path, req, signed = seen[-1]
        check(path == "/mesh/programme" and signed and req["op"] == "programme" and req["node"] == player.fp,
              f"the player is handed it signed by the mesh key, addressed to it: {path} {req['op']}")
        check(req["programme"]["name"] == "WKMP" and req["programme"]["version"] == 3,
              "the current version, whole")
        check(said == {"Box": "asked whether to replace its programme with WKMP version 3"}, f"and says so: {said}")
        box = next(n for n in pg.standing(c, mdir)["nodes"] if n["node"] == "Box")
        check(box["state"] == "asked about version 3; no answer yet", f"its signed answer is recorded: {box['state']}")
        n = len(seen)
        said = pg.push(c, mdir)
        check(said == {"Box": "asked about WKMP version 3; no answer yet"} and len(seen) == n + 1
              and seen[-1][1]["programme"] is None,
              f"a player asked and not yet answering is asked where it stands, sent nothing [SPEC-PGM-545]: {said}")
        w = node["waiting"]
        node["current"] = {"name": w["name"], "source": "hub", "hub_version": w["hub_version"],
                           "fingerprint": w["fingerprint"]}
        node["waiting"] = None
        said = pg.push(c, mdir)
        box = next(n for n in pg.standing(c, mdir)["nodes"] if n["node"] == "Box")
        check(said == {"Box": "runs WKMP version 3"} and box["state"] == "runs version 3, the current one",
              f"a Replace pressed there reaches the hub at the next push: {said} / {box['state']}")
        n = len(seen)
        check(pg.push(c, mdir) == {} and len(seen) == n,
              "a player running the current version is not asked again, and a phone never is")
        pg.store(c, "WKMP", [slot("Kept", "04:00", "y")], "test")
        pg.push(c, mdir)
        node["waiting"]["kept"] = True
        said = pg.push(c, mdir)
        check(said == {"Box": "keeps its own over WKMP version 4"}, f"a Keep pressed there reaches it too: {said}")
        n = len(seen)
        check(pg.push(c, mdir) == {} and len(seen) == n,
              "and a player heard to keep its own is not asked again about that version [SPEC-PGM-050]")
        pg.store(c, "WKMP", [slot("Only", "05:00", "z")], "test")
        mode["v"] = "old"
        said = pg.push(c, mdir)
        check(said == {"Box": "its player is older than the hand-over: a current build takes it"},
              f"a newer version is handed over; an older player says it cannot take it: {said}")
        mesh.sync_players = lambda _mdir: {}
        said = pg.push(c, mdir)
        check(said == {"Box": "not found on the network: handed it at the next push"}, f"nor one not found: {said}")
    finally:
        mesh.sync_players = real
        srv.shutdown()


def main() -> int:
    # The player's own example, from `programme.rs`'s test of its canonical
    # form [SPEC-PGM-110]: the same text here, so the same fingerprint.
    two = [slot("Mellow", "22:00", "ba"), slot("Soft", "04:00", "c")]
    check(pg.canonical(two) == '[{"name":"Soft","seeds":["c"],"start":"04:00"},'
                               '{"name":"Mellow","seeds":["a","b"],"start":"22:00"}]',
          "the canonical form is the player's, slot order and seed order aside")
    check(pg.canonical([slot("Ä", None, [])]) == '[{"name":"Ä","seeds":[],"start":null}]',
          "unescaped UTF-8, and a missing start written as null, as the player writes it")
    check(pg.fingerprint([slot("Soft", "4:00", "c"), slot("Mellow", "22:00", "ab")]) == pg.fingerprint(two),
          "a start written 4:00 and seeds in another order are the same content")
    # A Pause slot alone carries the key [SPEC-PAU-035], as `programme.rs` writes it.
    night = {"name": "Night", "start": "23:00", "seeds": [], "pause": True}
    check(pg.canonical([night, slot("Soft", "04:00", "c")])
          == '[{"name":"Soft","seeds":["c"],"start":"04:00"},'
             '{"name":"Night","pause":true,"seeds":[],"start":"23:00"}]',
          "a Pause slot's key sorts where the player's does, and no other slot has one")
    check(pg.fingerprint([slot("Soft", "04:00", "c")])
          == "96141e8d971c2a249d9f1485e7d28cffea4f153c73348970ade6b133401c6b2e",
          "a programme from before Pause slots keeps its fingerprint, the one programme.rs pins")
    check(pg.fingerprint([dict(night, pause=False)]) != pg.fingerprint([night]), "the flag is content")

    tmp = tempfile.mkdtemp()
    db = os.path.join(tmp, "library.db")
    sqlite3.connect(db).close()
    c = pg.connect(db)
    check(os.path.basename(pg.sidecar_for(db)) == "library.console.db", "kept in the console's sidecar")

    a = pg.store(c, "WKMP", two, "test")
    check(a == {"programme": "WKMP", "version": 1, "fingerprint": pg.fingerprint(two), "new": True},
          f"the first content is version 1: {a}")
    again = pg.store(c, " wkmp ", list(reversed(two)), "elsewhere")
    check(again["version"] == 1 and not again["new"] and again["programme"] == "WKMP",
          "the same content under the same name, however written, is the version already held")
    three = two + [slot("Night", "02:00", "n")]
    check(pg.store(c, "WKMP", three, "test")["version"] == 2, "different content is the next version")

    # A listener file's programme, as the hub's own player holds it.
    lis = os.path.join(tmp, "listener.db")
    l = sqlite3.connect(lis)
    l.executescript("CREATE TABLE listener_programs (program_id INTEGER PRIMARY KEY, name TEXT, start_time TEXT);"
                    "CREATE TABLE listener_program_seeds (program_id INTEGER, mbid TEXT, position INTEGER);"
                    "INSERT INTO listener_programs VALUES (1,'Soft','04:00'),(2,'Mellow','22:00');"
                    "INSERT INTO listener_program_seeds VALUES (1,'c',1),(2,'b',1),(2,'a',2);")
    l.commit()
    l.close()
    name, slots = pg.read_listener(lis)
    check(name is None and pg.fingerprint(slots) == pg.fingerprint(two),
          "a listener file's slots read back as the same content, unnamed when it records no name")

    mdir = mesh.mesh_dir(db)
    mesh.init(mdir, "Test mesh", "desktop")
    hub_pem = mesh.pem_of(mesh.hub_certificate(mdir))
    srv = intake.serve_members(mdir, "127.0.0.1", 0, db=db)
    port = srv.server_address[1]
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    phone = Candidate(tmp, "phone")
    enrol(port, mdir, phone)

    st, out, _ = phone.call(port, "GET", "/member/programme", present=True, pin=hub_pem)
    check(st == 200 and out == {"programme": None}, f"nothing assigned, nothing handed over: {out}")
    check(pg.find_member(mdir, "pixel")["fingerprint"] == phone.fp, "a member is found by its name")
    pg.assign(c, phone.fp, "wkmp")
    st, out, _ = phone.call(port, "GET", "/member/programme", present=True, pin=hub_pem)
    p = out["programme"]
    check(st == 200 and p["name"] == "WKMP" and p["version"] == 2 and p["fingerprint"] == pg.fingerprint(three)
          and pg.fingerprint(p["slots"]) == p["fingerprint"],
          "the member is handed the current version, whole, its fingerprint its content's")
    s = pg.standing(c, mdir)
    check(s["nodes"][0]["state"] == "not heard from yet" and s["nodes"][0]["sent_version"] == 2
          and s["nodes"][0]["node"] == "Pixel", f"the hub records what it handed over: {s['nodes']}")

    waiting = {"name": "WKMP", "hub_version": 2, "fingerprint": p["fingerprint"], "kept": False}
    st, out, _ = phone.call(port, "POST", "/member/programme/state",
                            {"name": None, "fingerprint": "f" * 64, "source": "node", "hub_version": None,
                             "waiting": waiting}, present=True, pin=hub_pem)
    check(st == 200 and out["assigned"], "the member says what it runs")
    check(pg.standing(c, mdir)["nodes"][0]["state"] == "asked about version 2; no answer yet",
          "and the hub reads it as a question waiting")
    phone.call(port, "POST", "/member/programme/state",
               {"name": "WKMP", "fingerprint": p["fingerprint"], "source": "hub", "hub_version": 2,
                "waiting": None}, present=True, pin=hub_pem)
    check(pg.standing(c, mdir)["nodes"][0]["state"] == "runs version 2, the current one",
          "and, replaced, as running the current version")
    pg.store(c, "WKMP", three + [slot("Dawn", "06:00", "d")], "test")
    check(pg.standing(c, mdir)["nodes"][0]["state"] == "runs version 2, an older one",
          "a newer version leaves it on an older one until it asks again")

    # Seeds without flavor are named, with their slot [SPEC-DIR-142].
    music = os.path.join(tmp, "music.db")
    m = sqlite3.connect(music)
    m.executescript("CREATE TABLE flavor (subject_kind TEXT, subject_id TEXT, characteristic TEXT);"
                    "CREATE TABLE recordings (mbid TEXT PRIMARY KEY, title TEXT);"
                    "INSERT INTO flavor VALUES ('recording','a','danceability');"
                    "INSERT INTO recordings VALUES ('b','Bare');")
    m.commit()
    m.close()
    u = pg.unflavored(music, two)
    check(sorted((x["slot"], x["mbid"], x["title"]) for x in u)
          == [("Mellow", "b", "Bare"), ("Soft", "c", None)],
          f"each seed without flavor is named with its slot, a title where the library has one: {u}")
    check(pg.unflavored(None, two) is None and pg.unflavored(os.path.join(tmp, "absent", "x.db"), two) is None,
          "no library, or one that cannot be opened, is 'could not be checked', not 'none'")
    cur = pg.standing(c, mdir, music)["programmes"][0]["versions"][-1]
    check(cur["unflavored"] is not None and {x["mbid"] for x in cur["unflavored"]} >= {"b", "c"},
          f"the current version carries its seeds without flavor: {cur.get('unflavored')}")

    try:
        pg.store(c, "WKMP", [slot("Late", None, "x")], "test")
        check(False, "a slot without a start time is refused")
    except ValueError as e:
        check("Late" in str(e), f"a slot without a start time is refused, by name: {e}")

    stranger = Candidate(tmp, "stranger")
    try:
        stranger.call(port, "GET", "/member/programme", present=True, pin=hub_pem)
        check(False, "a stranger is refused")
    except Exception:
        check(True, "a stranger's key is refused at the handshake")
    srv.shutdown()
    test_player_hand_over(c, mdir, tmp)
    c.close()
    print(f"\n{len(FAILED)} failure(s)")
    return 1 if FAILED else 0


if __name__ == "__main__":
    sys.exit(main())
