# SPDX-License-Identifier: AGPL-3.0-or-later
"""Small helpers that Vipunen's tools each used to write for themselves.

Until 2026-12-10, `say` was defined separately in 53 tools, in 11 versions.
Some encoded for the console and some did not; some took one argument and some
took several. `sha256` was written out three times. The two below are the
union of those versions: every caller of an old copy gets the same output from
this one, and a console that cannot show a character gets a `?` in place of a
crash.

Not used, on purpose, by:
- `star_patch.py`. It is uploaded alone to each node `[SPEC-STAR-080]`, so it
  imports nothing from here.
- `intake.py`. Its `say` stamps each line with the time, because its log is
  read later.
- `backfill_retired.py` and `identify_cd_rips.py`. Their `say` hands on to
  `ingest_cd.say`, which is this one.

A database helper goes in `lempi_db.py` instead (`has_column`, `has_table`,
`sqlite_uri`).
"""

import hashlib
import sys


def say(*parts) -> None:
    """Print `parts` joined by spaces, flushed, and encoded so that the
    console's own code page cannot raise on a character it lacks: on Windows
    a pipe defaults to cp1252, and a curly apostrophe in a title stopped a
    report half way."""
    text = " ".join(str(p) for p in parts)
    enc = sys.stdout.encoding or "utf-8"
    print(text.encode(enc, "replace").decode(enc), flush=True)


def sha256_file(path) -> str:
    """The SHA-256 of a file's bytes, in lower-case hex, read a megabyte at
    a time so a catalogue of a gigabyte or more is never held in memory."""
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()
