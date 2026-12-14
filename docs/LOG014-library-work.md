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
| 18 | On `lp3-wifi`, older than its run `[LOG-LIBW-430]`: 9 audio duplicates, **removed 2026-12-13** `[LOG-LIBW-440]`, and two covers of one name, **open** | 2026-12-13 | `Cure, The/Wish` holds `cover.jpg` and `Cover.jpg`, different images (629 and 968 bytes), two names a card holds as one; `check_names`' only finding there. |
| 19 | 264 to 312 album folders and 15 to 17 file names on each node spelled with `:` or `?`, which the hub's copies drop `[LOG-LIBW-450]` | 2026-12-13 | From the first library of 2026-08-09: `Buffett Live: Tuesdays, Thursdays, Saturdays` on a node, `Buffett Live Tuesdays…` on the hub. The same artist and album folders; a card cannot hold the node's spelling. Not touched: album folder and file names are kept as imported `[SPEC-PNM-120]`. The maintainer's word if wanted. |
| 15 | The fleet's music folders are in the hub's old layout `[LOG-LIBW-370]`, **`smartboardpc`, `lempi02w`, `lp3-wifi`, `lrhtpc`, the tablet and `bose` excepted since 2026-12-13** `[LOG-LIBW-390]` `[LOG-LIBW-410]` `[LOG-LIBW-430]` `[LOG-LIBW-450]` `[LOG-LIBW-460]` `[LOG-LIBW-470]` | 2026-12-13 | Left: `teacherslounge` and the two phones. Paths are each machine's own, so each is moved against its own disk, at the maintainer's word `[SPEC-PNM-080]`; music sent meanwhile may give an artist a second folder there, which that host's own run later merges. |
| 20 | The tablet's own catalogue to follow its moved files `[LOG-LIBW-460]` | 2026-12-13 | Lempi's scan at its next player start rebinds them by byte hash, as "Found where they had moved to". Expected about 2,006; the 41 respelled by case only keep their old spelling there, which the card opens the same, and are counted as second copies, left alone. Unseen until someone reads that screen. |
| 21 | *Alice in Chains Greatest Hits*, delivered by record but never placed on the tablet `[SPEC-PNM-001]` | 2026-12-09 | The card's folder is now spelled as the hub's, so a second sending would place it. It waits on its delivered record being released `[SPEC-PNM-055]`. |
| 22 | 9 audio duplicates on `bose`, older than its run `[LOG-LIBW-470]`: **removed 2026-12-13** `[LOG-LIBW-480]` | 2026-12-13 | 8 `_2` copies in `Children's` and `Loverboy/Temp/01 - Turn Me Loose.mp3`. `relink` there now finds no duplicate. To be removed from this table at the next tidy. |
| 23 | `bose`'s MPD saved no index from 2026-09-06 to 2026-12-13 `[LOG-LIBW-470]`: **saved, and its cause fixed, 2026-12-13** `[LOG-LIBW-480]` | 2026-12-13 | `mpd.service` (`ProtectSystem=yes`) keeps the copy of B's mount it started with, read-only from boot. `BosePi/attended-import.sh` now reindexes inside its window, restarting MPD first unless a guest is playing, and waits for the save. Tried from the boot state: MPD's view `ro`, the script's restart, the index saved, B `ro` again. `lp3-wifi` has no MPD and a read-write B. To be removed from this table at the next tidy. |

## 3. Entries, newest first

**`[LOG-LIBW-480]` 2026-12-13: `bose`'s 9 audio duplicates removed, and its
MPD index saved.** At the maintainer's word, §2 items 22 and 23, in one
detached script inside one `library-rw` window, closed as in
`[LOG-LIBW-470]`. MPD was idle (`state: stop`), the player playing.
- **Duplicates,** by the method of `[LOG-LIBW-420]`: each pair hashed again
  before its removal; 9 removed, 20,112,895 bytes, and `Loverboy/Temp` with
  them. No catalogue row changed. Afterwards `relink` 7,449 matched, none
  moved, missing or corrupt, no duplicate. Record:
  `/srv/library/artist-folders-backups/removed-duplicates-20261214T042735Z.json`.
- **MPD:** restarted, its own view of the partition read `rw`; `update` took
  50 s, and the index file was written for the first time since 2026-09-06,
  728,582 bytes, 10,107 songs (10,116 less the 9). Then the partition went
  back to `ro`, the catalogue a rollback journal. The overlay's upper layer
  holds nothing written since the script began.
- **Also removed, at the maintainer's word, in a second window:**
  `Metallica/Hardwired… to Self‐Destruct/01 - Confusion.mp3`, 0 bytes, from
  2025-11-09; checked again first, 0 bytes and named by no catalogue row. No
  copy of that track is catalogued there or on the hub. The partition `ro`
  again after.
- **The cause, fixed at the maintainer's word:** `BosePi/attended-import.sh`,
  which every audio write to `bose` goes through, `send_bundle.py`'s
  included, asked MPD to reindex only after B had closed. It now does so
  inside the window, restarting MPD first unless a guest is playing, and
  waits for the file. Tried for real from the boot state: MPD restarted while
  B was `ro`, so its view `ro`; then the script with a no-op command -- MPD
  restarted, its view `rw`, update 15 s, the index saved (729,238 bytes), B
  `ro` again, player and MPD active.

**`[LOG-LIBW-470]` 2026-12-13: `bose` given the hub's artist folders, its
loose files placed.** At the maintainer's word, the player playing. Said
before acting: Pi on trixie, an **overlay root** `[IMPL-BOS-185]`, written to
nowhere; the music and catalogue on their own ext4 partition, `/srv/library`,
which minds case and, unlike `lp3-wifi`'s, is mounted **read-only**; the
catalogue a rollback journal; the listener and the tools on f2fs. 7,449 rows,
every one on disk as spelled.
- **How:** both passes in one detached script, as on `lrhtpc` `[LOG-LIBW-450]`,
  the tools at `fc9ecc7` by `git archive`, the suites passed there. The
  partition was opened by `lempi-btctl library-rw on` and closed by `off`,
  as star sync does `[SPEC-NSH-080]`, from a trap that runs however
  the script ends, and only once the catalogue was read to be a rollback
  journal still `[BOS-RUN-092]`. 28 minutes.
- **What changed:** 107 folders renamed, 15 made, 134 entries moved, 35
  emptied folders removed, 2,027 rows; then 9 folders made and the 86 loose
  files moved, 86 rows. 401 top-level folders became 385.
- **Read on the node afterwards:** each pass VERIFIED -- 9,912 files and
  67,449,348,453 bytes before and after, the moved files hashed alike. The
  partition `ro` again, the catalogue a rollback journal, `quick_check` ok.
  `check_names` CLEAN; a second plan, 0 operations; against the hub, no audio
  loose, 7,168 files in the same place, the rest in another album folder (264)
  or file name (17), the pattern §2 item 19 describes. `relink` 7,449 matched, none missing or
  corrupt, and §2 item 22's 9 duplicates. The queue's 5 files on disk; no
  file check failed since the run began. **The overlay:** with `sudo`, the
  upper layer holds 68 files, one written since the run began (chrony's
  drift), none under `home/pi`, `srv/library` or `var/lempi`. Without `sudo`
  the same `find` read nothing and said 0, which looks the same as clean.
- **MPD:** asked to reindex while the partition was open; it did, and could
  not save (§2 item 23).
- **Backups:** `/srv/library/artist-folders-backups/pre-artist-folders-20261214T031156Z/`
  and `...T033308Z/` on the node, 1.7 GB each. They go 2027-01-13.

**`[LOG-LIBW-460]` 2026-12-13: the tablet given the hub's artist folders.** At
the maintainer's word. Said before acting: the Galaxy tablet (`SM-X230`), its
music on a 465 GB exFAT card through Android's FUSE, which ignores case;
7,452 files, its whole-library fill finished 2026-12-11 (137 of 137); Lempi's
catalogue in the app's private storage, which Termux cannot reach, so no
`run-as` and no catalogue to rewrite.
- **How, a third way** besides the two `[SPEC-PNM-940]` named: every file on
  the card hashed (SHA-256, 16 min); each matched by its bytes to a hub row --
  all 7,452 did, each to the hub's own `sha256`, none needing the delivered
  record -- and the one hub row with no file is §2 item 21's. A **stand-in
  catalogue** built from that: the hub's, through the backup API, each path
  set to where those bytes lie on the card. Then the tools by `git archive`,
  `python` installed in Termux (`pkg`, which brought `clang`), the suites
  passed there, and `plan` and `commit` as on a node, detached under a
  Termux wake lock.
- **A stop on the way:** the first plan said 0 operations, every folder
  "uncatalogued". Git Bash had rewritten the builder's `/storage/...`
  argument to `C:/Program Files/Git/storage/...` (CLAUDE.md §7); the
  prefix was set right on the tablet in one statement, and the next plan
  matched all 7,452.
- **What changed:** 109 folders renamed, 15 made, 105 entries moved, 36
  emptied folders removed; 2,006 files moved and 41 respelled by case:
  `Bob Dylan` into `Dylan, Bob`, `Roger Waters` into `Waters, Roger`,
  `10,000_Maniacs` into `10,000 Maniacs`, as on the hub.
- **Read on the card afterwards:** VERIFIED -- 7,452 files and
  66,382,064,646 bytes before and after, every file where the plan put it,
  the 2,006 moved files hashed alike. Against the hub, file by file, all
  7,452 in the same place; a second plan, 0 operations; `check_names` CLEAN.
- **Lempi's own catalogue** is not written by any of this. Its player scan
  rebinds a moved file by byte hash `[REQ-AND-260]`, at its next start (§2
  item 20). A later bundle keeps the path the tablet holds.
- **Backup:** the stand-in and the journal, `lempi-af/data/backups/pre-artist-folders-20261213T211013Z/`
  in Termux's home, 1.5 GB. `undo` there would move the card back. It goes
  2027-01-12.

**`[LOG-LIBW-450]` 2026-12-13: 86 loose files put where the hub keeps them, on
four nodes; and `lrhtpc` given the artist folders.** At the maintainer's word.
- **Why they were loose:** on 2026-11-24 the console's export-missing job sent
  the evening's seven CD rips and the stellarmusic local edition to five
  nodes, and all 134 entries of each bundle carried a bare file name. The
  console's `--root` ended in an invisible carriage return (2026-11-20 to
  12-01, fixed in `678d741`) and matched no file, and `bundle_path` fell back
  to the bare name without a word. Read from the bundles kept in `out/`.
- **So it does not recur** (`2c6b148`): the export refuses, before copying,
  audio under no `--root` given `[SPEC-PNM-047]`; `check_names` reports a
  catalogued file loose in the music folder.
- **The correction** `[SPEC-PNM-125]`: `hub-map` on the hub, then on each node
  `plan --hub-layout`: each loose catalogued file into the hub's folders for
  the same audio, 95 operations (9 folders made, 86 moves) and 86 rows, the
  same plan on every node. Run detached on `smartboardpc`, `lempi02w` and
  `lp3-wifi` together; each VERIFIED, file for file and byte for byte.
- **`lrhtpc`** (x86, plain ext4, Kodi's music library found empty): both
  passes in one detached script, the second only after the first verified.
  402 top-level folders became 384; 2,027 then 86 files moved; each VERIFIED.
- **Read on each node afterwards:** `check_names` CLEAN, `lp3-wifi`'s Cure
  covers excepted; a second plan, 0 operations; `relink` 7,449 matched,
  none missing or corrupt; against the hub, no audio loose, and every other
  difference one of spelling only (§2 item 19). On `lp3-wifi` nothing exists
  in the overlay under `home/pi`, `srv/library` or `var/lempi`.
- **Backups**, each beside that node's earlier ones, go 2027-01-12.

The hub's own artist folders, 2026-12-12 and 2026-12-13, and the runs on
`smartboardpc`, `lempi02w` and `lp3-wifi` (`[LOG-LIBW-360]` to
`[LOG-LIBW-440]`), are in [LOG019](LOG019-library-work-to-2026-12-13.md).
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
