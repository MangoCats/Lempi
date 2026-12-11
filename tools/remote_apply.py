#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The one way a tool lands a SQL patch in a node's database over ssh
`[SPEC-DF-131]`: stop the player where one holds the file, refuse a write that
would not survive a reboot, open a read-only catalogue for the write and close
it safely, apply all of the patch or none of it, start the player again
whatever happened, and exit with the patch's own status.

There were four copies of this until 2026-12-10, each with a fix the others
lacked:

- here: the player's shape matched on the node -- a system unit, a user unit,
  or none -- and never `sudo` where there is no system unit `[SPEC-SEC-120]`;
- `jobs.py`'s review push: the catalogue's mount read and stated, an overlay
  refused, a read-only catalogue opened through `lempi-btctl library-rw` and
  closed only over a rollback journal `[SPEC-STAR-104]`, `[BOS-RUN-092]`, and
  `sqlite3 -bail`, so a failed statement cannot let the closing `COMMIT` keep
  half a patch;
- `push_file_tags.py`: `stop && sqlite3 && start`, which leaves the player
  stopped whenever the patch fails `[SPEC-DF-127]`, and fails outright on a
  user-unit or no-unit node;
- `star_distribute.py`: its own orchestration around `star_patch.py`, which
  stays its own -- a plan names the player, and it backs up, rehearses and
  restores -- but reaches the node through `fleet_ssh` like the rest.

The player's shape, as it is matched on the node at run time:

- a system `lempi.service`  -> `sudo systemctl` (the Pi appliances);
- a user `lempi.service`    -> `systemctl --user`, no sudo (`smartboardpc`);
- neither                   -> nothing is stopped (`teacherslounge`).

Every file the patch writes is checked before it is touched, and what is found
is said first `[GDE-DEP-060]`. An overlay is refused: a write there vanishes
at reboot. A read-only *catalogue* is opened by the node's own verb, if it has
one; a read-only file with no verb to open it is refused, never remounted by
hand.
"""
from __future__ import annotations

import os
import shlex
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import fleet_ssh  # noqa: E402


def _header(q_path: str) -> str:
    """The journal-mode bytes (18-19) of a database file, as `attended-import.sh`
    reads them: `11` is a rollback journal, `22` is WAL."""
    return f"$(od -An -tu1 -j18 -N2 {q_path} 2>/dev/null | tr -d ' \\n')"


def _mount_check(path: str, *, openable: bool) -> str:
    """Shell that reads `path`'s mount, says it, and refuses an overlay or a
    read-only mount it cannot open. With `openable`, a read-only mount is
    opened by `lempi-btctl library-rw on`, and `$opened` remembers it."""
    q = shlex.quote(path)
    ro = ("if command -v lempi-btctl >/dev/null 2>&1; then "
          'out=$(sudo lempi-btctl library-rw on 2>&1); echo "library-rw on: $out"; '
          "case \"$out\" in *'\"ok\":true'*) opened=1;; *) rc=1;; esac; "
          'else echo "read-only, and this node has no lempi-btctl library-rw: not opened"; rc=1; fi'
          if openable else
          f'echo "refused: {path} is mounted read-only"; rc=1')
    return (
        f'if [ "$rc" = 0 ]; then '
        f'fs=$(findmnt -no FSTYPE -T {q} 2>/dev/null); '
        f'at=$(findmnt -no TARGET -T {q} 2>/dev/null); '
        f'opts=$(findmnt -no OPTIONS -T {q} 2>/dev/null); '
        f'echo "{path}: on ${{fs:-?}} at ${{at:-?}} (${{opts:-mount unknown}})"; '
        'if [ "$fs" = overlay ]; then '
        'echo "refused: a write to an overlay vanishes at reboot"; rc=1; '
        'else case ",$opts," in *,ro,*) '
        f'{ro};; '
        'esac; fi; fi; '
    )


def apply_patch_cmd(db_path: str, patch_path: str, *, library: str | None = None) -> str:
    """The one-line shell to run as `ssh <host> "<this>"`: `patch_path` applied
    to `db_path`, with `library` attached as `lib` when the patch names the
    catalogue. Paths are quoted, so a path with a space or a shell
    metacharacter is data, not code."""
    q_db, q_patch = shlex.quote(db_path), shlex.quote(patch_path)
    unit = (
        "u=/run/user/$(id -u); "
        "sys=$(systemctl list-unit-files lempi.service 2>/dev/null "
        "| grep -c '^lempi.service' || true); "
        "usr=$(XDG_RUNTIME_DIR=$u systemctl --user list-unit-files lempi.service 2>/dev/null "
        "| grep -c '^lempi.service' || true); "
        'if [ "$sys" != 0 ]; then echo "player: system unit lempi"; '
        'elif [ "$usr" != 0 ]; then echo "player: user unit lempi"; '
        'else echo "player: no lempi unit, nothing to stop"; fi; '
    )
    around = lambda verb: (  # noqa: E731
        f'if [ "$sys" != 0 ]; then sudo systemctl {verb} lempi; '
        f'elif [ "$usr" != 0 ]; then XDG_RUNTIME_DIR=$u systemctl --user {verb} lempi; fi; ')
    if library is None:
        feed = f"sqlite3 -bail {q_db} < {q_patch} || rc=$?; "
    else:
        attach = shlex.quote(f"ATTACH DATABASE '{library}' AS lib;")
        feed = f"{{ echo {attach}; cat {q_patch}; }} | sqlite3 -bail {q_db} || rc=$?; "
    close = ""
    if library is not None:
        q_lib = shlex.quote(library)
        close = (
            'if [ -n "$opened" ]; then '
            f"j={_header(q_lib)}; "
            'if [ "$j" = 22 ]; then echo "catalogue is WAL: switching to DELETE before closing [BOS-RUN-092]"; '
            f"sqlite3 {q_lib} 'PRAGMA journal_mode=DELETE;'; j={_header(q_lib)}; fi; "
            'if [ "$j" = 11 ]; then out=$(sudo lempi-btctl library-rw off 2>&1); '
            'echo "library-rw off: $out"; '
            "case \"$out\" in *'\"ok\":true'*) ;; *) echo \"COULD NOT close the catalogue\"; "
            '[ "$rc" = 0 ] && rc=1;; esac; '
            'else echo "catalogue journal is not a rollback journal (header $j): '
            'LEFT READ-WRITE rather than risk the outage [BOS-RUN-092]"; [ "$rc" = 0 ] && rc=1; fi; fi; '
        )
    return (
        unit + around("stop") + "rc=0; opened=; "
        + _mount_check(db_path, openable=False)
        + (_mount_check(library, openable=True) if library is not None else "")
        + 'if [ "$rc" = 0 ]; then ' + feed + "fi; "
        + close
        + around("start") + "exit $rc"
    )


def push_patch(remote: str, sql_text: str, *, library: str | None = None,
               name: str = "lempi-patch", timeout: float = 60) -> tuple[bool, str]:
    """`sql_text` landed in the database `remote` names (`user@host:/path`),
    through `apply_patch_cmd`: uploaded to the node's `/tmp`, applied, and
    the output of both steps returned. The local copy is written to this
    machine's temporary folder, never the current directory, and removed."""
    host, sep, path = remote.partition(":")
    if not sep or not path:
        return False, f"remote must be user@host:/path, got {remote!r}"
    remote_tmp = f"/tmp/{name}.sql"
    fd, local = tempfile.mkstemp(prefix=f"{name}-", suffix=".sql")
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as fh:
            fh.write(sql_text)
        r = subprocess.run(fleet_ssh.scp(local, f"{host}:{remote_tmp}"), capture_output=True,
                           text=True, stdin=subprocess.DEVNULL, timeout=timeout)
        if r.returncode != 0:
            return False, (r.stderr or r.stdout or "scp failed").strip()[:300]
        r = subprocess.run(fleet_ssh.ssh(host, apply_patch_cmd(path, remote_tmp, library=library),
                                         no_stdin=True),
                           capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=timeout)
        return r.returncode == 0, (r.stdout + r.stderr).strip()
    finally:
        try:
            os.remove(local)
        except OSError:
            pass
