# SPDX-License-Identifier: MIT
#
# Sourced, not run. `. "$(dirname "$0")/lib-overlay.sh"`.
#
# How a script writes to an appliance's root and knows the write will outlive
# a reboot: CLAUDE.md section 4, `[GDE-DEP-060]`, `[GDE-DEP-070]`. On an
# overlay root an ordinary write lands in a tmpfs upper layer, passes every
# check that asks the running process, and is gone at the next boot. Five
# days of player deploys went that way `[IMPL-BOS-185]`.
#
# **One home for the rule, since 2026-12-10.** It had been written out nine
# times, and the copies drifted. Four install scripts and deploy-appliance.sh's
# verify step tested `[ "$(ssh ... findmnt -no FSTYPE /)" = overlay ]`. When
# that ssh failed, the answer was empty, the test was false, and each script
# went on as if the root were plain: it wrote only the live layer, said
# "plain root" (or said nothing), and reported success. That is
# `[IMPL-BOS-185]` again, with every log line saying it worked.
# deploy-appliance.sh's own comment said install-player.sh refused that case.
# It did not.
#
# The rule here: an answer that is not a root this knows is a refusal, never a
# plain root. `LempiPi/tests/cases-overlay.sh` drives every branch against
# stubbed hosts, an empty answer among them.
#
# The caller may set OVERLAY_WHO to the name its own lines start with.

# overlay_say MESSAGE -- one line, under the caller's name.
overlay_say() { printf '%s: %s\n' "${OVERLAY_WHO:-overlay}" "$*"; }

# overlay_refuse MESSAGE -- said, then the caller stops. Used only where
# nothing has been written yet, so there is nothing to clean up.
overlay_refuse() { printf '%s: %s\n' "${OVERLAY_WHO:-overlay}" "$*" >&2; exit 1; }

overlay_ssh() { ssh -o ConnectTimeout=10 -o BatchMode=yes "$@"; }

# root_layers HOST -- ask HOST what its root is, say what was found, and set:
#   ROOTFS  the root's filesystem type, as findmnt answers it
#   LOWER   the overlay's lower directory, where a durable write goes;
#           "" on a plain root, where an ordinary write is durable
# Stops the caller when there is no answer, an unknown answer, or an overlay
# whose lower directory cannot be read. Writing on a guess is never safe.
root_layers() {
    ROOTFS=$(overlay_ssh "$1" "findmnt -no FSTYPE /" 2>/dev/null) || ROOTFS=""
    LOWER=""
    case "$ROOTFS" in
        overlay)
            LOWER=$(overlay_ssh "$1" "findmnt -no OPTIONS / | tr ',' '\n' | sed -n 's/^lowerdir=//p'" 2>/dev/null) || LOWER=""
            [ -n "$LOWER" ] \
                || overlay_refuse "$1 has an overlay root but its lower directory could not be read -- refusing to go on blind"
            overlay_say "$1 has an OVERLAY root: the durable copy is under $LOWER"
            ;;
        ext2|ext3|ext4|f2fs|btrfs|xfs)
            overlay_say "$1 has a plain $ROOTFS root: an ordinary write is durable"
            ;;
        "")
            overlay_refuse "could not ask $1 what its root is (no answer from findmnt) -- refusing to take it for a plain root [IMPL-BOS-185]"
            ;;
        *)
            overlay_refuse "$1's root is '$ROOTFS', which this does not know how to persist to -- refusing"
            ;;
    esac
}

# durable_sum HOST PATH -- the MD5 of the copy of PATH that survives a reboot:
# $LOWER$PATH on an overlay, PATH itself on a plain root. Empty if it cannot
# be read, which a caller must treat as a failure, never as a match.
durable_sum() {
    overlay_ssh "$1" "sudo md5sum '$LOWER$2' 2>/dev/null | cut -d' ' -f1" 2>/dev/null
}

# durable_install HOST STAGED DEST MODE SUM [CAPS]
# On an overlay root, write the file already staged at STAGED on HOST to
# $LOWER$DEST (remounting the lower layer read-write, and putting it back
# read-only after, as far as it will go), then check that the durable copy's
# MD5 is SUM. CAPS, if given, is set on it with setcap. Does nothing on a plain
# root, where the caller's own live write is the durable one. Returns non-zero,
# saying why, without exiting, so a caller can clean up after it.
durable_install() {
    [ -n "$LOWER" ] || return 0
    [ -n "$5" ] || { overlay_say "no checksum to verify $LOWER$3 against -- not written" >&2; return 1; }
    _cap=""
    [ -n "${6:-}" ] && _cap="&& sudo /usr/sbin/setcap '$6' '$LOWER$3'"
    overlay_ssh "$1" "sudo mount -o remount,rw '$LOWER' && sudo install -D -m $4 '$2' '$LOWER$3' $_cap && sudo sync" \
        || { overlay_say "could not write $LOWER$3 -- this change is RAM-only" >&2; return 1; }
    _got=$(durable_sum "$1" "$3")
    [ "$_got" = "$5" ] \
        || { overlay_say "the durable copy is ${_got:-unreadable}, expected $5 -- this change is RAM-only" >&2; return 1; }
    overlay_say "persisted to $LOWER$3 ($_got)"
    if overlay_ssh "$1" "sudo mount -o remount,ro '$LOWER'" 2>/dev/null; then
        overlay_say "$LOWER returned to read-only"
    else
        overlay_say "WARNING -- $LOWER left read-write; it returns to read-only at the next boot" >&2
    fi
}
