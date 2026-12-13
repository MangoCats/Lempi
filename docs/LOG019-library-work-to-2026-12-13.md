# LOG019: Library Work, to 2026-12-13

**Experiment Record — closed, continued in LOG014 · split from it 2026-12-13**

The entries of 2026-12-12 and 2026-12-13 about the hub's own folders, from
[LOG014](LOG014-library-work.md): *MTV Unplugged* merged, every artist given
one folder, and `Fagen, Donald` flattened. Moved here by its own rule when it
neared 250 lines `[LOG-LIBW-040]`, and unchanged. What is still open, and
every entry since -- the nodes' runs among them -- is there; those of
2026-11-16 to 2026-11-25 are in [LOG018](LOG018-library-work-to-2026-11-25.md),
and those before in [LOG017](LOG017-library-work-to-2026-11-15.md),
[LOG016](LOG016-library-work-to-2026-11-12.md) and
[LOG015](LOG015-library-work-to-2026-11-08.md).

> **Related:** [LOG014](LOG014-library-work.md) for how an entry is written
> and what is open · [SPEC089](spec/SPEC089-names-every-file-system-holds.md)
> for the rule these entries applied

---

## 1. Entries, newest first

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
