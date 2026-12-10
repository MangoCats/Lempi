#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The fleet roster is FLEET001's §1, and every other list of nodes agrees.

`fleet/FLEET001-the-fleet.md` §1 is the roster `[FLT-SHP-010]`: every node,
its ssh address and whether its root is an overlay. Other places name nodes
for their own purposes, and until 2026-12-10 nothing compared them. FLEET001
had already fallen behind the Galaxy Tab that SPEC088 describes as a member.

Tracked, and checked everywhere, CI included:
- CLAUDE.md §4's root table. Each node must be in the roster, with the same
  overlay-or-plain root, and every overlay node in the roster must be in it.
  That count has been wrong in CLAUDE.md before.
- FLEET001's own §2 (where each database lives) and §3 (what each runs) name
  only nodes in §1. §3 has a row for every node but the hub.

Private and gitignored, so checked only where they exist, on the hub. Where
they are absent this says so out loud `[GDE-DEP-060]`:
- `fleet/targets.env`: every `user@host` it addresses is a roster address.
- `fleet/star-plan.json` and `fleet/listener-paths.json`: every node they
  name is in the roster, with the roster's ssh address.

Runs in CI with every `tools/test_*.py`, and from `.githooks/pre-commit`
whenever `fleet/` or CLAUDE.md is staged.

    python tools/test_fleet_roster.py
"""

import json
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import staged  # noqa: E402  -- utf8_output

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
FLEET001 = os.path.join(ROOT, "fleet", "FLEET001-the-fleet.md")
CLAUDE = os.path.join(ROOT, "CLAUDE.md")
# Names the private files and §2 use for the hub, which §1 calls by hostname.
HUB_ALIASES = {"desktop": "GMKtec"}

FAILED = []


def check(cond, msg):
    if not cond:
        FAILED.append(msg)
        print(f"FAIL {msg}")


def key(cell):
    """A node's name as a row gives it: the backticked word a cell opens
    with, else the text before any parenthesis."""
    cell = cell.strip()
    m = re.match(r"`([^`]+)`", cell)
    name = m.group(1) if m else cell.split(" (")[0].strip()
    return HUB_ALIASES.get(name, name)


def table(text, header_start):
    """The rows, as lists of cells, of the table whose header opens with
    `header_start`."""
    lines = text.splitlines()
    for i, line in enumerate(lines):
        if line.startswith(header_start):
            rows = []
            for row in lines[i + 2:]:
                if not row.startswith("|"):
                    break
                rows.append([c.strip() for c in row.strip().strip("|").split("|")])
            return rows
    raise AssertionError(f"no table opening {header_start!r}")


def roster():
    """{name: (ssh or None, overlay?)} from FLEET001 §1."""
    out = {}
    for cells in table(open(FLEET001, encoding="utf-8").read(), "| node | ssh | role |"):
        ssh = re.match(r"`([^`@\s]+@[^`\s]+)`", cells[1])
        out[key(cells[0])] = (ssh.group(1) if ssh else None, "overlay" in cells[4])
    return out


def test_claude_md_overlay_table_matches_the_roster(nodes):
    rows = table(open(CLAUDE, encoding="utf-8").read(), "| node | root |")
    named = {}
    for cells in rows:
        name = key(cells[0])
        named[name] = "overlay" in cells[1]
        check(name in nodes, f"CLAUDE.md §4 names {name}, which FLEET001 §1 does not")
        if name in nodes:
            check(nodes[name][1] == named[name],
                  f"{name}: CLAUDE.md §4 says overlay={named[name]}, FLEET001 §1 says overlay={nodes[name][1]}")
    for name, (_, overlay) in nodes.items():
        if overlay:
            check(named.get(name) is True, f"{name} has an overlay root in FLEET001 and is not one in CLAUDE.md §4")


def test_fleet001s_own_tables_name_roster_nodes(nodes):
    text = open(FLEET001, encoding="utf-8").read()
    for header, every in (("| node | listener (its own) |", True), ("| node | player | notes |", False)):
        names = {key(c[0]) for c in table(text, header)}
        for n in names - set(nodes):
            check(False, f"FLEET001 table {header!r} names {n}, which §1 does not")
        hub = {"GMKtec"} if not every else set()
        for n in set(nodes) - names - hub:
            check(False, f"FLEET001 §1 names {n}, and table {header!r} has no row for it")


def test_private_files_agree(nodes):
    ssh = {s for s, _ in nodes.values() if s}
    by_name = {n: s for n, (s, _) in nodes.items()}
    absent = []

    env = os.path.join(ROOT, "fleet", "targets.env")
    if os.path.exists(env):
        for line in open(env, encoding="utf-8"):
            m = re.match(r"(LEMPI_FLEET|LEMPI_APPLIANCE|LEMPI_SOURCES)=(.*)", line.strip())
            if m:
                for word in m.group(2).strip("\"'").split():
                    addr = word.split(":")[0]
                    check(addr in ssh, f"targets.env {m.group(1)} addresses {addr}, which FLEET001 §1 does not list")
    else:
        absent.append("fleet/targets.env")

    for name, pick in (("star-plan.json", lambda d: d["nodes"]),
                       ("listener-paths.json", lambda d: {k: v for k, v in d.items() if k != "_"})):
        path = os.path.join(ROOT, "fleet", name)
        if not os.path.exists(path):
            absent.append(f"fleet/{name}")
            continue
        for node, entry in pick(json.load(open(path, encoding="utf-8"))).items():
            n = HUB_ALIASES.get(node, node)
            check(n in nodes, f"{name} names {node}, which FLEET001 §1 does not")
            host = entry.get("host") if isinstance(entry, dict) else None
            if n in nodes and host:
                check(host == by_name[n], f"{name}: {node} at {host}, FLEET001 §1 says {by_name[n]}")

    if absent:
        print(f"NOT CHECKED: {', '.join(absent)} absent -- private, so expected in CI; "
              f"their agreement with FLEET001 was not tested")


def main() -> int:
    staged.utf8_output()
    nodes = roster()
    check(len(nodes) >= 8, f"read {len(nodes)} nodes from FLEET001 §1; the table parse is broken")
    test_claude_md_overlay_table_matches_the_roster(nodes)
    test_fleet001s_own_tables_name_roster_nodes(nodes)
    test_private_files_agree(nodes)
    print()
    if FAILED:
        print(f"{len(FAILED)} check(s) failed")
        return 1
    print(f"fleet roster: {len(nodes)} nodes, every list agrees with FLEET001 §1")
    return 0


if __name__ == "__main__":
    sys.exit(main())
