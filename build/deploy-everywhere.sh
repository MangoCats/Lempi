#!/bin/bash
# Rebuild and redeploy the player everywhere it runs or is built: this desktop,
# the lempi02w and bose appliances, and the teacherslounge and smartboardpc
# source hosts. Written after the targets were left to drift more than once --
# code committed and pushed, but only actually running on some of them,
# discovered later by Lempi's own staleness check firing rather than by
# anyone remembering to look [SPEC-SUI-227].
#
#     build/deploy-everywhere.sh                        # every target below
#     build/deploy-everywhere.sh -- pi@bose             # one named target
#     build/deploy-everywhere.sh -- pi@one pi@two ...   # several
#
# Two kinds of target, because there are two kinds of machine:
#
#   APPLIANCES are aarch64 and run a service. They are sent a cross-compiled
#   binary and restarted, and they are verified by asking the RUNNING player
#   what it is -- the only thing that can catch a service still serving an
#   older binary than the one now on disk `[SPEC-APS-140]`.
#
#   That check is necessary and was not sufficient. It is structurally blind
#   to the inverse case -- where the disk is RAM -- because it passes
#   precisely when the ephemeral copy is the one running. Five days of
#   deploys to bose were verified green this way and evaporated at the next
#   reboot `[IMPL-BOS-185]`. So an overlay-rooted appliance is now ALSO
#   checked for live-vs-durable agreement below `[GDE-DEP-070]`.
#
#   SOURCE HOSTS have their own architecture and toolchain and a git checkout,
#   and usually nothing running at all. They pull and rebuild, and are verified
#   by asking the BUILT BINARY what commit it is. Sending one a cross-compiled
#   aarch64 binary is not merely wrong, it is refused: install-player.sh checks.
#
# A source host pulls from the git remote rather than from this machine, so
# `update-source-host.sh` refuses if HEAD has not been pushed. It does not push
# on your behalf -- publishing is a decision, not a step in a deploy.
#
# bose was added after doing exactly what this script exists to prevent: it
# sat four commits behind while lempi02w was kept current, and nobody noticed
# until someone asked. It runs the SAME binary -- `[BOS-RUN-010]` verified
# that one aarch64 build serves both appliances, because the cross-build
# image is bookworm and the binary imports nothing above GLIBC_2.34, which
# both lempi02w (2.36) and bose (2.41) satisfy.
#
# Every leg runs regardless of whether the others succeeded -- a broken local
# build is not a reason to leave an appliance on stale code, or the reverse --
# and the exit status is the number that failed, the same accumulate-then-
# report shape build/verify-targets.sh already uses across its own targets.
#
# Each appliance leg runs the full build-and-deploy rather than building once
# and pushing the artefact twice. The second cross-compile is very nearly
# free -- docker's image is cached and cargo finds nothing to redo -- and in
# exchange every leg independently guarantees it shipped a binary built from
# the tree as it stands, instead of one leg trusting an artefact another leg
# was supposed to have produced.
set -uo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
# `pi@lp3-wifi` added 2026-09-18, and its absence is the exact fault this
# script exists to prevent `[SPEC-SUI-227]`. It is an appliance by every test
# that matters -- aarch64, an overlay root like bose, running `lempi.service`
# -- and it is the fleet's *follower*, so it is the one node where the echo
# correction path actually runs. It sat four commits behind while the two
# named here were kept current, and it was reachable the whole time under a
# name nobody had written down: `lempiplay3` answers ping but its ssh host key
# is under `lp3-wifi`, which only `tools/echo_skew.sh`'s usage line knew.
#
# It also runs `fbui.service` from a separate `/usr/local/bin/fbui` binary
# `[SPEC-FBUI-015]`. Until 2026-09-27 nothing here updated it, and it drifted:
# a 2026-09-21 build under a current player. `deploy-appliance.sh` now builds
# and installs it on any node that has the unit, and the final check below
# asks its durable copy too `[GDE-DEP-120]`.
APPLIANCES=$(. "$ROOT/build/lib-defaults.sh"; lempi_fleet)
# `host:path` -- a source host needs its checkout named, since unlike an
# appliance's `/usr/local/bin/lempi` there is no conventional location.
#
# `smartboardpc` is a source host here because of how it is *verified*, not
# because of what it runs: x86_64, its own toolchain, a checkout.
#
# **Corrected 2026-09-20: it does now run a player** -- pid 801098 serving
# :5720 from `./player/target/release/lempi`, started by hand rather than by
# systemd. That makes it the first target that is BOTH, which
# `[GDE-ECHO-075]` anticipated. *Since then it has a user `lempi.service`*
# (`SmartPC/lempi.service`), still running from the checkout, so it stays a
# source host: it is built there, not sent an aarch64 binary. Its leg restarts
# that service after the rebuild, and the check below confirms no player is
# left on the replaced file -- on 2026-09-27 one was, and this reported it
# current regardless.
#
# **`teacherslounge` had never had a checkout at the path named below**, and
# this leg had therefore never once run against it. Found 2026-09-21 by
# looking: the machine was still on the pre-rename repository, with its own
# data beside it, which is exactly why nothing had complained -- a source
# host that is never reached reports nothing at all.
#
# It has one now, and `~/lempi-data` carries a verified copy of that data
# (every table matching row-for-row, `integrity_check` ok). It builds, and
# `dircheck` loads the real catalogue there. It runs no player and has no
# unit, so the predecessor is still the working system on that machine until
# parity is confirmed; do not assume this leg proves anything about what is
# playing there.
#
# The list itself is the household's, so it lives in `fleet/targets.env` as
# `LEMPI_SOURCES` beside the appliances, read the same way `[SPEC-FCP-020]`.
SOURCES=$(. "$ROOT/build/lib-defaults.sh"; lempi_sources)

# Where a named host sends its work. A host named on the command line is
# looked up here, so `-- sw@teacherslounge` reaches the source-host leg with
# its configured path and needs no second argument to say so.
checkout_for() {
    for entry in $SOURCES; do
        case "$entry" in "$1":*) echo "${entry#*:}"; return 0 ;; esac
    done
    return 1
}

HOSTS="$APPLIANCES"
for entry in $SOURCES; do HOSTS="$HOSTS ${entry%%:*}"; done
if [ "${1:-}" = "--" ]; then
    shift
    # Everything after `--` is the host list, so naming one target means that
    # one alone rather than that one plus the defaults. A bare `--` with
    # nothing after it keeps them, rather than deploying to nowhere and
    # reporting success for having done so.
    if [ "$#" -gt 0 ]; then
        HOSTS="$*"
    fi
fi

fail=0

echo "== local =="
"$ROOT/build/deploy-local.sh" || fail=$((fail + 1))

for host in $HOSTS; do
    echo
    if checkout=$(checkout_for "$host"); then
        echo "== ${host#*@} ($host, source) =="
        "$ROOT/build/update-source-host.sh" "$host" "$checkout" || fail=$((fail + 1))
    else
        echo "== ${host#*@} ($host, appliance) =="
        "$ROOT/build/deploy-appliance.sh" "$host" || fail=$((fail + 1))
    fi
done

# A final, authoritative check against HEAD *right now* -- not each leg's own
# earlier-in-time verification. This is the only thing that can catch a
# commit landing between the legs above, or between this script starting
# and finishing; it CANNOT catch one landing after this script exits, which
# is exactly what happened the first time this script existed: it deployed
# `fe4f07d` correctly, and the very next commit (this file's own predecessor)
# moved HEAD again with nobody redeploying afterward. There is no script fix
# for that -- only a rule: run this LAST, after every commit in a change is
# already made, never before one more is still coming.
echo
echo "== verifying every target matches HEAD =="
head_sha=$(cd "$ROOT" && git rev-parse --short HEAD 2>/dev/null || echo "unknown")
. "$ROOT/build/lib-defaults.sh"
port=$(lempi_port)
local_build=$(curl -s --max-time 3 "http://localhost:$port/build" 2>/dev/null)

# Width of the widest label, so the report lines up however the hosts are
# named -- `pi@lempi02w` and `pi@bose` are not the same length.
width=5
for host in $HOSTS; do
    name=${host#*@}
    [ "${#name}" -gt "$width" ] && width=${#name}
done

check_matches() {
    label="$1"; json="$2"
    case "$json" in
        *"$head_sha"*) printf '  %-*s : matches HEAD (%s)
' "$width" "$label" "$head_sha"; return 0 ;;
        *) printf '  %-*s : does NOT match HEAD (%s) -- got: %s
'                "$width" "$label" "$head_sha" "${json:-no answer}" >&2; return 1 ;;
    esac
}
mismatch=0
check_matches "local" "$local_build" || mismatch=$((mismatch + 1))
for host in $HOSTS; do
    if checkout=$(checkout_for "$host"); then
        # The binary on disk, not a running player: a source host normally has
        # nothing running, and asking a process that happened to be up would
        # not prove the binary had been rebuilt in any case.
        answer=$(ssh -o ConnectTimeout=5 "$host"             "cd '$checkout' && ./player/target/release/lempi --version" 2>/dev/null | head -1)
        # And whether a player is still running the file the rebuild replaced:
        # the binary on disk being right says nothing about a process started
        # before it was rebuilt (smartboardpc, 2026-09-27).
        stale=$(ssh -o ConnectTimeout=5 "$host" "b='$checkout/player/target/release/lempi'
            for p in /proc/[0-9]*; do
                [ \"\$(readlink \$p/exe 2>/dev/null)\" = \"\$b (deleted)\" ] && printf '%s ' \"\${p#/proc/}\"
            done" 2>/dev/null)
        if [ -n "$stale" ]; then
            printf '  %-*s : a player is still running the REPLACED binary (pid %s)
'                "$width" "${host#*@}" "$stale" >&2
            mismatch=$((mismatch + 1))
        fi
    else
        answer=$(ssh -o ConnectTimeout=5 "$host" "curl -s --max-time 3 http://localhost:$port/build" 2>/dev/null)
        # And, on an overlay root, whether what is running is what will still
        # be there after a reboot. Cheap: two checksums, no second build.
        #
        # The rule of build/lib-overlay.sh's `root_layers`, run on the node, so
        # written here once more: the root's type is asked first, a plain root
        # is named, and anything else -- an unknown type, an overlay with no
        # lower directory, no answer at all -- is a mismatch, never "same".
        # Until 2026-12-10 this read only `lowerdir`, and an empty answer, from
        # a plain root or from an ssh that failed, both counted as "same".
        durable=$(ssh -o ConnectTimeout=5 "$host" '
            F=$(findmnt -no FSTYPE /)
            case "$F" in
                overlay) ;;
                ext2|ext3|ext4|f2fs|btrfs|xfs) echo same; exit 0 ;;
                *) echo "UNKNOWN root type \"$F\""; exit 0 ;;
            esac
            L=$(findmnt -no OPTIONS / | tr "," "\n" | sed -n "s/^lowerdir=//p")
            [ -n "$L" ] || { echo "UNKNOWN: an overlay root with no lower directory"; exit 0; }
            a=$(md5sum /usr/local/bin/lempi 2>/dev/null | cut -d" " -f1)
            b=$(sudo md5sum "$L/usr/local/bin/lempi" 2>/dev/null | cut -d" " -f1)
            [ "$a" = "$b" ] && echo same || echo "EPHEMERAL live=$a durable=${b:-absent}"' 2>/dev/null)
        case "$durable" in
            same) ;;
            "") printf '  %-*s : could not ask whether this deploy survives a reboot\n' \
                    "$width" "${host#*@}" >&2
                mismatch=$((mismatch + 1)) ;;
            *) printf '  %-*s : %s -- this deploy may NOT survive a reboot\n' \
                    "$width" "${host#*@}" "$durable" >&2
               mismatch=$((mismatch + 1)) ;;
        esac
        # The screen's program, where the node runs one `[GDE-DEP-120]`: its
        # durable copy, since that is what the next boot starts. A node
        # without the unit says so, and is not asked.
        fbui=$(ssh -o ConnectTimeout=5 "$host" '
            systemctl list-unit-files --no-legend fbui.service 2>/dev/null | grep -q . || { echo none; exit 0; }
            L=$(findmnt -no OPTIONS / | tr "," "\n" | sed -n "s/^lowerdir=//p")
            sudo "$L/usr/local/bin/fbui" --version 2>/dev/null | head -1' 2>/dev/null)
        case "$fbui" in
            none) ;;
            *"$head_sha"*)
                printf '  %-*s : fbui matches HEAD (%s)
' "$width" "${host#*@}" "$head_sha" ;;
            *)  printf '  %-*s : fbui does NOT match HEAD (%s) -- got: %s
'                    "$width" "${host#*@}" "$head_sha" "${fbui:-no answer}" >&2
                mismatch=$((mismatch + 1)) ;;
        esac
    fi
    check_matches "${host#*@}" "$answer" || mismatch=$((mismatch + 1))
done
fail=$((fail + mismatch))

echo
if [ "$fail" -eq 0 ]; then
    echo "deploy-everywhere: every target is current, matching HEAD ($head_sha)"
else
    echo "deploy-everywhere: $fail target(s) failed or do not match HEAD -- see above" >&2
    [ "$mismatch" -gt 0 ] && echo "(a commit landing mid-run is the usual cause -- re-run this script)" >&2
fi
exit "$fail"
