# LOG014: Library Work

**Experiment Record — running, begun 2026-11-08**

A dated record of work done **to the library itself**: the hub's catalogue
and the files it names, changed by a tool or by hand other than by ordinary
intake. Retiming passages, holding or releasing them, merging or swapping a
rip, moving files, re-keying, repairing what a sync did. Until 2026-11-08 the
open half of this lived only in one assistant's working notes. None of it was
in any document's Open section, so nobody else could see it.

§2 is what is still open, §3 the entries, newest first. Every count is what
was measured on the day it names. **Measure again before acting on one**: the
catalogue changes under the console every day.

> **Related:** [data/README.md](../data/README.md) for where each copy of the
> pair lives · [SPEC046](spec/SPEC046-star-sync.md) `[SPEC-STAR-084]` for how
> long a tool's backup is kept · [ROADMAP](ROADMAP.md) for what is not built

---

## 1. How an entry is written

**`[LOG-LIBW-010]` One entry per job, with what it would take to undo it.**
An entry gives: the date; the tool and how it was run; how many tracks and
passages it changed; **where** it was applied (the hub only, or which nodes,
verified on each node, not by a sync's exit status); the backup it took;
whose word it ran on; and what it left open, which also goes into §2.

**`[LOG-LIBW-020]` A job changing the timing of more than 200 tracks or 400
passages names the person who approved that number.** It is the maintainer's
rule of 2026-11-06, and `tools/repair_passage_ends.py` enforces it
(`--allow-tracks`, `[SPEC-SA-112]`). The count is for the whole job, every run
of it, and approval covers the number shown.

**`[LOG-LIBW-030]` A backup's expiry is part of the entry.** A copy a tool
takes before an edit is kept 30 days, and the newest three always, then the
nightly backup removes it `[SPEC-STAR-084]`. A job that is not settled by then
needs a file named `KEEP` in its backup folder, saying why. Write the date it
would go into the entry.

**`[LOG-LIBW-040]` Split, don't trim.** When this file nears 250 lines, move
the oldest entries of §3 into a continuation, *LOG0NN: Library Work, to
DATE*, linked from here. §2 stays here.

## 2. Open

**`[LOG-LIBW-100]` Standing items, as of 2026-11-08.**

| # | item | since | state |
| :--- | :--- | :--- | :--- |
| 1 | Passage ends retimed: 433 passages on 222 tracks `[LOG-LIBW-220]` `[LOG-LIBW-230]` | 2026-11-06 | **Released to the fleet**, lifting the maintainer's hold: the console star sync of 2026-11-08 (jobs 1209–1213) carried all 433 to `bose`, `lempi02w`, `lp3-wifi`, `lrhtpc` and `smartboardpc`, measured on each node 2026-11-11. `teacherslounge`, left out of that run, received them by round `20261115T1339Z` on 2026-11-15, so every node has the new ends. The three backups go 2026-12-06 to 12-07, as settled work's should. |
| 2 | 18 flagged tracks the repair skipped, 2 of them flagged for this purpose (*Dirty Thirty*, *Open All Night*) | 2026-11-06 | For the maintainer to review by hand; the tool never moves a flagged file. |
| 3 | Back-to-back album timing across the library (`repair_passage_ends.py --album-timing`) | 2026-11-07 | On hold at the maintainer's word: far past the 200-track limit. Six examples in `scratchpad/album_examples.out`. Best done after SPEC075's step 2, if at all. |
| 4 | 27 `inherited:mulib` titles with the top bit of each non-ASCII character cleared (*Fadó* → *Fads*) | 2026-11-06 | Not repaired. 27 is a lower bound: found by eye, not by a scan. |
| 5 | 131 radio passages that disagree with their album twin | 2026-11-06 | `tools/apply_reviews.py` rewrites only the passage reviewed, so a reviewed radio cut leaves its twin as it was. The tool is the gap, not the rows. |
| 6 | 790 of 2,033 album passages from image rips leave the pregap unplayed | 2026-11-07 | By design `[SPEC-RIP-035]`: an eac-cue track ends at the next track's `INDEX 00`. Not a cut-off, but an album played from them does not keep the disc's own timing. A decision, if anyone wants it changed. |
| 7 | The two phones missed the 2026-11-05 hold corrections `[LOG-LIBW-210]` | 2026-11-05 | They were left out of that sync. Also, a file the phone had already catalogued keeps its old length until a bundle replaces it (`21586b6`). |
| 8 | *Ghosts I–IV* whole **on the hub only** `[LOG-LIBW-270]` | 2026-11-11 | No node has the 22 tracks or the alignment until a star sync carries them. The next induct re-fingerprints the 26 tracks; AcoustID has named track 27's and 26's recordings for 21 and 22 before, so a "contradicted" there is AcoustID's, not the tracklist's. Backup goes 2026-12-11. |
| 9 | The 27 copied reviews: **gone from the hub and every node, closed 2026-11-15** `[LOG-LIBW-290]` | 2026-11-14 | Round `20261114T2350Z` removed them from bose, lempi02w, lp3-wifi, lrhtpc and smartboardpc. Round `20261115T1339Z` removed them from `teacherslounge` by the missed-run rule `[IMPL-UID-042]`, the flag cleared on 2026-11-08 with them. Read on each node's own disk: 179 reviews, none sharing a `decided_at`, `quick_check` ok. To be removed from this table at the next tidy. |
| 10 | Catalogue patches blocked from 2026-11-08 to 2026-11-15: **every node caught up, closed 2026-11-15** `[LOG-LIBW-300]` | 2026-11-11 | Round `20261115T0104Z` committed the withheld catalogue, *Ghosts I–IV* (item 8) among it, to bose, lempi02w, lrhtpc and smartboardpc: about 22,630 rows each, `kept` 0. Round `20261115T0509Z` committed it to `lp3-wifi` (item 11), and `20261115T1339Z` to `teacherslounge`: 83,525 rows, its retimes of 2026-11-06 among them (item 1). Read on each node's own disk: every passage credited, `quick_check` ok; each speaker holds 24,171 passages and 12,000 `id_checks`, the hub's count. |
| 11 | `lp3-wifi` lacked the credits of 742 files (4,052 passages) and 521 `id_checks`; **repaired 2026-11-15, its cause not found** | 2026-11-15 | Found when its strict rehearsal refused round `20261115T0104Z`; nothing was written there. `bose`, sent the same rounds, lacked none. 680 of the 742 files reached it by bundle sends of 2026-10-14 to 10-29, 60–100% of each; none sent from 2026-11-01 on was affected. The hub's copy last sent held their credits, so no patch had named them. Its library is on its durable ext4 partition, not the overlay root. The runs of that window are pruned, and the node keeps no catalogue backup after September. **Repair, at the maintainer's word:** its catalogue adopted as its baseline (`adopt lp3-wifi --force --tmp /srv/library`, `data/sync/adopted/lp3-wifi-20261115T0423Z/`) `[SPEC-STAR-946]`. Round `20261115T0509Z` then rehearsed CLEAN and committed 27,483 catalogue rows, `kept` 0, the missing credits and checks among them. Its 291 deletions were damage: three credits on *Scarecrow* naming *The One U Wanna C*, *Future Baby Mama* and *Somewhere Here on Earth*, left by `[SPEC-STAR-051]`'s applied copies and repaired on the hub on 2026-10-18 but never here, and four retired placeholder recordings with their 284 flavor values. Read on its disk afterwards: 24,171 passages, every one credited, 12,000 `id_checks`, the same as every other node; `quick_check` ok. |
| 12 | `teacherslounge`'s passage uids: **carried, closed 2026-11-15** `[LOG-LIBW-310]` | 2026-11-15 | It slept before two commits that day; its journal shows a suspend ending at 09:16 local. Round `20261115T2013Z` ran with an *idle* hold placed for 40 min (`systemd-inhibit --what=idle`; a *sleep* hold is refused over ssh there), rehearsed CLEAN and committed 22,765 passages' uids, `kept` 0. Read on its disk: every passage holds the hub's uid; `quick_check` ok. A future round there wants the same hold. |
| 13 | *Christmas Island*'s 20 releases **on the hub only** `[LOG-LIBW-340]` | 2026-11-19 | A node that took its holds from the rounds since its import keeps them until the next round carries the release. To be read on each node's own disk then. |
| 14 | 8 catalogue paths that differ from the disk only in spelling `[LOG-LIBW-360]`: **fixed 2026-12-13** by `[LOG-LIBW-370]` | 2026-12-12 | Seven tracks of *Jar of Flies* stored under `Alice in Chains`, on disk `Alice In Chains`; *Highway 61 Revisited* stored with mixed slashes. The artist folders' run rewrote all eight to the disk's spelling; `relink` afterwards finds none. To be removed from this table at the next tidy. |
| 16 | 18 audio duplicates on `smartboardpc`, older than its run `[LOG-LIBW-390]`: **removed 2026-12-13** `[LOG-LIBW-400]` | 2026-12-13 | An uncatalogued second *The Golden Age of Wireless* and 8 `_2` copies in `Children's`. `relink` there now finds no duplicate. To be removed from this table at the next tidy. |
| 17 | 9 audio duplicates on `lempi02w`, older than its run `[LOG-LIBW-410]`: **removed 2026-12-13** `[LOG-LIBW-420]` | 2026-12-13 | 8 `_2` copies in `Children's` and `Loverboy/Temp/01 - Turn Me Loose.mp3`. `relink` there now finds no duplicate. To be removed from this table at the next tidy. |
| 15 | The fleet's music folders are in the hub's old layout `[LOG-LIBW-370]`, **`smartboardpc` and `lempi02w` excepted since 2026-12-13** `[LOG-LIBW-390]` `[LOG-LIBW-410]` | 2026-12-13 | Paths are each machine's own, so no node or member changed. By the maintainer's word they stay so until the hub is declared done `[SPEC-PNM-080]`; music sent meanwhile may give an artist a second folder there, which that host's own run later merges. |

## 3. Entries, newest first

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

Entries of 2026-11-16 to 2026-11-25 are in
[LOG018](LOG018-library-work-to-2026-11-25.md), those of 2026-11-14 and 2026-11-15 in
[LOG017](LOG017-library-work-to-2026-11-15.md), those of 2026-11-11 and
2026-11-12 in [LOG016](LOG016-library-work-to-2026-11-12.md). Those of 2026-11-08 and
before, and what the backups say of the work before this log, are in
[LOG015](LOG015-library-work-to-2026-11-08.md).

---

**Traceability:** an Experiment Record per [GOV001](GOV001-document-hygiene.md);
nothing here is a requirement. Each entry traces to the tag of the tool or
rule it applied.
