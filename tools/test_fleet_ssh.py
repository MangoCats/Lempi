#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for tools/fleet_ssh.py `[SPEC-SEC-125]`: every command line carries
BatchMode, a connect timeout and a keepalive; and no tool spells its own.

    python tools/test_fleet_ssh.py
"""
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import fleet_ssh  # noqa: E402

FAILED = []


def check(cond, msg):
    print(("ok   " if cond else "FAIL ") + msg)
    if not cond:
        FAILED.append(msg)


def opt(argv, name):
    """The value of `-o name=...` in argv, or None."""
    for i, a in enumerate(argv[:-1]):
        if a == "-o" and argv[i + 1].startswith(name + "="):
            return argv[i + 1].split("=", 1)[1]
    return None


def test_the_options():
    argv = fleet_ssh.ssh("pi@speaker-a", "uptime")
    check(argv[0] == "ssh" and argv[-2:] == ["pi@speaker-a", "uptime"], f"host then command, last: {argv}")
    check(opt(argv, "BatchMode") == "yes", "BatchMode=yes: never a password prompt")
    check(opt(argv, "ConnectTimeout") == "15", "a 15 s connect timeout by default")
    alive = int(opt(argv, "ServerAliveInterval")) * int(opt(argv, "ServerAliveCountMax"))
    check(alive == 60, f"60 s of silence tolerated by default, got {alive}")
    check("-n" not in argv, "standard input kept unless asked")

    argv = fleet_ssh.ssh("pi@speaker-a", "cat", silence=120, connect_timeout=5, no_stdin=True)
    alive = int(opt(argv, "ServerAliveInterval")) * int(opt(argv, "ServerAliveCountMax"))
    check(alive == 120 and opt(argv, "ConnectTimeout") == "5" and argv[1] == "-n",
          f"silence, timeout and -n as asked: {argv}")
    argv = fleet_ssh.ssh("h", "x", silence=25)
    alive = int(opt(argv, "ServerAliveInterval")) * int(opt(argv, "ServerAliveCountMax"))
    check(alive >= 25, f"a silence between intervals is rounded up, never down: {alive}")

    argv = fleet_ssh.scp("a.sql", "pi@speaker-a:/tmp/a.sql")
    check(argv[:2] == ["scp", "-q"] and argv[-2:] == ["a.sql", "pi@speaker-a:/tmp/a.sql"]
          and opt(argv, "BatchMode") == "yes", f"scp: quiet, batch, source then destination: {argv}")


def test_no_tool_spells_its_own():
    # A list literal opening with "ssh" or "scp" is a command line built by
    # hand. Tests are exempt: they build stand-ins.
    pattern = re.compile(r"""\[\s*["'](ssh|scp)["']\s*,""")
    found = []
    for name in sorted(os.listdir(HERE)):
        if not name.endswith(".py") or name.startswith("test_") or name == "fleet_ssh.py":
            continue
        with open(os.path.join(HERE, name), encoding="utf-8") as fh:
            for n, line in enumerate(fh, 1):
                if pattern.search(line) and not line.lstrip().startswith("#"):
                    found.append(f"{name}:{n}")
    check(not found, f"every ssh/scp command line comes from fleet_ssh; built by hand at {found}")


def main() -> int:
    test_the_options()
    test_no_tool_spells_its_own()
    print()
    if FAILED:
        print(f"{len(FAILED)} check(s) failed")
        return 1
    print("fleet_ssh: all checks passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
