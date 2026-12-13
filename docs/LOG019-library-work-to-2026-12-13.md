# LOG019: Library Work, to 2026-12-13

**Experiment Record — closed, continued in LOG014 · split from it 2026-12-13**

The entries of 2026-12-12 and 2026-12-13 from
[LOG014](LOG014-library-work.md): the hub's own folders -- *MTV Unplugged*
merged, every artist given one folder, `Fagen, Donald` flattened -- and then
`smartboardpc`, `lempi02w` and `lp3-wifi` given the same folders, with their
older duplicates removed. Moved here by its own rule when it neared 250 lines
`[LOG-LIBW-040]`, in two steps the same day, and unchanged. What is still
open, and every entry since, is there; those of
2026-11-16 to 2026-11-25 are in [LOG018](LOG018-library-work-to-2026-11-25.md),
and those before in [LOG017](LOG017-library-work-to-2026-11-15.md),
[LOG016](LOG016-library-work-to-2026-11-12.md) and
[LOG015](LOG015-library-work-to-2026-11-08.md).

> **Related:** [LOG014](LOG014-library-work.md) for how an entry is written
> and what is open · [SPEC089](spec/SPEC089-names-every-file-system-holds.md)
> for the rule these entries applied

---

## 1. Entries, newest first

**`[LOG-LIBW-440]` 2026-12-13: `lp3-wifi`'s 9 audio duplicates removed.** At
the maintainer's word: §2 item 18's, by the method of `[LOG-LIBW-400]`, with
`hash_audio` cross-compiled and run from `/tmp`, then removed. Gone: 8 `_2`
copies in `Children's`, and `Loverboy/Temp/01 - Turn Me Loose.mp3` with its
folder; 20,112,895 bytes. No catalogue row changed. Afterwards `relink`
7,449 matched, none moved, missing or corrupt, no duplicate; a plan, 0
operations; `check_names`' one finding the Cure covers; the player playing.
- **The overlay, looked at properly:** against the run's start as an instant
  (`find -newermt @epoch`), the upper layer holds 39 files written since,
  every one the system's own -- the man-page cache, logrotate's status,
  apt's daily lock -- and nothing at all under `home/pi`, `srv/library` or
  `var/lempi`; the work directory holds those three only as empty stubs
  dated 1970. A positive control: the same search, logs included, found
  files, so it was looking at the present.
- **Record:** `/srv/library/artist-folders-backups/removed-duplicates-20261213T163749Z.json`
  on the node, on durable ext4.

**`[LOG-LIBW-430]` 2026-12-13: `lp3-wifi` given the hub's artist folders.** At
the maintainer's word. Said before acting: Pi 3 B, trixie, an **overlay root**
`[IMPL-BOS-185]`, written to nowhere: the music and catalogue on their own
ext4 partition, `/srv/library`, which minds case; the listener and the tools
on their own f2fs, `/var/lempi` and `/home/pi`; the backup on `/srv/library`,
the only partition with room. 7,449 rows, every one on disk as spelled; the
player playing.
- **How:** as on `lempi02w` `[LOG-LIBW-410]`, from `0677bf7`, no fix needed:
  the tools by `git archive`, the suites passed there, the hub's
  `artist_names.db` beside the pair, the run detached, 41 minutes. The player
  played throughout and was reloaded after.
- **What changed:** 107 folders renamed, 15 made, 119 entries moved, 35
  emptied folders removed, its two Alice in Chains folders made one; 401
  top-level folders became 383, every one a name the hub has. 2,027
  `files.path` rows rewritten, and 2,024 `file_checks.path`: three of the
  files moved had not been checked there yet.
- **Read on the node afterwards:** VERIFIED -- 9,505 files and
  66,628,639,092 bytes before and after, every file where the plan put it,
  the 2,027 moved files hashed alike. A second plan, 0 operations; `check_names`
  0 artist-folder findings, its one finding §2 item 18's covers; the queue's 5
  files on disk; no file check since the run began. **Nothing the run wrote
  is in the overlay's upper layer** -- established only at `[LOG-LIBW-440]`:
  the first look asked `find -newermt` for a UTC time read as the node's
  EST, so it searched the future and found nothing. `relink` and `hash_audio`, cross-compiled,
  run from `/tmp` and removed: 7,449 matched, none moved, missing or corrupt,
  and §2 item 18's 9 older duplicates.
- **Backup:** `/srv/library/artist-folders-backups/pre-artist-folders-20261213T155205Z/`
  on the node. It goes 2027-01-12.

**`[LOG-LIBW-420]` 2026-12-13: `lempi02w`'s 9 audio duplicates removed.** At
the maintainer's word: §2 item 17, by the method of `[LOG-LIBW-400]`. Its
`hash_audio` was cross-compiled in the deploy image and run from `/tmp`,
then removed with the script; nothing installed. Gone: 8 `_2` copies in
`Children's`, and `Loverboy/Temp/01 - Turn Me Loose.mp3` with its folder,
then empty; 20,112,895 bytes. No catalogue row changed. Afterwards `relink`
7,449 matched, none moved, missing or corrupt, no duplicate; `check_names`
CLEAN; a plan, 0 operations; the player as it was. Record:
`lempi-af/data/backups/removed-duplicates-20261213T154337Z.json` in the
`pi` user's home on the node.

**`[LOG-LIBW-410]` 2026-12-13: `lempi02w` given the hub's artist folders.**
At the maintainer's word, run and tested there. Said before acting: Pi
Zero 2 W, bookworm, plain ext4 for root and music, which minds case; the
music at `/srv/library/audio`, the catalogue in WAL; 7,449 rows, every one
on disk as spelled; no checkout and no Rust toolchain; the player stopped.
- **How:** the tools at the pushed commit copied by `git archive` to a working
  folder; nothing installed. Two fixes first, each tested on the Pi, where
  reverting it fails the suite: the backup falls back to the node's own
  `star_patch.backup`, since `star_sync` needs `cryptography`, which an
  appliance lacks (`7341a33`); and on a disk that minds case, two folders of
  one fold are two folders. `Alice In Chains` and `Alice in Chains` were both
  real here, and the first plan left them apart (`3e5b596`). The hub's
  `artist_names.db` was copied beside the pair. Run detached, 44 minutes.
- **What changed:** 107 folders renamed, 15 made, 133 entries moved, 35
  emptied folders removed, the two Alice folders made one; 401 top-level
  folders became 383, every one a name the hub has. 2,027 `files.path` and
  `file_checks.path` rows rewritten. 86 stellarmusic files loose in the
  music folder left where they are, as on `smartboardpc`.
- **Read on the node afterwards:** VERIFIED -- 9,747 files and
  66,642,314,898 bytes before and after, every file where the plan put it,
  the 2,027 moved files hashed alike. `check_names` CLEAN; a second plan, 0
  operations; the queue's 5 files on disk; no file check since the run
  began; the player rebuilt, stopped as before. `relink`, cross-compiled in
  the deploy image, run from `/tmp` and removed: 7,449 matched, none moved,
  missing or corrupt, and the 9 older duplicates of §2 item 17.
- **Backup:** `lempi-af/data/backups/pre-artist-folders-20261213T141407Z/`
  in the `pi` user's home on the node. It goes 2027-01-12.

**`[LOG-LIBW-400]` 2026-12-13: `smartboardpc`'s 18 audio duplicates removed.**
At the maintainer's word: the duplicates of §2 item 16, older than the run of
`[LOG-LIBW-390]`.
- **How:** a one-off script on the node, with `hash_audio` built there (the
  player not rebuilt), the generator the catalogue's own, `symphonia@0.5.5`.
  A file was a duplicate only if it was uncatalogued, its audio hash was a
  catalogue row's, and that row's file was on disk and hashed to it. Not
  `relink`'s list, which called the catalogued copies the duplicates for
  having reached them second. Each pair was hashed again just before the
  removal.
- **What went:** the 10 files of an uncatalogued *The Golden Age of
  Wireless* in `Dolby, Thomas` (other tags, the same audio as the catalogued
  `The_Golden_Age_of_Wireless`), and its folder, then empty; and 8 `_2`
  copies in `Children's`. 65,039,102 bytes. No catalogue row changed. Kept:
  24 other uncatalogued audio files, none any catalogued file's, among them
  a `Metallica` track the hasher could not read.
- **Read on the node afterwards:** `relink` 7,449 matched, none moved,
  missing or corrupt, no duplicate; `check_names` CLEAN; a plan, 0
  operations; the player playing.
- **Record:** `data/backups/removed-duplicates-20261213T135914Z.json` in the
  node's checkout: each file removed, its size, SHA-256, audio hash, and the
  copy kept. The audio stays in the copies kept; the removed files' own tags
  do not.

**`[LOG-LIBW-390]` 2026-12-13: `smartboardpc` given the hub's artist folders.**
At the maintainer's word, run and tested there. Said before acting: Ubuntu
24.04, ext4 root; the music on exFAT, which ignores case, at
`/media/mango/PortableSSD/Media/Music`; the pair in `/var/lempi`, catalogue in
rollback-journal mode; 7,449 rows, every one on disk; the player playing.
- **How:** the checkout fast-forwarded to the tools, the player binary not
  rebuilt; the hub's `artist_names.db` copied beside the pair, so the node
  names folders as the hub did; the suites run on the node's Linux. Its plan
  refused twice, and each refusal became a fix: case compared as the disk
  compares it, not by host (93 rows), and `[SPEC-PNM-070]`'s collisions,
  then 86 stellarmusic files loose in the music folder left alone. Run
  detached (`setsid nohup`), from `326660c`, the player playing throughout.
- **What changed:** 105 folders renamed, 15 made, 119 entries moved, 35
  emptied folders removed; 399 top-level folders became 381, every one of
  them a name the hub has. 1,890 `files.path` and `file_checks.path` rows
  rewritten. A misfiled, catalogued `Bjork/BodyTalk.mp3` was byte-identical
  to an uncatalogued `Robyn/BodyTalk.mp3`: dropped after both were hashed
  again, its row following to Robyn's copy. Two `.DS_Store` pairs of other
  bytes kept, the incoming `(2)`.
- **A false alarm:** the run said NOT VERIFIED. Its count of drops missed the
  one made after `Bjork` became `Björk`; everything else held. Fixed in
  `73c0d94`, and `resume` verified the same run: 9,668 files before, 9,667
  after, one duplicate dropped, 89,887,177 bytes fewer, every file where the
  plan put it, the 1,848 moved files hashed alike. The player's reload waited
  on that and was sent by hand; it was playing before and after.
- **Read on the node's disk afterwards:** `check_names` CLEAN; a second plan,
  0 operations; the queue's 5 files on disk; no file check since the run
  began. `relink` (built there, `lempi` untouched): 7,449 rows, 0 missing or
  corrupt, and the 18 older duplicates of §2 item 16.
- **Backup:** `data/backups/pre-artist-folders-20261213T134444Z/` in the
  node's own checkout. It goes 2027-01-12.

**`[LOG-LIBW-380]` 2026-12-13: `Fagen, Donald\Donald Fagen` flattened.** The
run of `[LOG-LIBW-370]` moved Fagen's solo records out of `Steely Dan` as one
folder, `Donald Fagen`, into `Fagen, Donald`, one level too deep. It knew a
nested artist's folder only by its sort-form spelling, so `Nicks, Stevie`
was flattened and `Donald Fagen` was not. Found by the maintainer.
- **The fix,** at the maintainer's word: a nested artist's folder is known by
  the artist's words in any order, inside the artist's own folder too, and by
  holding an album folder, so a self-titled album stays whole (SPEC089
  `[SPEC-PNM-105]`). The first attempt, which asked instead for no loose audio,
  planned nothing on the hub: `Donald Fagen` holds two whole albums as single
  files with their CUE sheets.
- **What changed:** 7 operations, `Kamakiriad`, `Morph the Cat`, and *The
  Nightfly* and *Sunken Condos* with their CUE sheets moved up a level, the
  empty folder removed; 19 `files.path` and `file_checks.path` rows rewritten.
  No other folder on the hub was of this shape.
- **Read on the hub's disk afterwards:** 10,602 files and 69,413,524,634
  bytes before and after, every name and size the same, the 19 moved files
  hashed alike; `check_names` CLEAN; `relink` 7,453 matched, none missing.
- **Backup:** `data/backups/pre-artist-folders-20261213T133039Z/`. It goes
  2027-01-12.

**`[LOG-LIBW-370]` 2026-12-13: every artist given one folder, on the hub.**
At the maintainer's word, after reading the plan: SPEC089's artist folders
`[SPEC-PNM-100]`, each named from the artist's MusicBrainz sort name.
- **How:** `artist_folders.py names` read 384 artists' records into
  `data/artist_names.db`; `plan` was read line by line, and five refinements
  it showed went into the rule first (SPEC089 `[SPEC-PNM-105]`). Then
  `commit --expect-ops 289 --expect-rows 2034`, from `e932f2f`.
- **What changed:** 110 artist folders renamed, 15 made, 130 albums and
  files moved, 34 emptied folders removed: 406 top-level folders became 389.
  1,992 catalogued files moved, and 42 respelled by a change of case; their
  2,034 `files.path` rows and 2,034 `file_checks.path` rows rewritten. No
  file number, passage, credit, tag or play changed. `Children's`, `_Rips`
  and `_Retired` were not touched.
- **A stop on the way:** operation 129 of 289 was refused, Windows' *access
  is denied*: the desktop player held its paused queue's next track open,
  inside `Bob Dylan\Christmas in the Heart (2009)`. Nothing of that operation
  had happened. The player was stopped, `resume` finished the run from the
  journal, and the player was started again as it was, stopped, its queue
  of 5 intact and every file of it on disk. A run wants the player stopped.
- **Read on the hub's disk afterwards:** 10,602 files and 69,413,524,634
  bytes under the music folder before and after, every name and size the
  same; the 1,992 moved files hashed alike before and after; `quick_check`
  ok; `check_names` CLEAN; `relink` 7,453 matched, 0 moved, missing or
  corrupt, the same 25 unknown.
- **Where:** the hub only `[SPEC-PNM-080]` (§2 item 15).
- **Undone by** `artist_folders.py undo` on the backup, which reverses the
  journal and the paths.
- **Backup:** `data/backups/pre-artist-folders-20261213T125630Z/` (the pair,
  the plan, the journal, the inventories and hashes). It goes 2027-01-12.

**`[LOG-LIBW-360]` 2026-12-12: *MTV Unplugged* moved into the band's one
folder, on the hub.** At the maintainer's word. The hub's music folder held
10,000 Maniacs under two names: `10,000 Maniacs`, three albums in 31 files,
and `10,000_Maniacs`, *MTV Unplugged* alone in 14. No file was in both. Found
on the tablet's card, which copies the hub's layout.
- **How:** the folder moved whole (14 tracks and 5 images, a rename on one
  volume), and the empty `10,000_Maniacs` removed. A `relink --quick` dry run
  over the music folder then matched all 14 by audio hash. Its `--apply` was
  not used, because it would also have rewritten 8 rows nobody asked about
  (§2 item 14). Instead a one-off script set the 14 `files.path` in one
  transaction, refusing unless each was relink's match, at its new path, and
  hashing to its catalogued `sha256`.
- **What changed:** 14 paths, and nothing else: no file number, passage,
  timing, tag or play. A path is machine scope and never sent, so no node
  changes, and the tablet and nodes keep `10,000_Maniacs` in their own
  layouts. The listener's `file_checks.path` names the old folder until the
  scrub next reads each file. It is keyed by `audio_md5`, so nothing is held.
- **Read on the hub's disk afterwards:** no row names `10,000_Maniacs` and 14
  name the new folder; 7,453 files, as before; `quick_check` ok. A second
  relink dry run: 7,445 matched, 0 missing, 0 corrupt, the 8 of item 14 its
  only moves. The desktop player reloaded (`rebuilt`).
- **Undone by** moving the folder back and setting the 14 paths from
  `moved.json`, which holds each row's old and new path.
- **Backup:** `data/backups/pre-maniacs-merge-20261212T211211Z/` (1.6 GB, the
  catalogue through the backup API), with `moved.json`. It goes 2027-01-11.

---

**Traceability:** an Experiment Record per [GOV001](GOV001-document-hygiene.md);
nothing here is a requirement. Each entry traces to the tag of the tool or
rule it applied.
