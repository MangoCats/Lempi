#!/bin/bash
# SPDX-License-Identifier: MIT
#
# Put ONE file on an appliance so that it is still there after a reboot.
#
#     build/install-config.sh HOST LOCAL REMOTE [MODE] [--daemon-reload]
#
#     build/install-config.sh pi@bose BosePi/lempi-bose.service \
#         /etc/systemd/system/lempi.service 644 --daemon-reload
#
# This exists because `scp` and `install` do NOT do that on an overlay-rooted
# appliance, and say nothing about it `[IMPL-BOS-185]`. On `bose`, `/` is an
# overlay whose upper layer is tmpfs: an ordinary write succeeds, is readable,
# survives a service restart, passes every check anyone thought to run -- and
# is gone at the next power cycle. Five days of player deploys went that way,
# and so did the unit file that knew the database had been split, which is the
# one that actually stopped the music.
#
# So the rule `[GDE-DEP-070]`: write BOTH layers, and verify the DURABLE one.
# The live copy is what runs now; the copy on the lower filesystem is what runs
# after a reboot, and only the second is evidence of anything.
#
# `[GDE-DEP-060]`: it says which kind of target it thinks it has before acting.
# A script that silently assumes produces a log indistinguishable from one that
# assumed correctly.
#
# Non-overlay hosts (lempi02w, and any ordinary machine) take the plain path and
# are told so -- the detection is on the target's actual mount, never on its
# name, which is the mistake this whole family of scripts is recovering from.
set -uo pipefail

HOST="${1:-}"
LOCAL="${2:-}"
REMOTE="${3:-}"
MODE="${4:-644}"
RELOAD=""
for a in "$@"; do [ "$a" = "--daemon-reload" ] && RELOAD=1; done
case "$MODE" in --daemon-reload) MODE=644 ;; esac

die() { echo "install-config: $*" >&2; exit 1; }
. "$(dirname "$0")/lib-overlay.sh"
OVERLAY_WHO=install-config

[ -n "$HOST" ] && [ -n "$LOCAL" ] && [ -n "$REMOTE" ] \
    || die "usage: install-config.sh HOST LOCAL REMOTE [MODE] [--daemon-reload]"
[ -f "$LOCAL" ] || die "no such local file: $LOCAL"
case "$REMOTE" in /*) ;; *) die "REMOTE must be absolute, got: $REMOTE" ;; esac

ssh -o ConnectTimeout=10 "$HOST" true 2>/dev/null || die "$HOST is not reachable"

# What kind of target is this? Announced, not assumed, and an unanswered
# question is a refusal, never a plain root (lib-overlay.sh).
root_layers "$HOST"

LOCAL_SUM=$(md5sum "$LOCAL" | cut -d' ' -f1)
STAGE=/tmp/install-config.$$
scp -q "$LOCAL" "$HOST:$STAGE" || die "upload failed"
ssh "$HOST" "md5sum $STAGE | grep -q $LOCAL_SUM" \
    || { ssh "$HOST" "rm -f $STAGE"; die "uploaded file does not match; nothing written"; }

# The live copy: what is running now.
ssh "$HOST" "sudo install -D -m $MODE $STAGE $REMOTE" \
    || { ssh "$HOST" "rm -f $STAGE"; die "could not write $REMOTE"; }
echo "install-config: wrote $REMOTE (live)"

# The durable copy: what runs after a reboot. Skipped entirely off an overlay.
# Putting the lower layer back read-only is best effort: an overlay holds its
# own lower layer, so it can return EBUSY -- observed on bose after an apt run
# in the chroot -- and lib-overlay.sh says which happened.
durable_install "$HOST" "$STAGE" "$REMOTE" "$MODE" "$LOCAL_SUM" \
    || { ssh "$HOST" "rm -f $STAGE"; die "$REMOTE is written live only"; }

ssh "$HOST" "rm -f $STAGE"

if [ -n "$RELOAD" ]; then
    ssh "$HOST" "sudo systemctl daemon-reload" || die "daemon-reload failed"
    echo "install-config: systemd reloaded"
fi
