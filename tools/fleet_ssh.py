# SPDX-License-Identifier: AGPL-3.0-or-later
"""One set of `ssh` and `scp` options for every tool that reaches a node
`[SPEC-SEC-125]`.

Until 2026-12-10 about fifteen tools each spelled their own command line, and
the copies had drifted: some had `BatchMode`, some a keepalive, some neither.
Three (`push_file_tags`, `sync_preferences`, `resolve_mesh_conflict`) called a
bare `ssh host`, so a console job could sit on a password prompt nobody would
ever see, or on a host that had gone, for as long as TCP cared to wait.

What every command line now carries:

- **`BatchMode=yes`.** A tool never asks for a password. A host it cannot
  authenticate to fails at once, and says so.
- **A connect timeout.** 15 s unless the caller is answering a person who is
  waiting -- a flag click, a page's status -- and asks for less.
- **A keepalive, stated as the silence tolerated.** `silence` seconds with no
  answer from the far end and the connection is given up. 60 s by default.
  The bundle stream asks for 120: lempi02w's Wi-Fi, at -76 dBm, went quiet
  that long 67 minutes into a 1.8 GB copy on 2026-10-15, and the whole copy
  was lost with it.

What it leaves to the caller is how the process is run -- captured, streamed,
written to a file, with or without a timeout -- because those differ for
reasons, and each caller's reason is beside its call.

    import fleet_ssh
    subprocess.run(fleet_ssh.ssh(host, "uptime"), capture_output=True)
    subprocess.run(fleet_ssh.scp(local, f"{host}:/tmp/x"))
"""
from __future__ import annotations

CONNECT_TIMEOUT_S = 15
SILENCE_S = 60
ALIVE_INTERVAL_S = 10


def options(*, connect_timeout: int = CONNECT_TIMEOUT_S, silence: int = SILENCE_S) -> list[str]:
    """The `-o` options both `ssh` and `scp` take."""
    count = max(1, -(-silence // ALIVE_INTERVAL_S))     # rounded up: never less than asked
    return ["-o", "BatchMode=yes",
            "-o", f"ConnectTimeout={connect_timeout}",
            "-o", f"ServerAliveInterval={ALIVE_INTERVAL_S}",
            "-o", f"ServerAliveCountMax={count}"]


def ssh(host: str, *command: str, connect_timeout: int = CONNECT_TIMEOUT_S,
        silence: int = SILENCE_S, no_stdin: bool = False) -> list[str]:
    """The argv for `command` on `host`. The host is always the word before
    the command, so `argv[-2]` names it when one command string is given.

    `no_stdin` adds `-n`. Pass it, and `stdin=subprocess.DEVNULL`, whenever
    nothing is fed to the far end: run by Task Scheduler, ssh inherited a
    standard input that never ends, and Windows OpenSSH then sometimes never
    returned after the remote command had (star_distribute, 2026-10-15)."""
    return ["ssh", *(["-n"] if no_stdin else []),
            *options(connect_timeout=connect_timeout, silence=silence), host, *command]


def scp(*paths: str, connect_timeout: int = CONNECT_TIMEOUT_S, silence: int = SILENCE_S) -> list[str]:
    """The argv for a quiet `scp` of `paths`, the last being the destination."""
    return ["scp", "-q", *options(connect_timeout=connect_timeout, silence=silence), *paths]
