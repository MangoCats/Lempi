#!/bin/sh
# Build the Android app, inside the `lempi-adb` container [REQ-AND-400]:
#
#     docker exec lempi-adb sh /w/android/build.sh <commit>
#     docker exec -e LEMPI_KS lempi-adb sh /w/android/build.sh <commit> release
#
# `debug` (the default) is what every phone so far runs, signed by the
# container's debug key. `release` is signed by the release key in
# secrets/lempi-release.jks [REQ-AND-420], and installs without developer
# mode. The two keys are two publishers to Android: neither build installs
# over the other, and changing an installed app from one to the other means
# an uninstall, which deletes its databases. `-e LEMPI_KS` with no value
# passes the password from the caller's environment, so it is never on a
# command line.
#
# The versionCode is the commit's count, so each release installs over the
# one before it; a release that is not above the installed one is refused.
#
# One cargo build, three uses [REQ-AND-410]:
#   1. the library, built unstripped for arm64 at API 30;
#   2. the Kotlin interface, generated from that library by the workspace's
#      uniffi-bindgen -- it reads the interface out of the library's symbols,
#      which is why this build is not stripped (a stripped one reported "No
#      UniFFI metadata found", 2026-09-26);
#   3. a stripped copy of the library into jniLibs, for the APK.
# The generated Kotlin lives under app/build/, never in the source tree, so it
# is always the interface of the library it ships with.
set -eu
COMMIT="${1:?usage: build.sh <commit> [debug|release]}"
MODE="${2:-debug}"
W=/w
case "$MODE" in
    debug) TASK=assembleDebug; APK=app/build/outputs/apk/debug/app-debug.apk ;;
    release)
        TASK=assembleRelease; APK=app/build/outputs/apk/release/app-release.apk
        # Checked before the long cargo build rather than left to Gradle's
        # signing check at the very end [GDE-DEP-060].
        KS="${LEMPI_KEYSTORE:-$W/secrets/lempi-release.jks}"
        [ -n "${LEMPI_KS:-}" ] || { echo "build.sh: release needs LEMPI_KS (docker exec -e LEMPI_KS ...)"; exit 1; }
        [ -f "$KS" ] || { echo "build.sh: no release keystore at $KS"; exit 1; }
        export LEMPI_KEYSTORE="$KS"
        echo "build.sh: release, signed with $KS"
        ;;
    *) echo "build.sh: mode is debug or release, not '$MODE'"; exit 1 ;;
esac
# The repository is a Windows folder mounted in, owned by someone else as
# far as the container's git can tell; asking it about this one is safe.
VERSION_CODE=$(git -c safe.directory=$W -C $W rev-list --count "$COMMIT") \
    || { echo "build.sh: cannot count the commits of $COMMIT"; exit 1; }
echo "build.sh: versionCode $VERSION_CODE, versionName 0.1+$COMMIT"
LIB=$W/player/target/android-app/aarch64-linux-android/release/liblempi_android.so
GEN=$W/android/app/build/generated/uniffi
STRIP="${ANDROID_NDK_HOME:?}/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip"

cd $W/player
CARGO_PROFILE_RELEASE_STRIP=none cargo ndk -t arm64-v8a -P 30 \
    build --release -p lempi-android --target-dir $W/player/target/android-app

rm -rf "$GEN"
cargo run -q -p uniffi-bindgen -- generate --library "$LIB" --language kotlin \
    --no-format --out-dir "$GEN"
test -f "$GEN/io/github/mangocats/lempi/ffi/lempi_android.kt" \
    || { echo "build.sh: no Kotlin was generated"; exit 1; }

mkdir -p $W/android/app/src/main/jniLibs/arm64-v8a
"$STRIP" --strip-all -o $W/android/app/src/main/jniLibs/arm64-v8a/liblempi_android.so "$LIB"

cd $W/android
rm -f "$APK" # so the listing below is this build's APK or no APK at all
./gradlew --no-daemon "$TASK" -PlempiCommit="$COMMIT" -PlempiVersionCode="$VERSION_CODE"
echo "build.sh: $(ls -l "$APK")"
