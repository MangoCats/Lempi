# LOG018: Library Work, to 2026-11-25

**Experiment Record — closed, continued in LOG014 · split from it 2026-12-13**

The entries of 2026-11-16 to 2026-11-25 from [LOG014](LOG014-library-work.md),
moved here by its own rule when it neared 250 lines `[LOG-LIBW-040]`, and
unchanged. What is still open, and the newest entries, are there; the hub's
artist folders of 2026-12-12 and 2026-12-13 are in
[LOG019](LOG019-library-work-to-2026-12-13.md); those of
2026-11-14 and 2026-11-15 are in [LOG017](LOG017-library-work-to-2026-11-15.md),
and those before in [LOG016](LOG016-library-work-to-2026-11-12.md) and
[LOG015](LOG015-library-work-to-2026-11-08.md).

> **Related:** [LOG014](LOG014-library-work.md) for how an entry is written
> and what is open · [data/README.md](../data/README.md) for where each copy
> of the pair lives

---

## 1. Entries, newest first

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

---

**Traceability:** an Experiment Record per [GOV001](GOV001-document-hygiene.md);
nothing here is a requirement. Each entry traces to the tag of the tool or
rule it applied.
