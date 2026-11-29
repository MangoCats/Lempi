#!/bin/bash
# Stop the locally-running Lempi, rebuild it, and relaunch it with the same
# invocation -- the single most frequently repeated step of this project's
# own development loop, previously three manual steps and a Windows-specific
# gotcha (a locked .exe, and a globally-set CC pointed at MinGW) rediscovered
# by hand each time [see build/README.md and HOWTO.md #2 for the underlying
# `env -u CC` story].
#
# Run from anywhere; the repository root is found from this script's own
# location, the same way build/verify-targets.sh already does.
#
#     build/deploy-local.sh                        # the split pair, default port
#     build/deploy-local.sh mylib.db --port 6000    # anything else, passed straight through
#     LEMPI_DEPLOY_BUILD=if-needed build/deploy-local.sh   # restart without building, if nothing to build
#
# **Why `if-needed` exists, when cargo already skips what is fresh.** build.rs
# watches `.git/index` and the branch ref `[REQ-VIS-200]`, so every commit --
# a docs-only one included -- re-runs it and recompiles the player crate. The
# stamp needs that; a restart after a documentation commit does not. With
# `if-needed`, the build is skipped only when the binary on disk can be shown
# to hold the sources the player compiles (see `stale_reason` below), and the
# script says which test decided. Anything it cannot show is a rebuild.
#
# set -u only, not -e: `taskkill` legitimately exits non-zero when nothing
# was running, which is success here, not a failure to propagate.
set -uo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN="$ROOT/player/target/release/lempi.exe"

die() { echo "deploy-local: $*" >&2; exit 1; }

# A default invocation when none is given; anything the caller does pass is
# used verbatim instead -- the same shape `build/install-player.sh` already
# uses for its own $HOST default.
if [ "$#" -eq 0 ]; then
    # The split pair [IMPL-DBSPLIT-025], in the same shape both appliances'
    # units use -- every option named [GDE-CLI-020].
    set -- --listener "$ROOT/data/listener.db" --library "$ROOT/data/library.db"
fi

# The port to verify against below. Whatever follows --port if the caller
# named one; otherwise NOT a guess -- the player prints the port it actually
# bound, and that line is read out of the log further down. A script that
# computes what it expects and then checks that is checking its own
# arithmetic `[GDE-DEP-070]`.
. "$ROOT/build/lib-defaults.sh"
PORT=""
prev=""
for arg in "$@"; do
    [ "$prev" = "--port" ] && PORT="$arg"
    prev="$arg"
done

BUILD_MODE=${LEMPI_DEPLOY_BUILD:-always}
case "$BUILD_MODE" in
    always|if-needed) ;;
    *) die "LEMPI_DEPLOY_BUILD is '$BUILD_MODE'; it takes always or if-needed" ;;
esac

# What the `lempi` binary compiles, as repository paths: the two crates'
# manifests, build script, lock file and sources, and every file their
# `include_str!`/`include_bytes!` reach outside `player/` -- read from the
# sources each time, not listed here, so a new one cannot be missed. Over-
# inclusive where it is cheap to be (a test-only include counts too).
player_inputs() {
    echo player/Cargo.toml; echo player/Cargo.lock; echo player/build.rs
    echo player/src; echo player/core/Cargo.toml; echo player/core/src
    (cd "$ROOT/player" && grep -rnoE 'include_(str|bytes)!\(\s*"\.\./[^"]*"' src core/src) |
    while IFS=: read -r file _ rest; do
        rel=$(echo "$rest" | sed -E 's/.*"([^"]*)"/\1/')
        dir=$(dirname "$ROOT/player/$file")
        p=$(realpath -m "$dir/$rel")
        echo "${p#"$ROOT"/}"
    done | grep -v '^player/' | sort -u
}

# Why the binary on disk is NOT the player's current sources; empty when it is.
#
# Two tests, and the reason says which ran, because they are not equal
# (GOV002):
# - **A clean stamp: by content.** The binary names the commit it was built
#   from with no edits, so `git diff <commit>` over the inputs is exact.
# - **A `+dirty` stamp: by time, the weaker test.** The dirty count is the
#   whole repository's (build.rs says why), so which edits were compiled in is
#   not recorded. Then the binary counts as current only if no input -- file
#   or directory, so a deletion shows too -- is newer than the binary itself,
#   which is cargo's own test.
# Neither sees the feature set: a hand-typed `cargo build --release` without
# `--features vipunen-support` would pass both. The startup log says which
# pages a player serves.
stale_reason() {
    STALE=""; CURRENT_BY=""
    [ -f "$BIN" ] || { STALE="there is no $BIN"; return; }
    local ver stamp commit changed newer
    ver=$("$BIN" --version 2>/dev/null) || { STALE="'lempi.exe --version' failed"; return; }
    stamp=$(echo "$ver" | sed -n 's/.*(\([^)]*\)).*/\1/p')
    commit=${stamp%+dirty}
    BIN_COMMIT=$commit
    case "$stamp" in
        "") STALE="no build stamp in '$ver'"; return ;;
        unknown*) STALE="the binary does not know its commit ($stamp)"; return ;;
    esac
    mapfile -t inputs < <(player_inputs)
    [ "${#inputs[@]}" -ge 6 ] || { STALE="could not list the player's inputs"; return; }
    if [ "$stamp" = "$commit" ]; then
        git -C "$ROOT" cat-file -e "$commit^{commit}" 2>/dev/null ||
            { STALE="its commit $commit is not in this repository"; return; }
        changed=$( (cd "$ROOT" && git -c core.autocrlf=true diff --name-only "$commit" -- "${inputs[@]}";
                    git ls-files --others --exclude-standard -- "${inputs[@]}") | sort -u)
        [ -z "$changed" ] ||
            { STALE="by content, against its commit $commit: $(echo "$changed" | wc -l) changed, first $(echo "$changed" | head -1)"; return; }
        CURRENT_BY="by content: the binary is $stamp, and nothing the player compiles differs from $commit"
    else
        newer=$(cd "$ROOT" && find "${inputs[@]}" -newer "$BIN" 2>/dev/null)
        [ -z "$newer" ] ||
            { STALE="by time (the binary is $stamp, so content cannot be compared): $(echo "$newer" | wc -l) newer than it, first $(echo "$newer" | head -1)"; return; }
        CURRENT_BY="by time only: the binary is $stamp, so its edits are unrecorded; no input is newer than it"
    fi
}

NEED_BUILD=1
if [ "$BUILD_MODE" = if-needed ]; then
    stale_reason
    if [ -z "$STALE" ]; then
        NEED_BUILD=0
        echo "deploy-local: NOT rebuilding, the binary is current -- $CURRENT_BY"
    else
        echo "deploy-local: a rebuild is needed -- $STALE"
    fi
fi

echo "deploy-local: stopping any running lempi.exe ..."
taskkill //IM lempi.exe //F >/dev/null 2>&1 || true
# Windows needs a moment to actually release the file handle after taskkill
# returns -- rebuilding immediately hits "Access is denied" removing the old
# .exe often enough to be worth one short, bounded retry below rather than a
# fixed sleep guessed once and never revisited.
sleep 1

if [ "$NEED_BUILD" = 1 ]; then
    echo "deploy-local: building (env -u CC, --features vipunen-support) ..."
    built=0
    for _ in 1 2 3; do
        if ( cd "$ROOT/player" && env -u CC cargo build --release --features vipunen-support ); then
            built=1
            break
        fi
        echo "deploy-local: build failed (binary likely still locked) -- retrying ..." >&2
        sleep 2
    done
    [ "$built" = 1 ] || die "build did not succeed after retries"
fi
[ -f "$BIN" ] || die "build succeeded but $BIN is missing"

LOG="$ROOT/player/target/release/lempi-local.log"
echo "deploy-local: launching -- log at $LOG"
( cd "$ROOT" && nohup "$BIN" "$@" >"$LOG" 2>&1 & )

# Polled, not a fixed wait -- the same reasoning `install-player.sh` already
# gives for not guessing a sleep duration against a program director whose
# own startup time scales with library size.
DEADLINE=${LEMPI_DEPLOY_WAIT:-30}
got=""
for _ in $(seq 1 "$DEADLINE"); do
    # **Ask the process, do not compute it** `[GDE-DEP-070]`. The player
    # prints the port it actually bound; a script that recomputes the same
    # default and polls that is checking its own arithmetic, and would call
    # a healthy player dead the moment LEMPI_PORT or a stored setting moved
    # it `[GDE-CLI-090]`.
    if [ -z "$PORT" ] && [ -f "$LOG" ]; then
        PORT=$(sed -n 's#.*web UI on http://localhost:\([0-9][0-9]*\)/.*#\1#p' "$LOG" | head -1)
    fi
    if [ -n "$PORT" ]; then
        got=$(curl -s --max-time 2 "http://localhost:$PORT/build" 2>/dev/null)
        [ -n "$got" ] && break
    fi
    sleep 1
done
[ -n "$PORT" ] || die "the player never said which port it bound -- see $LOG"
[ -n "$got" ] || die "new process did not answer on port $PORT within ${DEADLINE}s -- see $LOG"

head_sha=$(cd "$ROOT" && git rev-parse --short HEAD 2>/dev/null || echo "unknown")
echo "deploy-local: running -- $got"
case "$got" in
    *"$head_sha"*) echo "deploy-local: matches HEAD ($head_sha)" ;;
    *)
        # Not rebuilt, so an older commit is expected -- but only the one the
        # binary on disk named, which is what was checked above.
        if [ "$NEED_BUILD" = 0 ] && case "$got" in *"$BIN_COMMIT"*) true ;; *) false ;; esac; then
            echo "deploy-local: not HEAD ($head_sha) but $BIN_COMMIT, as intended -- nothing the player compiles changed since"
        else
            echo "deploy-local: WARNING -- reported build does not mention HEAD ($head_sha); check for uncommitted changes" >&2
        fi ;;
esac
