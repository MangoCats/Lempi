#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for tools/remote_apply.py `[SPEC-DF-131]`, `[SPEC-SEC-120]`.

The generated shell is run for real, in Git's `sh`, against stand-in
`systemctl`, `sudo`, `findmnt`, `lempi-btctl`, `od` and `sqlite3` on PATH, so
what is pinned is behaviour -- which player was stopped, whether sudo was used,
what touched the node in what order -- not the string's spelling.

The read-only, WAL and overlay cases came here from `test_jobs_remote_push.py`
on 2026-12-10, when the review push's own copy of this shell was folded in.
"""
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import remote_apply  # noqa: E402

# A POSIX shell to run the generated command under. `sh` is preferred: on
# Windows `bash` on PATH is often WSL's, which cannot see this Git checkout,
# while `sh` resolves to Git's own. None means no POSIX shell -- skip, loudly.
SH = shutil.which("sh") or shutil.which("bash")

FAILED = []

LISTENER = "/var/lempi/listener.db"
LIBRARY = "/srv/library/library.db"


def check(cond, msg):
    print(("ok   " if cond else "FAIL ") + msg)
    if not cond:
        FAILED.append(msg)


# Each stand-in logs its own call, one line, to $CALLS.
FAKES = {
    # `--user` is recognised by the first argument; list-unit-files answers
    # per the SYS/USR the case sets.
    "systemctl": 'if [ "$1" = --user ]; then scope=user; shift; else scope=system; fi; '
                 'case "$1" in list-unit-files) '
                 'if [ "$scope" = user ]; then [ "${USR:-0}" = 1 ] && echo "lempi.service enabled"; '
                 'else [ "${SYS:-0}" = 1 ] && echo "lempi.service enabled"; fi ;; '
                 'stop|start) echo "systemctl $scope $1 $2" >> "$CALLS" ;; esac; exit 0',
    "sudo": 'echo "sudo $1 $2 $3" >> "$CALLS"; exec "$@"',
    # The catalogue answers as the case sets; every other file is plain ext4.
    "findmnt": 'case "$4" in *library.db) fs="${LIB_FS:-ext4}"; o="${LIB_OPTS:-rw}";; '
               '*) fs="${DB_FS:-ext4}"; o="${DB_OPTS:-rw}";; esac; '
               'case "$2" in FSTYPE) echo "$fs";; TARGET) echo /mnt;; OPTIONS) echo "$o";; esac',
    # `on` fails when told to; `off` succeeds. The real verb answers JSON.
    "lempi-btctl": 'echo "lempi-btctl $*" >> "$CALLS"; '
                   'if [ "$2" = on ] && [ "${ON_RC:-0}" != 0 ]; then '
                   'echo \'{"ok":false,"error":"could not remount"}\'; exit 1; fi; '
                   'echo \'{"ok":true,"mount":"/srv/library","was":"ro"}\'',
    # The catalogue's header, bytes 18-19: each call reads the next value of
    # $JOURNAL ("11", "22", "22 11" ...), so a switch can be followed.
    "od": 'n=$(cat "$CALLS.od" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$CALLS.od"; '
          'set -- $JOURNAL; i=1; v=$1; for x in "$@"; do [ $i = $n ] && v=$x; i=$((i+1)); done; '
          'printf "   %s   %s\\n" "${v%?}" "${v#?}"',
    # Logs its arguments and the first line it is fed; fails if FAIL_SQL is set.
    "sqlite3": 'echo "sqlite3 $*" >> "$CALLS"; '
               'case "$2" in PRAGMA*) exit 0;; esac; '
               'head -1 >> "$CALLS"; cat > /dev/null; exit "${FAIL_SQL:-0}"',
}


def run(env_case, library=None):
    """The command, run once; (exit status, what touched the node, stdout)."""
    tmp = tempfile.mkdtemp()
    bind = os.path.join(tmp, "bin")
    os.makedirs(bind)
    for name, body in FAKES.items():
        p = os.path.join(bind, name)
        with open(p, "w", encoding="utf-8", newline="\n") as fh:
            fh.write("#!/bin/sh\n" + body + "\n")
        os.chmod(p, 0o755)
    calls = os.path.join(tmp, "calls")
    open(calls, "w").close()
    # A real patch file, so the redirect opens as it does on a node. Forward
    # slashes: Git's sh opens `C:/…`, not `C:\…`.
    patch = os.path.join(tmp, "patch.sql")
    with open(patch, "w", encoding="utf-8", newline="\n") as fh:
        fh.write("BEGIN IMMEDIATE;\nCOMMIT;\n")
    env = dict(os.environ, CALLS=calls.replace("\\", "/"), JOURNAL="11")
    env.update(env_case)
    env["PATH"] = bind + os.pathsep + env["PATH"]
    cmd = remote_apply.apply_patch_cmd(LISTENER, patch.replace("\\", "/"), library=library)
    r = subprocess.run([SH, "-c", cmd], env=env, capture_output=True, text=True)
    with open(calls, encoding="utf-8") as fh:
        steps = fh.read().splitlines()
    # `sudo` logs itself and then runs what it was given: keep the inner call.
    return r.returncode, [s for s in steps if not s.startswith("sudo ")], steps, r.stdout


def test_player_shapes():
    print("the player is matched on the node: a system unit, a user unit, or none")
    rc, steps, raw, out = run({"SYS": "1"})
    check(steps[0] == "systemctl system stop lempi" and steps[-1] == "systemctl system start lempi"
          and "sudo systemctl stop lempi" in raw, f"system node: sudo stop first, start last: {raw}")
    check(any(s.startswith(f"sqlite3 -bail {LISTENER}") for s in steps), "system node: the patch is applied")
    check(rc == 0 and "player: system unit lempi" in out, f"system node: rc 0, and it says so: {rc} {out!r}")

    rc, steps, raw, out = run({"USR": "1"})
    check(steps[0] == "systemctl user stop lempi" and steps[-1] == "systemctl user start lempi",
          f"user node: --user stop and start: {steps}")
    check(not any(s.startswith("sudo ") for s in raw), f"user node: sudo is NEVER used: {raw}")
    check(rc == 0 and "player: user unit lempi" in out, f"user node: rc 0, and it says so: {out!r}")

    rc, steps, raw, out = run({})
    check(not any(" stop " in s or " start " in s for s in steps), f"no-unit node: nothing stopped: {steps}")
    check(not any(s.startswith("sudo ") for s in raw), "no-unit node: sudo is NEVER used")
    check(rc == 0 and any(s.startswith("sqlite3") for s in steps), "no-unit node: the patch is still applied")


def test_a_failed_patch():
    print("a failed patch: its status survives, and the player is started again")
    # The fault push_file_tags.py's own `stop && sqlite3 && start` had until
    # 2026-12-10: the patch fails, the start never runs [SPEC-DF-127].
    rc, steps, _, _ = run({"SYS": "1", "FAIL_SQL": "5"})
    check(rc == 5, f"the patch's own rc survives, got {rc}")
    check(steps[-1] == "systemctl system start lempi", f"and the player is restarted even so: {steps}")


def test_the_files_written():
    print("each file the patch writes: an overlay refused, a read-only catalogue opened and closed")
    rc, steps, _, out = run({"SYS": "1", "DB_FS": "overlay"})
    check(rc == 1 and not any(s.startswith("sqlite3") for s in steps)
          and steps[-1] == "systemctl system start lempi" and "vanishes at reboot" in out,
          f"a database on an overlay is refused, the player started again: rc={rc} {steps}")
    rc, steps, _, out = run({"SYS": "1", "DB_OPTS": "ro"})
    check(rc == 1 and not any(s.startswith("sqlite3") for s in steps) and "mounted read-only" in out,
          f"a read-only database that is not the catalogue is refused: rc={rc} {steps}")

    attached = [f"sqlite3 -bail {LISTENER}", f"ATTACH DATABASE '{LIBRARY}' AS lib;"]
    rc, steps, _, out = run({"SYS": "1", "LIB_OPTS": "ro,noatime"}, library=LIBRARY)
    want = ["systemctl system stop lempi", "lempi-btctl library-rw on", *attached,
            "lempi-btctl library-rw off", "systemctl system start lempi"]
    check(rc == 0 and steps == want, f"read-only catalogue: open, patch, close, start; got rc={rc} {steps}")
    check("library-rw on:" in out and "library-rw off:" in out and "(ro,noatime)" in out,
          f"and it says what it found and did: {out!r}")

    rc, steps, _, _ = run({"SYS": "1", "LIB_OPTS": "ro", "FAIL_SQL": "1"}, library=LIBRARY)
    check(rc == 1 and steps[-2:] == ["lempi-btctl library-rw off", "systemctl system start lempi"],
          f"a failed patch still closes the catalogue and starts the player: rc={rc} {steps}")

    rc, steps, _, _ = run({"SYS": "1", "LIB_OPTS": "ro", "JOURNAL": "22 11"}, library=LIBRARY)
    check(rc == 0 and f"sqlite3 {LIBRARY} PRAGMA journal_mode=DELETE;" in steps
          and steps[-2:] == ["lempi-btctl library-rw off", "systemctl system start lempi"],
          f"a WAL catalogue is switched to DELETE, then closed: rc={rc} {steps}")

    rc, steps, _, out = run({"SYS": "1", "LIB_OPTS": "ro", "JOURNAL": "22 22"}, library=LIBRARY)
    check(rc == 1 and "lempi-btctl library-rw off" not in steps and "LEFT READ-WRITE" in out,
          f"a catalogue still WAL is left read-write, loudly, and fails: rc={rc} {steps}")

    rc, steps, _, _ = run({"SYS": "1", "LIB_OPTS": "rw,relatime,errors=remount-ro"}, library=LIBRARY)
    check(rc == 0 and not any(s.startswith("lempi-btctl") for s in steps),
          f"a writable catalogue is not opened or closed (errors=remount-ro is not ro): {steps}")

    rc, steps, _, _ = run({"SYS": "1", "LIB_FS": "overlay"}, library=LIBRARY)
    check(rc == 1 and not any(s.startswith("sqlite3") for s in steps),
          f"a catalogue on an overlay is refused: rc={rc} {steps}")

    rc, steps, _, _ = run({"SYS": "1", "LIB_OPTS": "ro", "ON_RC": "1"}, library=LIBRARY)
    check(rc == 1 and not any(s.startswith("sqlite3") for s in steps)
          and "lempi-btctl library-rw off" not in steps and steps[-1] == "systemctl system start lempi",
          f"a catalogue that will not open is not written or closed: rc={rc} {steps}")


def test_no_verb_to_open():
    print("a read-only catalogue on a node with no lempi-btctl is refused, not remounted by hand")
    saved = FAKES.pop("lempi-btctl")
    try:
        rc, steps, _, out = run({"SYS": "1", "LIB_OPTS": "ro"}, library=LIBRARY)
    finally:
        FAKES["lempi-btctl"] = saved
    # The fake is gone from the stand-ins' folder, but a real one may be on
    # this machine's PATH; only a machine without one can run this check.
    if shutil.which("lempi-btctl"):
        print("     (skipped: this machine has a real lempi-btctl on PATH)")
        return
    check(rc == 1 and not any(s.startswith("sqlite3") for s in steps) and "no lempi-btctl" in out,
          f"refused, and said: rc={rc} {steps} {out!r}")


def main() -> int:
    if not SH:
        print("remote_apply: SKIPPED -- no POSIX shell (sh/bash) on PATH to run the "
              "generated command. That is a skip, not a pass.", file=sys.stderr)
        return 0
    test_player_shapes()
    test_a_failed_patch()
    test_the_files_written()
    test_no_verb_to_open()
    print()
    if FAILED:
        print(f"{len(FAILED)} check(s) failed")
        return 1
    print("remote_apply: all checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
