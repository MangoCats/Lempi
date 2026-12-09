#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Tests for tools/release_key.py [REQ-AND-420]: two shares join back to the
password, neither alone shows it or its length, and shares that are not a
pair are refused rather than joined into a wrong password."""
import os
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import release_key as rk  # noqa: E402

FAILED = []


def check(cond, msg):
    print(("ok   " if cond else "FAIL ") + msg)
    if not cond:
        FAILED.append(msg)


def main() -> int:
    pw = "correct horse battery staple ✓"
    a, b = rk.split(pw)
    check(rk.join(a, b) == pw, "two shares join back to the password, non-ASCII and all")
    check(pw.encode() not in a and pw.encode() not in b, "neither share holds the password")
    short, long_ = rk.split("x"), rk.split("y" * 100)
    check(len(a) == len(short[0]) == len(long_[1]) == rk.PAD, "every share is one length, whatever the password's")
    a2, b2 = rk.split(pw)
    check(a2 != a and b2 != b and rk.join(a2, b2) == pw, "splitting again gives new shares for the same password")
    try:
        rk.join(a, b2)
        check(False, "shares from two splits are refused")
    except rk.ShareError:
        check(True, "shares from two splits are refused")
    for bad, why in (("", "an empty"), ("z" * rk.PAD, "a too-long")):
        try:
            rk.split(bad)
            check(False, f"{why} password is refused")
        except rk.ShareError:
            check(True, f"{why} password is refused")

    # The files: a pair written together reads back; two from different
    # splits are named as not a pair, before any join is tried.
    tmp = tempfile.mkdtemp()
    saved = rk.SHARES
    rk.SHARES = (os.path.join(tmp, "a"), os.path.join(tmp, "b"))
    try:
        rk._write(rk.SHARES[0], "0001", a)
        rk._write(rk.SHARES[1], "0001", b)
        check(rk.recover() == pw, "a pair written to files is recovered")
        check(pw not in open(rk.SHARES[1], encoding="ascii").read(), "and the file is not the password in the clear")
        rk._write(rk.SHARES[1], "0002", b2)
        try:
            rk.recover()
            check(False, "files from two splits are named as not a pair")
        except rk.ShareError as e:
            check("not a pair" in str(e), "files from two splits are named as not a pair")
        os.remove(rk.SHARES[0])
        try:
            rk.recover()
            check(False, "a missing share says to split first")
        except rk.ShareError as e:
            check("split" in str(e), "a missing share says to split first")
    finally:
        rk.SHARES = saved

    print(f"\n{len(FAILED)} failure(s)")
    return 1 if FAILED else 0


if __name__ == "__main__":
    sys.exit(main())
