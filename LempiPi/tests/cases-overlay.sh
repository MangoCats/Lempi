# build/lib-overlay.sh, the one home of the overlay-root rule since 2026-12-10
# [IMPL-BOS-185], [GDE-DEP-060], [GDE-DEP-070]. Run against stubbed hosts:
# `stubs/ssh` runs the "remote" command here, against `stubs/findmnt`, which
# answers from FINDMNT_FSTYPE and FINDMNT_OPTIONS.
#
# The case that matters most is the one that went unhandled: a question that
# got no answer. Until that day four install scripts and deploy-appliance.sh's
# verify step took an empty FSTYPE for a plain root, wrote only the tmpfs
# layer, and reported success.
group overlay || return 0
printf '\noverlay\n'

LIB="$(dirname "$PI")/build/lib-overlay.sh"
BUILD="$(dirname "$PI")/build"

# Run root_layers in a subshell, since a refusal exits; print what it set.
layers() {
    ( . "$LIB"; OVERLAY_WHO=t; root_layers pi@node; echo "ROOTFS=[$ROOTFS] LOWER=[$LOWER]" ) 2>&1
}

setup
OUT=$(FINDMNT_FSTYPE=ext4 layers); RC=$?
assert_eq "$RC" "0" "a plain root is taken"
assert_in "$OUT" "ROOTFS=[ext4] LOWER=[]" "with no lower layer"
assert_in "$OUT" "plain ext4 root" "and said, by its type [GDE-DEP-060]"
teardown

setup
LOW="$VT_STATE/lower"
OUT=$(FINDMNT_FSTYPE=overlay FINDMNT_OPTIONS="rw,lowerdir=$LOW,upperdir=/media/root-rw/overlay" layers); RC=$?
assert_eq "$RC" "0" "an overlay root is taken"
assert_in "$OUT" "LOWER=[$LOW]" "its lower layer read from the mount, not assumed"
assert_in "$OUT" "OVERLAY root" "and said"
teardown

setup
OUT=$(FINDMNT_FSTYPE=overlay FINDMNT_OPTIONS="rw,upperdir=/x" layers); RC=$?
assert_eq "$RC" "1" "an overlay whose lower layer cannot be read is refused"
assert_in "$OUT" "could not be read" "saying why"
teardown

# **The fault of 2026-12-10.** The FSTYPE question fails -- the link dropped
# after the reachability check passed -- and the answer is empty.
setup
OUT=$(SSH_FAIL="FSTYPE" FINDMNT_FSTYPE=overlay layers); RC=$?
assert_eq "$RC" "1" "no answer to FSTYPE is refused, never taken for a plain root"
assert_in "$OUT" "could not ask pi@node what its root is" "saying it could not ask"
assert_not_in "$OUT" "has a plain" "and never announcing a plain root"
assert_not_in "$OUT" "ROOTFS=" "and nothing after it runs"
teardown

setup
OUT=$(FINDMNT_FSTYPE=zfs layers); RC=$?
assert_eq "$RC" "1" "a root this does not know how to persist to is refused"
assert_in "$OUT" "'zfs'" "naming what it found"
teardown

# durable_install: both layers, then the durable copy's own sum.
setup
LOW="$VT_STATE/lower"
mkdir -p "$LOW"
printf 'new build\n' > "$VT_STATE/staged"
SUM=$(md5sum "$VT_STATE/staged" | cut -d' ' -f1)
OUT=$( (. "$LIB"; OVERLAY_WHO=t; LOWER="$LOW"; durable_install pi@node "$VT_STATE/staged" /usr/local/bin/lempi 755 "$SUM") 2>&1 ); RC=$?
assert_eq "$RC" "0" "a durable install on an overlay succeeds"
assert_eq "$(md5sum "$LOW/usr/local/bin/lempi" 2>/dev/null | cut -d' ' -f1)" "$SUM" "the copy is in the lower layer"
assert_in "$OUT" "persisted to $LOW/usr/local/bin/lempi" "and said, with its sum"
assert_called "mount -o remount,rw $LOW" "after remounting the lower layer read-write"
assert_called "mount -o remount,ro $LOW" "and putting it back read-only"
OUT=$( (. "$LIB"; OVERLAY_WHO=t; LOWER="$LOW"; durable_install pi@node "$VT_STATE/staged" /usr/local/bin/lempi 755 0123456789abcdef) 2>&1 ); RC=$?
assert_eq "$RC" "1" "a durable copy that is not what was sent fails"
assert_in "$OUT" "RAM-only" "and says the change will not survive a reboot"
OUT=$( (. "$LIB"; OVERLAY_WHO=t; LOWER="$LOW"; durable_install pi@node "$VT_STATE/staged" /usr/local/bin/lempi 755 "") 2>&1 ); RC=$?
assert_eq "$RC" "1" "an empty sum is never a match"
OUT=$( (. "$LIB"; OVERLAY_WHO=t; LOWER="$LOW"; SSH_FAIL="install -D" durable_install pi@node "$VT_STATE/staged" /etc/x 644 "$SUM") 2>&1 ); RC=$?
assert_eq "$RC" "1" "a write that fails on the node fails"
assert_in "$OUT" "could not write $LOW/etc/x" "naming the path"
teardown

setup
printf 'x\n' > "$VT_STATE/staged"
OUT=$( (. "$LIB"; LOWER=""; durable_install pi@node "$VT_STATE/staged" "$VT_STATE/never" 755 abc) 2>&1 ); RC=$?
assert_eq "$RC" "0" "on a plain root there is no second layer to write"
assert_not_called "install -D" "and nothing is written"
teardown

setup
OUT=$( (. "$LIB"; LOWER="$VT_STATE/lower"; SSH_FAIL=md5sum durable_sum pi@node /usr/local/bin/lempi) 2>&1 )
assert_eq "$OUT" "" "durable_sum says nothing it could not read, for a caller to refuse"
teardown

# Every script that writes to an appliance's root goes through the helper; none
# asks findmnt itself. deploy-everywhere.sh's check runs on the node, where the
# helper is not, and keeps the same rule in its own lines.
setup
for f in install-player.sh install-config.sh install-fbui.sh install-import-bundle.sh deploy-appliance.sh setup-lib.sh; do
    if grep -q 'findmnt -no FSTYPE' "$BUILD/$f"; then
        bad "$f asks findmnt itself" "it must use root_layers"
    elif grep -q 'root_layers' "$BUILD/$f"; then
        ok "$f uses root_layers"
    else
        bad "$f uses root_layers" "no call found"
    fi
done
assert_in "$(cat "$BUILD/deploy-everywhere.sh")" '"") printf' "deploy-everywhere.sh counts an unanswered question as a mismatch"
teardown
