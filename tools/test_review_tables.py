#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The three review tables have two definitions, and this holds them equal.

`id_reviews`, `boundary_reviews` and `artist_reviews` are made by the player
on open (`player/core/src/db/player_store.rs`, `ensure_review_table` and its
two siblings) and by Vipunen's `tools/apply_changes.py` (`ensure_review_tables`)
for a file no player has opened. Each keeps its own `CREATE TABLE` and its own
list of columns added later. SPEC080 names `PlayerStore` as their maker.

They were agreed by maintenance alone until 2026-12-10. This reads the Rust
constants out of the source, builds every table both ways in memory, and
compares the columns each ends with: name, type, NOT NULL, default and key.
Column order is not compared, since one side creates what the other adds.

Parsing rather than compiling, so it takes well under a second: it runs from
`.githooks/pre-commit` whenever either file is staged, as well as in CI with
every other `test_*.py`.

    python tools/test_review_tables.py
"""

import os
import re
import sqlite3
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import apply_changes  # noqa: E402

RUST = os.path.join(HERE, "..", "player", "core", "src", "db", "player_store.rs")
TABLES = ("id_reviews", "boundary_reviews", "artist_reviews")

FAILED = []


def check(cond, msg):
    if not cond:
        FAILED.append(msg)
        print(f"FAIL {msg}")


def rust_str(src, name):
    """The value of `const NAME: &str = "...";` in `src`."""
    m = re.search(r"const " + name + r': &str = "(.*?)";', src, re.S)
    if not m:
        raise AssertionError(f"{name} not found in player_store.rs")
    return m.group(1)


def rust_list(src, name):
    """The strings of `const NAME: [&str; N] = [...];` in `src`."""
    m = re.search(r"const " + name + r": \[&str; \d+\] = \[(.*?)\];", src, re.S)
    if not m:
        raise AssertionError(f"{name} not found in player_store.rs")
    return re.findall(r'"([^"]*)"', m.group(1))


def rust_side():
    src = open(RUST, encoding="utf-8").read()
    conn = sqlite3.connect(":memory:")
    for table, create, columns in (
            ("id_reviews", "REVIEW_TABLE", ["REVIEW_COLUMNS"]),
            ("boundary_reviews", "BOUNDARY_REVIEW_TABLE",
             ["BOUNDARY_REVIEW_COLUMNS", "BOUNDARY_REVIEW_FADE_COLUMNS"]),
            ("artist_reviews", "ARTIST_REVIEW_TABLE", ["ARTIST_REVIEW_COLUMNS"])):
        conn.executescript(rust_str(src, create))
        for name in columns:
            for column in rust_list(src, name):
                conn.execute(f"ALTER TABLE {table} ADD COLUMN {column}")
    return conn


def python_side():
    conn = sqlite3.connect(":memory:")
    apply_changes.ensure_review_tables(conn)
    return conn


def shape(conn, table):
    """{column: (type, notnull, default, pk)} -- order deliberately dropped."""
    return {r[1]: (r[2].upper(), r[3], r[4], r[5])
            for r in conn.execute(f"PRAGMA table_info({table})")}


def test_both_definitions_make_the_same_tables():
    rust, python = rust_side(), python_side()
    for table in TABLES:
        r, p = shape(rust, table), shape(python, table)
        check(len(r) > 3, f"{table}: only {len(r)} columns read from the Rust side; the parse is broken")
        for col in sorted(set(r) | set(p)):
            check(r.get(col) == p.get(col),
                  f"{table}.{col}: player_store.rs makes {r.get(col)}, apply_changes.py makes {p.get(col)}")


def main() -> int:
    test_both_definitions_make_the_same_tables()
    print()
    if FAILED:
        print(f"{len(FAILED)} check(s) failed")
        return 1
    print("review tables: both definitions agree")
    return 0


if __name__ == "__main__":
    sys.exit(main())
