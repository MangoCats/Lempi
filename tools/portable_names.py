#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Names every file system holds `[SPEC089]`: one fold, one cleaner, one placer.

* `fold(name)` -- the comparison NTFS and exFAT make: NFC, then lower-cased
  character by character `[SPEC-PNM-010]`. Not Unicode's `casefold`: those
  file systems hold `ß` and `ss` as two names.
* `clean(part)` -- a name every host accepts `[SPEC-PNM-015]`: Windows'
  forbidden characters and controls become `_`, no trailing dot or space, a
  reserved device name is prefixed `_`, and the result is NFC `[SPEC-PNM-012]`.
* `place(root, parts)` -- each part cleaned, then spelled as the folder
  already there spells it, when one equal under the fold exists
  `[SPEC-PNM-020]`.
* `read_back(path)` -- the path as the file system lists it, component by
  component `[SPEC-PNM-030]`. On Windows, asking the OS for a path echoes the
  spelling asked for; only a listing says what is stored.

The cases both this and its Rust twin must agree on are in
`fixtures/names/fold.tsv` `[GDE-CLI-100]`.
"""
from __future__ import annotations

import os
import re
import unicodedata

FORBIDDEN = re.compile(r'[<>:"/\\|?*\x00-\x1f]')
RESERVED = frozenset({"CON", "PRN", "AUX", "NUL",
                      *(f"COM{i}" for i in range(1, 10)), *(f"LPT{i}" for i in range(1, 10))})


def fold(name: str) -> str:
    """Two names a case-insensitive file system holds as one fold equal."""
    return unicodedata.normalize("NFC", name).lower()


def clean(part: str) -> str:
    """`part` as a single path component every host in `[SPEC-PNM-005]` holds."""
    s = FORBIDDEN.sub("_", unicodedata.normalize("NFC", str(part))).rstrip(". ")
    if not s:
        return "_"
    if s.split(".", 1)[0].upper() in RESERVED:
        s = "_" + s
    return s


def listed(parent: str, part: str) -> str | None:
    """The entry of `parent` equal to `part` under the fold, spelled as the
    file system lists it; `None` when there is none, or no such folder."""
    try:
        entries = os.listdir(parent)
    except (FileNotFoundError, NotADirectoryError):
        return None
    # An entry spelled exactly so is the one meant: on a disk that minds
    # case, `Alice In Chains` and `Alice in Chains` can both be there, and
    # the first equal under the fold may be the other (lempi02w, 2026-12-13).
    if part in entries:
        return part
    want = fold(part)
    for e in entries:
        if fold(e) == want:
            return e
    return None


def place(root: str, parts: list[str]) -> list[str]:
    """`parts` cleaned, each adopting the spelling of a folder already there."""
    out, here = [], root
    for p in parts:
        c = clean(p)
        c = listed(here, c) or c
        out.append(c)
        here = os.path.join(here, c)
    return out


def read_back(path: str, root: str) -> str:
    """`path`, which lies under `root`, with every component below `root`
    spelled as listed on disk; `root` itself is kept as given, since a listing
    never shows a Windows short name such as `MANGOC~1`. Raises
    `FileNotFoundError` naming the first component not found, and
    `ValueError` for a path not under `root`."""
    r = os.path.normpath(root)
    p = os.path.normpath(path)
    if os.path.normcase(p) == os.path.normcase(r):
        return r
    if not os.path.normcase(p).startswith(os.path.normcase(r) + os.sep):
        raise ValueError(f"{path} is not under {root}")
    here = r
    for part in p[len(r) + 1:].split(os.sep):
        found = listed(here, part)
        if found is None:
            raise FileNotFoundError(f"{os.path.join(here, part)}: not listed in {here}")
        here = os.path.join(here, found)
    return here
