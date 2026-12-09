# The Android app

The Android app `[REQ-AND-400]`: the player in a foreground service, the
lempi skin in a WebView, and a notification that shows what is playing and
carries Pause, Skip and Stop. It is Kotlin, with no AndroidX, and reaches the
player through a **generated interface** `[REQ-AND-410]`: `start`, `command`,
`set_volume`, `state` and `stop` are UniFFI exports in
[`player/android`](../player/android/src/lib.rs), and `init`, which hands over
the Android context, is the one hand-written JNI entry. The device spike
`[GDE-APP-020]` that came before it passed on 2026-09-26 (LOG013); its
measuring scripts are in `spike/`.

Everything runs in the `app` stage of
[`build/Dockerfile.android`](../build/Dockerfile.android), so nothing Android
is installed on the build host.

## Build

```
docker build --target app -t lempi-android-app -f build/Dockerfile.android .
docker run -d --name lempi-adb -v "<repo>":/w -v "<music>":/music:ro -v "<work>":/s \
    -v lempi-adb:/root/.android -v lempi-gradle:/root/.gradle \
    lempi-android-app sh -c 'adb start-server; sleep infinity'

# the library, its Kotlin interface, and the APK -- android/build.sh
docker exec lempi-adb sh /w/android/build.sh <sha>
```

`build.sh` makes one unstripped cargo build, generates the Kotlin from it with
the workspace's `uniffi-bindgen` into the app's build output, strips a
copy into `jniLibs`, and runs Gradle. The generated Kotlin is never committed:
it is always the interface of the library it ships with. UniFFI reads that
interface out of the library's symbols, so it cannot be generated from the
stripped copy. The image's Rust is 1.90, and `Cargo.lock` holds
`cargo-platform` at 0.3.2, since 0.3.3, which `uniffi` 0.32.2 would take,
needs 1.91.

### A release build: installs without developer mode

`build.sh <sha> release` signs with the release key, `secrets/lempi-release.jks`
(ignored by git), so the APK installs from a browser or file manager once
that app is allowed to **Install unknown apps** `[REQ-AND-420]`. The
password comes from the builder's environment and is passed through by name,
never on a command line. From PowerShell:

```
$s = Read-Host "Keystore password" -AsSecureString
$env:LEMPI_KS = [System.Net.NetworkCredential]::new('', $s).Password
docker exec -e LEMPI_KS lempi-adb sh /w/android/build.sh <sha> release
Remove-Item Env:LEMPI_KS
```

Or keep the password as two shares in `secrets/` (`release-key.a`, random,
and `release-key.b`, the password XOR-ed with it; neither alone shows it or
its length) and let [`tools/release_key.py`](../tools/release_key.py) join
them, check them against the keystore, and build. Once, from PowerShell's
`Read-Host` (a program's own hidden prompt hangs on this machine, as
keytool's did), then each release:

```
$a = Read-Host "Keystore password" -AsSecureString
$env:LEMPI_KS = [System.Net.NetworkCredential]::new('', $a).Password
python tools/release_key.py split --from-env
Remove-Item Env:LEMPI_KS; Remove-Variable a

python tools/release_key.py build <sha>
```

That keeps it out of a search and off the screen; anyone who can read
`secrets/` can still join the shares.

The APK is `app-release.apk`, under the app's Gradle release outputs. Its versionCode
is the commit's count, so each release installs over the last.

**A debug install and a release install are two publishers to Android.**
Neither installs over the other. Moving a phone from one to the other means
an uninstall, which deletes the app's databases, so take its pair off first.
The key was made 2026-12-09 with the `keytool` bundled with Stirling-PDF,
whose prompts never appear: give it `-storepass:env LEMPI_KS` instead.

Run it as **one long-lived container**, not one `docker run` per command.
Every command then shares one adb server and one connection to the phone.

## The phone

Wireless debugging, paired once. The key lives in the `lempi-adb` volume.
Two things measured on the moto g power (2021), Android 11, 2026-09-26:

- **Its connect port changes** whenever wireless debugging restarts. Read it
  from the phone's Wireless debugging screen; the pairing dialog's port is a
  different one, used only for pairing.
- **A long transfer switches wireless debugging off.** A 10 MB install
  succeeded once and failed once; a 350 MB copy of music never finished.
  `adb tcpip 5555` made it worse. For bulk copies, a USB cable is the
  reliable route.

**A charge-only cable looks like a working one.** On 2026-09-26 the first
cable charged the phone, but Windows listed no USB device at all, so adb
never had anything to see. If `Get-PnpDevice` shows no "moto g power
(2021)", change the cable before anything else.

**Over USB, adb runs on Windows**: Docker Desktop cannot see USB devices.
Google's platform-tools 37.0.1 for Windows is in `C:\Users\Mango Cat\Tools\`,
checked against the SHA-1 in `repository2-3.xml`, and nothing is on `PATH`. It
uses the key the phone already trusts, copied from the `lempi-adb` volume into
`%USERPROFILE%\.android`, so the two adbs are one identity to the phone. Once
connected by cable, `adb tcpip 5555` gives a fixed network port until the phone
reboots. Windows adb also finds the wireless-debugging port by itself (mDNS),
which Docker's network hides.

The scripts in `spike/` run there too, from Git Bash. `ADB`, `W`, `S` and `PY`
override the container's `adb`, `/w`, `/s` and `python3`. Use short paths for
anything under `Mango Cat`, since `ADB` runs as a command string:

```
ADB=C:/Users/MANGOC~1/Tools/platform-tools/adb.exe W=C:/Users/MANGOC~1/Dev/Lempi \
S=<work dir> PY=python sh android/spike/verify.sh <serial>
```

Each script sets `MSYS_NO_PATHCONV=1`, since Git Bash would otherwise
rewrite `/sdcard/...` into a Windows path before adb sees it.

### A second phone: pairing needs only the code

Measured 2026-10-17 on a Pixel 7a, Android 17, paired with Windows adb.
`adb mdns services` lists both of the phone's ports, the pairing one
(`_adb-tls-pairing._tcp`) while its dialog is open and the connect one
(`_adb-tls-connect._tcp`), so the six-digit code is the only thing to read
off the screen:

```
adb mdns services
adb pair <address>:<pairing port> <code>
adb connect <address>:<connect port>
```

**A phone on a wireless charger drops its USB link every few seconds.** That
evening the Pixel connected for 2 to 5 seconds at a time, already
authorised, and dropped, over and over; its own `dumpsys usb` found no
contaminant in the port. Wireless debugging needed no cable at all.

### A fresh install starts on its own

The app makes its two databases empty from `sql/schema.sql` when it finds
neither `[REQ-AND-201]`; its log, `files/lempi.log` (`adb shell run-as
io.github.mangocats.lempi cat files/lempi.log`), says so on the first start.
**Nothing is copied in beforehand.** The spike's `push.sh` did that for the
Moto G, which is why the gap stayed hidden until the first phone that never
had it. The phone's own music is then found by its scan `[REQ-AND-260]`, and
Vipunen's knowledge of it arrives by bundle, below.

### A phone from before Stage A: uids first, then the app

**Do not simply install a current build over one from before 2026-11-15.**
The new app refuses the old pair at open, because the catalogue has no
passage uids. It changes nothing, but it will not play. The hub gives the
catalogue its uids in place, keeping every passage number, so the app's own
conversion of the listener is an exact join
(IMPL023 `[IMPL-UID-094]`):

```
ADB=<platform-tools>/adb.exe PY=python \
  sh android/phone-uids.sh pull <device> <work dir>
ADB=... PY=python sh android/phone-uids.sh commit <device> <work dir> <passages> <apk>
```

`pull` stops the app and rehearses; nothing on the phone is written.
`commit` refuses if the phone's pair has changed since the pull. It
installs the app before putting the catalogue back, and leaves the phone
unlocked to start it, since a locked screen stops it opening.

## Music onto the phone: a bundle

Vipunen sends music with everything it knows about it as a **bundle**
`[SPEC-PL-095]`: a folder, or the same folder as one `.zip`.

```
python tools/export_bundle.py data/library.db --like '%Frisina%'     --root "C:/Users/Mango Cat/Music" -o out/frisina --zip
```

On the phone, any of these imports it `[REQ-AND-230]`:
- share the `.zip` with **Import to Lempi**, or open it with Lempi;
- Lempi's menu, **Import a bundle (.zip)…**;
- Lempi's menu, **Import a bundle folder…**, for the unpacked folder. Android
  asks to allow that one folder and nothing more.

Every file is checked against Vipunen's byte hash before it is placed in
`Music/Lempi/`. The screen reports what was imported, what was there already,
and any file that arrived damaged, which is never placed. The running player
is then asked to rebuild its choices, so the new music can be picked.

## The spike's scripts — [`spike/`](spike/)

They run inside `lempi-adb`, with `/w` the repository, `/music` the PC's music
folder, and `/s` a work directory holding the catalogue and `pairs.tsv`.

| script | does |
| :--- | :--- |
| `rebase_paths.py` | points an ingested catalogue at `/storage/emulated/0/Music/Lempi/` and writes `pairs.tsv` |
| `trim.py` | drops albums that did not arrive, so a run does not also test missing files |
| `push.sh` | music to `Music/Lempi/` (`--sync`, resumable), the install, and the catalogue into private storage |
| `launch.sh` | checks every catalogued file is there, replaces the catalogue, launches, reads the log |
| `snap.py` | one snapshot over `/ws` through `adb forward`, with the key from the WebView's cookie store |
| `cpu.sh` | per-thread CPU over a window, from `/proc` ticks |
| `t0.sh`, `t1.sh` | the start and end readings of the screen-off run |

The catalogue was built with Vipunen's own tools: `sql/schema.sql`, then
`tools/ingest_folder.py` per album, then `tools/add_fade_columns.py --write`
(`schema.sql` predates the fade columns), then `tools/split_database.py`.
