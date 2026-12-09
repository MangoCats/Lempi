#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""The release key's password, kept as two shares in `secrets/` [REQ-AND-420].

Neither share is the password. `release-key.a` is random bytes;
`release-key.b` is the password, padded to a fixed length, XOR-ed with them.
Either one alone is noise, and says nothing of the password's length. This
script joins them, checks the result against the keystore, and hands it to
the release build through the environment -- never on a command line, never
on the screen.

**What this is not.** Both shares sit in `secrets/` and this script is in the
repository, so anyone who can read that folder can join them. It keeps the
password out of a search, out of a file pasted or sent on its own, and off a
screen; it is not protection from someone with this machine. `secrets/` is
ignored by git, and neither share is ever committed.

From PowerShell, in the repository. The password is typed into PowerShell's
own Read-Host, since a hidden prompt read by a program from the console
hangs on the maintainer's machine (`--from-env`); `split` without it prompts
for itself, where that works:

    $a = Read-Host "Keystore password" -AsSecureString
    $b = Read-Host "Same again" -AsSecureString
    $env:LEMPI_KS = [System.Net.NetworkCredential]::new('', $a).Password
    if ($env:LEMPI_KS -ne [System.Net.NetworkCredential]::new('', $b).Password) { "They differ" }
    else { python tools/release_key.py split --from-env }
    Remove-Item Env:LEMPI_KS; Remove-Variable a, b

    python tools/release_key.py split            # where a hidden prompt works
    python tools/release_key.py check            # join and check, nothing else
    python tools/release_key.py build <commit>   # join, check, build the release APK

The check and the build run in the `lempi-adb` container (android/README.md),
whose `keytool` prompts work and which holds the repository at /w.
"""
from __future__ import annotations

import argparse
import base64
import getpass
import os
import secrets
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
SECRETS = os.path.join(ROOT, "secrets")
SHARES = (os.path.join(SECRETS, "release-key.a"), os.path.join(SECRETS, "release-key.b"))
KEYSTORE = "/w/secrets/lempi-release.jks"   # as the container sees it
CONTAINER = "lempi-adb"
HEADER = "lempi release-key share v1"
PAD = 128   # every share is this long, whatever the password's length


class ShareError(Exception):
    pass


def split(password: str) -> tuple[bytes, bytes]:
    """Two shares, each PAD bytes: random, and the padded password XOR it."""
    raw = password.encode("utf-8")
    if not raw:
        raise ShareError("the password is empty")
    if len(raw) > PAD - 2:
        raise ShareError(f"the password is longer than {PAD - 2} bytes")
    padded = len(raw).to_bytes(2, "big") + raw + secrets.token_bytes(PAD - 2 - len(raw))
    a = secrets.token_bytes(PAD)
    return a, bytes(x ^ y for x, y in zip(padded, a))


def join(a: bytes, b: bytes) -> str:
    """The password, from its two shares; ShareError if they are not a pair."""
    if len(a) != PAD or len(b) != PAD:
        raise ShareError("the shares are not this script's format")
    p = bytes(x ^ y for x, y in zip(a, b))
    n = int.from_bytes(p[:2], "big")
    if not 0 < n <= PAD - 2:
        raise ShareError("the two shares are not a pair")
    try:
        return p[2:2 + n].decode("utf-8")
    except UnicodeDecodeError:
        raise ShareError("the two shares are not a pair") from None


def _write(path: str, pair: str, share: bytes) -> None:
    with open(path, "w", encoding="ascii", newline="\n") as fh:
        fh.write(f"{HEADER}\npair {pair}\n{base64.b64encode(share).decode('ascii')}\n")
    try:
        os.chmod(path, 0o600)
    except OSError:
        pass   # Windows keeps its own permissions; the folder is the user's


def _read(path: str) -> tuple[str, bytes]:
    if not os.path.isfile(path):
        raise ShareError(f"no share at {path}: run `split` first")
    lines = open(path, encoding="ascii").read().split("\n")
    if len(lines) < 3 or lines[0] != HEADER or not lines[1].startswith("pair "):
        raise ShareError(f"{path} is not a share this script wrote")
    return lines[1][5:], base64.b64decode(lines[2])


def recover() -> str:
    (pa, a), (pb, b) = _read(SHARES[0]), _read(SHARES[1])
    if pa != pb:
        raise ShareError("the two shares were written at different times, so they are not a pair: run `split` again")
    return join(a, b)


def _container_up() -> None:
    """Loudly, not a plausible skip: nothing can be checked without it [GDE-DEP-060]."""
    r = subprocess.run(["docker", "inspect", "-f", "{{.State.Running}}", CONTAINER],
                       capture_output=True, text=True)
    if r.returncode != 0 or r.stdout.strip() != "true":
        raise ShareError(f"the {CONTAINER} container is not running, so the keystore cannot be checked "
                         f"(docker said: {(r.stderr or r.stdout).strip() or 'nothing'}); start it as android/README.md says")


def opens_keystore(password: str) -> bool:
    """Whether this password opens the release keystore: the thing itself,
    not a proxy for it. The password goes by environment, `-e LEMPI_KS`.

    Only keytool's own "password was incorrect" is a no. Any other failure
    -- no keystore, no keytool -- is raised as itself, so it is never
    reported as a wrong password (keytool's words, measured 2026-12-09)."""
    _container_up()
    r = subprocess.run(["docker", "exec", "-e", "LEMPI_KS", CONTAINER, "keytool", "-list",
                        "-keystore", KEYSTORE, "-storetype", "PKCS12", "-alias", "lempi",
                        "-storepass:env", "LEMPI_KS"],
                       env=dict(os.environ, LEMPI_KS=password), capture_output=True, text=True)
    if r.returncode == 0:
        return True
    said = (r.stdout + r.stderr).strip()
    if "password was incorrect" in said:
        return False
    raise ShareError(f"the keystore could not be checked: {said[-300:] or f'exit {r.returncode}'}")


def cmd_split(force: bool, from_env: bool) -> int:
    if any(os.path.exists(p) for p in SHARES) and not force:
        print("release_key: shares exist already; --force to replace them", file=sys.stderr)
        return 1
    if from_env:
        # PowerShell's Read-Host typed it, twice, and set LEMPI_KS: on the
        # maintainer's machine a program reading a hidden prompt straight
        # from the console waits for ever -- keytool's and Python's getpass
        # alike, in VS Code's terminal and a standalone window (2026-12-09).
        first = os.environ.get("LEMPI_KS", "")
        if not first:
            print("release_key: --from-env, but LEMPI_KS is not set", file=sys.stderr)
            return 1
    else:
        first = getpass.getpass("Keystore password: ")
        if first != getpass.getpass("Same again: "):
            print("release_key: they differ; nothing written", file=sys.stderr)
            return 1
    print("release_key: checking it against the keystore…")
    if not opens_keystore(first):
        print("release_key: that password does not open secrets/lempi-release.jks; nothing written", file=sys.stderr)
        return 1
    a, b = split(first)
    pair = secrets.token_hex(4)
    _write(SHARES[0], pair, a)
    _write(SHARES[1], pair, b)
    # Read back what landed, not what was meant to [CLAUDE.md §6].
    if recover() != first:
        print("release_key: the shares written do not join back to it; delete them and split again", file=sys.stderr)
        return 1
    print(f"release_key: wrote {SHARES[0]} and {SHARES[1]} (pair {pair}); they join back, and open the keystore.")
    return 0


def cmd_check() -> int:
    pw = recover()
    if not opens_keystore(pw):
        print("release_key: the shares join, but not to the keystore's password", file=sys.stderr)
        return 1
    print("release_key: the shares join to the keystore's password.")
    return 0


def cmd_build(commit: str) -> int:
    pw = recover()
    if not opens_keystore(pw):
        print("release_key: the shares join, but not to the keystore's password; nothing built", file=sys.stderr)
        return 1
    print(f"release_key: the password opens the keystore; building {commit} as a release…", flush=True)
    r = subprocess.run(["docker", "exec", "-e", "LEMPI_KS", CONTAINER, "sh", "/w/android/build.sh", commit, "release"],
                       env=dict(os.environ, LEMPI_KS=pw))
    print(f"release_key: build.sh exited {r.returncode}", file=sys.stderr if r.returncode else sys.stdout)
    return r.returncode


def main() -> int:
    ap = argparse.ArgumentParser(description="The release key's password, as two shares in secrets/.")
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("split", help="type the password; write the two shares")
    s.add_argument("--force", action="store_true", help="replace shares that exist")
    s.add_argument("--from-env", action="store_true",
                   help="take the password from LEMPI_KS (set with PowerShell's Read-Host) instead of a prompt")
    sub.add_parser("check", help="join the shares and check them against the keystore")
    b = sub.add_parser("build", help="join, check, and run android/build.sh <commit> release")
    b.add_argument("commit")
    args = ap.parse_args()
    try:
        if args.cmd == "split":
            return cmd_split(args.force, args.from_env)
        if args.cmd == "check":
            return cmd_check()
        return cmd_build(args.commit)
    except ShareError as e:
        print(f"release_key: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
