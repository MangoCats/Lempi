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
| 15 | The fleet's music folders are in the hub's old layout `[LOG-LIBW-370]` | 2026-12-13 | Paths are each machine's own, so no node or member changed. By the maintainer's word they stay so until the hub is declared done `[SPEC-PNM-080]`; music sent meanwhile may give an artist a second folder there, which that host's own run later merges. |

## 3. Entries, newest first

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

**`[LOG-LIBW-350]` 2026-11-25: both phones' passages given their uids in
place, and their listeners converted.** At the maintainer's word: the phones
had stayed on builds from before Stage A, whose catalogues have no
`passage_uid`. IMPL023 `[IMPL-UID-094]` is the method.
- **How:** `android/phone-uids.sh pull`, then `commit` with the APK of
  `1136635`. `tools/phone_uids.py` gave the uids to a copy of each pulled
  catalogue, which went back before the new app first opened it. The app then
  converted its own listener, after copying it to `listener.pre-uid.db`.
- **What changed:** no timing, and no passage number. The Moto G's 16,564
  passages and the Pixel 7a's 16,893 gained the uid columns, one uid each,
  and the unique index. Of the Pixel's: 16,310 by span now, 439 the one
  left, ends from before the 6 Nov fix, and 144 born here (139 files the hub
  lacks, Merlin and ABBA most of them).
- **Read on each phone's disk afterwards:** the catalogue is the copy given
  uids, by hash. On the Moto G, every listener row naming a passage names a
  uid its catalogue holds; 96 kept none, naming passages it no longer held.
  On the Pixel, all 215 rows kept theirs, none lost; the player was paused
  where it had been, and stayed paused.
- **Backups:** each phone's pair as pulled, and its catalogue before uids, in
  the hub's `data/phones/motog-20261125/` and `pixel7a-20261125/`; the
  listener's own copy on each phone, `files/listener.pre-uid.db`. Neither is
  under the nightly backup's rule, so nothing removes them. They may go by
  hand from 2026-12-25.

**`[LOG-LIBW-340]` 2026-11-19: *Christmas Island*'s 20 passages released,
and its damage records taken back.** Jimmy Buffett's *Christmas Island*
(1996), added 2026-11-18, had all ten tracks held, radio and album, as
`damaged rip: not present in database`. That is AccurateRip having no entry
for the pressing, in words the log reader did not know `[SPEC-HOLD-035]`. Its
EAC log reads secure mode, `Copy OK`, `No errors occurred`. At the
maintainer's word.
- **How:** the reader fixed first, then `python tools/backfill_rip_damage.py
  data/library.db --commit`. Its dry run named those ten tracks and nothing
  else in the library, to record or to take back.
- **What changed:** the ten `verification_failed` rows removed, and the 20
  holds set to `''`, released, so `--damaged` will not hold them again and a
  send carries the release `[SPEC-HOLD-080]`. The hidden track after track 10
  was never held and is untouched. No timing changed.
- **Read on the hub's disk afterwards:** file 7369's ten radio and ten album
  passages `''`, its hidden pair NULL, no damage row for it; 25,499 passages,
  as in the backup; `quick_check` ok. The desktop player reloaded (Director
  rebuild 1.6 s).
- **Where:** the hub only. Rounds `20261118T2018Z` and `20261119T1855Z` ran
  after the import, so the nodes likely hold the 20 holds; not read on any
  node. The next round carries the release (§2 item 13).
- **Backup:** `data/backups/pre-unseen-release-20261119T212705Z/` (1.6 GB, the
  catalogue). It goes 2026-12-19.

**`[LOG-LIBW-330]` 2026-11-16: every listener names its passages by uid,
the phones excepted.** Stage B's window `[IMPL-UID-068]`, at the maintainer's
word to proceed with Stage B and leave the phones for later.
- **How:** each listener recorded just before its own deploy
  (`tools/listener_window.py record`), then the build `17e9b1e`, whose player
  converts its listener when it first opens it, after copying the whole file
  to `listener.pre-uid.db` beside it. In order: the desktop at 13:08 UTC,
  `lempi02w` (Director rebuild 56.6 s, 55 MB at 129 s, no error), `bose`,
  `lp3-wifi`, `smartboardpc`, `teacherslounge` (converted when the round
  started its player), and `lrhtpc` once its sudo was granted again.
- **On the hub, the saved words:** `set_lyrics_uids.py --commit --expect 143`
  placed all 143 rows, each on one current passage. Round `20261116T1340Z`
  carried those uids to all six nodes, rehearsed CLEAN and committed, `kept` 0.
  It also carried one settings row that differed only in its stamp.
- **Read on each machine's own disk afterwards** (`verify --lyrics-uids`):
  every table by uid; no plays, skips or decisions fewer than recorded; reviews,
  resume rows and flags exactly as before; reviews and flags the same as the
  hub's; the lyrics rows, their digest and the row each passage shows
  unchanged, every placed row with its uid. 24 checks on the hub and 28 on
  each node, all the same.
- **Kept without a uid:** plays naming a passage their own catalogue no longer
  holds, each with its recording: `lempi02w` 47, `bose` 42, `lp3-wifi` 33,
  `teacherslounge` 24, `smartboardpc` 14, the hub and `lrhtpc` none, with a
  few skips and decisions like them. No review, and no queue entry, was left
  without one.
- **The players** came back as they were. The paused ones were on the same
  passage and position, and `bose` and `smartboardpc` were playing.
- **Undone by** each machine's `listener.pre-uid.db`, the hub's also by
  `data/backups/pre-lyrics-uids-20261116T130929Z/` and
  `pre-sync-20261116T1340Z/`. They go 2026-12-16.

**`[LOG-LIBW-320]` 2026-11-16: the unique index on passage uids, on every
node.** Stage A gave every node its passages' uids, and none the unique index
the hub holds on them `[IMPL-UID-056]`.
- **How:** first a build that reports its catalogue's indexes and applies a
  patch's `add_indexes`, `89c765b`, deployed on every node (FLEET001). Then
  round `20261116T0119Z`, in which each node's catalogue patch was that one
  index and no row. It rehearsed CLEAN and committed on all six, `kept` 0.
  Its 35 items, the phones' stale preferences again, took their defaults by
  `--approve-all`, as the maintainer chose for the same items in round
  `20261114T2350Z`.
- **Read on each node's own disk afterwards:** `passages_uid` is present on
  bose, lempi02w, lp3-wifi, lrhtpc, smartboardpc and teacherslounge. Every
  passage has a uid and none shares one: 24,171 on each, 22,765 on
  `teacherslounge`. `bose`'s catalogue mount is read-only again.
- **No catalogue row changed.** The listener patches carried 21 rows to each
  node (10 preferences, 11 saved lyrics) and 2 to `teacherslounge`.
- **Undone by** each node's kept inverse, which drops the index. The hub was
  not touched; it has had the index since `[LOG-LIBW-310]`.
- **A gap it showed:** the player counts an index it makes as no row, so the
  rehearsal and the commit read `catalogue applied 0` whether or not one was
  made. Only the disk said it landed.

Entries of 2026-11-14 and 2026-11-15 are in
[LOG017](LOG017-library-work-to-2026-11-15.md), those of 2026-11-11 and
2026-11-12 in [LOG016](LOG016-library-work-to-2026-11-12.md). Those of 2026-11-08 and
before, and what the backups say of the work before this log, are in
[LOG015](LOG015-library-work-to-2026-11-08.md).

---

**Traceability:** an Experiment Record per [GOV001](GOV001-document-hygiene.md);
nothing here is a requirement. Each entry traces to the tag of the tool or
rule it applied.
