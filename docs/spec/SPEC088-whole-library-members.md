# SPEC088: Whole-Library Members

**Design Specification — Tier 2 · written and built 2026-12-09**

A phone or tablet in the mesh holds either the phone selection or the whole library. The hub keeps that choice per member. A whole-library member is sent every file, in a series of bundles of at most 500 MB, and fetches them by itself on Wi-Fi while charging. Filling it is the hub building a series and someone walking away.

> **Related:** [REQ007](REQ007-android.md) `[REQ-AND-235]` (a bundle left for a phone) `[REQ-AND-212]` (music on the card) · [SPEC087](SPEC087-phone-files.md) `[SPEC-PHF-030]` (the phone selection) · [SPEC049](SPEC049-mesh-membership-and-trust.md) (members)

---

## 1. Why not ssh

**`[SPEC-WLM-005]` A tablet with Termux's ssh is still filled over the members' channel** (the maintainer, 2026-12-09, after the Galaxy Tab A11+ was given one).

- **ssh does not reach Lempi.** Termux is another app, with its own sandbox. Lempi's databases are in Lempi's private storage. A release build is not debuggable, so `run-as` cannot open them, and there is no root. Star sync writes a speaker's pair over ssh, and nothing can do that here.
- **Files copied in from outside are second-class.** Android lets an app replace or delete only the files it wrote. A file Termux wrote needs a system dialog before Lempi may replace it `[REQ-AND-250]`. The catalogue rows would still have to come by bundle.
- **Termux is not part of Lempi.** A release installs without developer mode `[REQ-AND-420]`, for people who will not have it.

So a bundle brings the files, and Lempi writes them itself.

## 2. The choice

**`[SPEC-WLM-010]` Each phone-role member holds `phone` (the phone selection) or `library` (the whole library).**

- **Default `phone`.** Every member before this, and any member joining, holds the phone selection until a person chooses otherwise.
- **Where it is kept.** In the hub's own record of the member, `mesh/members/<fingerprint>/holds.json`, with `set_by` and `set_at`. It is not in the signed roster. It is the hub's choice about what it sends, which no other member needs.
- **Where it is set.** A select on the Mesh page, in the member's row, and one beside the member on the Export page. Both post `/api/export/phone/holds`. It is saved as it is chosen and changes only the next bundle built.
- **What the member is told.** `holds` rides on every answer to `GET /member/bundle`.

**`[SPEC-WLM-020]` A whole-library member is sent files marked not for phones.**

- `member_bundles.plan` skips the phone filter `[SPEC-PHF-030]` for it and counts none as left out.
- `GET /member/phone-files` answers it with an empty list. Its Mesh screen therefore never offers to remove a withheld file `[SPEC-PHF-060]`.

## 3. Whether it fits

**`[SPEC-WLM-030]` A member that places music on a card reports two volumes, and each is judged against its own half.**

- **The report.** `POST /member/storage` keeps `available_bytes`, the smaller side, for a hub or page that knows only it. A member placing music on the card also sends `music_on_card`, `staging_bytes` (free inside, where a bundle is unpacked) and `music_bytes` (free on the card).
- **One volume.** The bundle staged plus everything placed is one sum against `available_bytes`. For a single bundle that is twice its unpacked size, the peak of `[REQ-AND-235]` unchanged.
- **Two volumes.** Staging is one bundle's unpacked size against `staging_bytes`. Placing is everything still to come in the series against `music_bytes`. The worse ratio is the verdict, with the same 80% and 99% thresholds.
- **Why.** With one sum, the tablet's whole library (66.1 GB, 7,449 files) needed 132 GB against the 94 GB inside it. It would have been refused, though it fits: one bundle at a time inside, and 66 GB on a 465 GB card.
- **The member checks again.** Before fetching, on what is free then (`HubBundles.judge`), against what the one bundle needs: `staging_bytes_needed` and `music_bytes_needed` on two volumes, `peak_bytes` on one.

## 4. A series

**`[SPEC-WLM-040]` More than `BATCH_BYTES` (500 MB) of audio goes as a series, each bundle built when the one before it is imported.**

- **A batch.** The first 500 MB of what remains, in path order. A file larger than that goes alone.
- **Its status.** `series` records the query, the bundle's number, the estimated count, the confirmation, and what remains after it.
- **The next.** When the member says it imported a bundle, the intake marks the series `next` and builds the next bundle then (`delivered(..., db)`). That is what lets a series run with no one at the hub. "Building" is written to the status file as well as held in a thread, since the intake and the console are two processes.
- **A yes.** A yes to the first bundle, or "build it anyway", is kept as `series.confirmed`. The rest follow without asking again. A bundle the check refuses still stops the series.
- **Everything.** `*` on the Export page selects the whole library.
- **Cancel.** It ends the series, and is offered while building too: a build whose process died would otherwise read as building for ever.
- **Why 500 MB.** One bundle must be fetched, checked and placed within Android's ten-minute window for a job, on home Wi-Fi, with room to spare `[SPEC-WLM-050]`. It also means a dropped connection costs one bundle, not the whole library. It was 1 GB at first. *Measured 2026-12-09* on the tablet: the first bundle, 976 MB and 86 files, took 6.5 min from request to the hub being told, about 5 min of download at about 3 MB/s and 1.5 min to check and place. That left 3.5 min of the window, so the size was halved, and two now fit a run.

## 5. Fetching by itself

**`[SPEC-WLM-050]` A whole-library member fetches waiting bundles by itself, on an unmetered network while charging.**

- **The jobs.** `HubFetchJob`, run by Android's own scheduler, so it needs no Lempi service running and is kept across a restart (`setPersisted`, hence `RECEIVE_BOOT_COMPLETED`).
  - **An hourly look**, scheduled at every start of the player, on opening the Mesh screen, and on joining.
  - **A follow-up 30 s later** when a series has more to come: after a bundle the job fetched, and after one tapped on the Mesh screen. The tapped kind scheduled none at first, so the tablet's second bundle waited for the hourly look (2026-12-09). One tap now starts the rest of the series.
  - **On Android 14 and later a series is carried by one transfer instead** `[SPEC-WLM-070]`. The follow-up and the five-minute budget below are Android 11 to 13's.
- **Steps.** `HubFetch.once` takes the Mesh screen's steps, with no screen. It reports what is free, asks the hub, and checks the room. It unpacks the zip as it arrives, hashing it on the way, and imports nothing unless the hash is the one offered. It imports into `MusicHome.folder` `[REQ-AND-212]`, tells the hub, and asks the player to rebuild its choices.
- **Only `library`.** For a member that holds the phone selection, the look is one question to the hub and a fresh storage report. Nothing is fetched, and the Mesh screen is the way, as before.
- **Only what fits without a yes.** A bundle the member's own check puts above 80% is left for a person on the Mesh screen. So is one waiting for a yes at the hub.
- **Within the time.** A run fetches bundles one after another, waiting for the hub to build each next one. It begins no new bundle after five minutes. A bundle stopped part-way is fetched whole another time, and its staging is cleared first.
- **Seen.** Each result is kept and shown on the Mesh screen ("Last: …"), and in a quiet notification where notifications are allowed. An unattended fetch must leave a trace `[GDE-DEP-060]`.
- **Files needing leave.** A file Lempi may replace only with a person's leave `[SPEC-PL-098]` is left as it is and counted, since the leave is a dialog no one would see. A new member's files are all Lempi's own, so it has none.

**`[SPEC-WLM-055]` One fetch from the hub at a time on a device, tapped or not.**
- **Measured 2026-12-09.** The tablet's job was fetching bundle 8 when Fetch was tapped on the Mesh screen. The same bundle was then downloaded twice at once, into two stagings, each at about half the rate. Only the job held `HubFetch`'s lock; the tap took none.
- **The lock.** `HubFetch.begin`/`end`, a `ReentrantLock` that is tried and never waited on. It is held by the job's fetch, and by the import screen's worker for a hub bundle from unpacking to the hub's acknowledgment. In-process is enough, since both run in the app's one process.
- **A tap while the job fetches.** The screen says what is under way, that nothing is fetched twice, and that the series continues by itself. It downloads nothing.
- **The job while a tap fetches.** It steps aside (`BUSY`) and looks again at its follow-up, 30 s on.
- **The Mesh screen** shows *Being fetched now: bundle 9 of 137, in the background* and hides Fetch while one is under way.
- **The hub's side.** When the first copy of bundle 8 was reported imported, removing its zip failed with WinError 32, because the second download was still reading it. That failed the report, though nothing was lost: the second copy found all 35 files already there, and its report went through. A zip that will not go now is left, and swept by the next drop. A delivery never fails for it.

**`[SPEC-WLM-070]` On Android 14 and later, one tap carries the rest of a series, as one user-initiated data transfer.**
- **Why.** The chain of short jobs stalled each time a run ended (2026-12-09, 16:56 and 17:30): its 30 s follow-up never ran, and the series waited for a tap or the hourly look. The cause was not seen; no system log is readable from a release build. Android has a job made for this case, so the series no longer rests on the follow-up.
- **The job.** `HubFetchJob.transfer`: `setUserInitiated(true)`, an unmetered network, and `RUN_USER_INITIATED_JOBS` in the manifest. Android starts it only from a screen the person can see, so it is scheduled from the Mesh screen's Fetch, or from the import screen when a tapped bundle has more after it. It may run for hours, while Android allows.
- **What it does.** It fetches bundle after bundle. While the hub builds the next, or a tap holds the device's one fetch `[SPEC-WLM-055]`, it waits, for at most 15 min. After a network failure it tries again 30 s later, then 1, 2, 4 and 8 min, then every 10 min. It gives up once it has been failing for 2 h. It stops when the series is done, or when a bundle needs a person's yes. When Android stops it, for Wi-Fi gone or any reason but the person's, it asks to be run again `[SPEC-WLM-085]`.
- **Why the retries grew.** Until 2026-12-09 it allowed five tries, 30 s apart. That evening four downloads of bundle 25 dropped part-way on the tablet's side, and the fifth, the last it allowed, came through.
- **Charging.** Android allows no charging requirement on this kind of job (its list: network, persistence, backoff, size estimates). So the transfer checks the battery itself before each bundle: below 25% and not charging, it pauses, and says to plug in and tap again.
- **Its notification** is required by Android, shown from the job's first moment: *Bundle 11 of 137 · 210 of 500 MB · 2.9 MB/s · about 59 GB to come after it*, with a bar, counted from the bytes as they arrive. Notification permission is asked at the tap that starts it, never at start-up. The transfer runs either way, and its last word is kept for the Mesh screen.
- **Once at a time.** A tap while one runs is told so, and nothing new is scheduled: a second schedule under its ID would stop the first. The Mesh screen hides Fetch while it runs.
- **Older Android.** On 11 to 13, as the Moto G is, or if Android declines the transfer, the bundle is fetched as before and the short jobs follow.

**`[SPEC-WLM-075]` The Mesh screen shows the bundle under way, redrawn every five seconds, whatever Android does with notifications** (the maintainer, 2026-12-09; every second at first, then every five at the maintainer's word). On the tablet the transfer's icon showed in the status bar and nothing more. Its updates were skipped by a check of Lempi's own, `areNotificationsEnabled`, made before each one.
- **The line.** *Bundle 13 of 137 — 321 of 498 MB (64%), 2.9 MB/s. After it: 6,591 file(s), 59.2 GB still to come.* While it checks and places, the line says so. Between bundles it says the transfer is running and the next is being built.
- **The source.** It is read from `HubFetch.live` and `HubFetch.phase`, which the fetch sets as bytes arrive and clears at its end. It is the same count the notification shows, with no second source to disagree.
- **The notification.** It is now always sent; Android drops it where notifications are not allowed. The transfer is scheduled before the permission dialog, never after, since the dialog on top may be what Android judges. A refused transfer shows Android's reason on screen, where it was only logged before, and a release build's log cannot be read.

**`[SPEC-WLM-080]` A member says which build it runs, and the hub shows it** (the maintainer, 2026-12-09), when an update to the tablet could not be confirmed from outside the app.
- **Reported.** Every storage report `[SPEC-WLM-030]` carries `app_version` (`0.1+98164e5`) and `app_version_code` (728).
- **Kept.** The hub keeps them with the member's storage record, with `version_since`, the time it first heard that build, and `previous_version`.
- **Logged once.** The intake logs a new build when it is first heard: *SM-X230 runs Lempi 0.1+98164e5 (728), was 0.1+5bbd95f*.
- **Shown.** On the Mesh page, beside the member, and on the Export page, beside its free space. The app's own Mesh screen shows it under the fingerprint.
- **On the device itself,** `GET /build` answers without the launch key `[REQ-AND-162]`.

**`[SPEC-WLM-085]` A member tells the hub why Android stopped its fetching, and why a fetch failed; a stopped transfer goes on by itself** (the maintainer, 2026-12-09). That evening the tablet's transfer went silent at 18:58, partway into bundle 23, and stayed so until the tablet was woken at 20:28. The hub saw only that requests stopped, and no log on the tablet is readable from a release build.
- **Kept on the device.** At each stop, `onStopJob` keeps Android's reason (`JobParameters.getStopReason`, Android 12 and later), which job it was, whether it asked to run again, and the device's state: screen on or off, battery saver, dozing, battery level, on power or not, Wi-Fi or not. Each failed fetch keeps its line. Each is kept with when it happened.
- **Told.** Every storage report `[SPEC-WLM-030]` carries the last of each, as `last_stop` and `last_failure`. A stop also tries to report at once, and otherwise goes with the next report. The hub keeps them in the member's storage record, logs each the first time it is heard (*SM-X230: Android stopped its transfer at …: the network went, or became metered (screen off, 81% on power, no network); it asked to be run again*), and shows the last of each on the Export page.
- **Run again.** The transfer returns true from `onStopJob`, as the short jobs always have, unless the person stopped it from Android's task manager. Android then reruns it once its network is back, with the same notification. Until then a stop left the series waiting for a tap.
- **Network state** needs `ACCESS_NETWORK_STATE`, which is granted at install.
- **The hub's side is dated.** Since 2026-12-10, every line the serving intake writes begins with its local time and offset (*2026-12-10T09:14:02-05:00 intake: SM-X230 imported bundle …*). A `--from-folder` report does not. Until then the log had no times. On the night of 2026-12-09 no bundle was sent from 22:56 to 07:12, though the hub had logged that it was building the next one. The next bundle was stamped 07:12, and the log could not say whether the hub's build or the tablet's asking had stalled.

**`[SPEC-WLM-060]` The Export page shows a send under way, and the series as a whole** (the maintainer, 2026-12-09). Until then a ready bundle read "waiting for it to fetch" through a five-minute download, which is just what a member that never came looks like.

- **The record.** The intake writes `bundles/transfer.json` as it sends a bundle (`member_bundles.Sending`): bytes sent of the total, when it began, and the last write. It writes at most once a second, and once more at the end as `sent` or `cut-off`. A file is needed because the console is another process.
- **The line.** *Sending to SM-X230: 410 of 1,007 MB (41%), 3.1 MB/s, about 3 min left.* It reads *sent whole …, it is checking the files and placing them* until the member's word arrives. It names a stall when nothing has been written for 30 s.
- **The series.** `delivered_files`, `delivered_bytes` and `begun_at` ride from bundle to bundle. The page says the bundle's number, what is delivered, what is to come, and at the pace so far how long the rest takes.

## 6. Open

**`[SPEC-WLM-900]` An unattended fetch is not yet measured.** Built and checked 2026-12-09:
- `test_member_bundles.py`: the choice, the filter, both fit rules, and a two-bundle series that builds its second by itself.
- The Kotlin compiles, and the release lint passes.
- On the tablet: the series planned as 68 bundles of 1 GB, at 13% of the card. The first, tapped, imported 86 files and 37 covers. The hub built the second on the tablet's word, in seconds.

Still owed: a bundle fetched by the job itself, with no one at the screen, and whether 500 MB bundles keep inside its window.

**`[SPEC-WLM-910]` Progress is shown, but not everywhere** (the maintainer, 2026-12-09, watching a blank tablet during the series). Built with `[SPEC-WLM-070]`: the permission asked at the tap, and a transfer's progress notification. Still wanted:
- **The short jobs' notification** on Android 11 to 13, where the permission is still never asked for.
- **The Mesh screen**, shown since `[SPEC-WLM-075]`, still does not show how much of the series is already here.
- **The import screen** for a tapped fetch: download progress between "Fetching…" and the result. It is silent for about 5 min for 1 GB.

---

**Traceability:** `[SPEC-WLM-005..910]` · cites `[REQ-AND-162]`, `[REQ-AND-212]`, `[REQ-AND-235]`, `[REQ-AND-250]`, `[REQ-AND-420]` · footer added 2026-12-10 from the document's own tags
