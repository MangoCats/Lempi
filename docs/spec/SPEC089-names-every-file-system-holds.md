# SPEC089: Names Every File System Holds

**Design Specification — Tier 2 · proposed 2026-12-09, artist folders added 2026-12-12, partly built `[SPEC-PNM-900]`**

Lempi's music crosses file systems that disagree about names. Windows and a phone's card hold `Alice In Chains` and `Alice in Chains` as one folder; a Pi and Android's own staging hold them as two. This spec gives every music path one spelling per folder, made where names are made, recorded as the disk holds it, adopted where music lands, and checked everywhere it travels. Since 2026-12-12 it also gives each artist one folder, named from the artist's MusicBrainz sort name, so that no artist is filed under several spellings. It also specifies the one-time migration of what is already stored.

> **Related:** [SPEC063](SPEC063-album-names-held-short.md) `[SPEC-NAM-030]` (names the computer cannot hold) · [SPEC088](SPEC088-whole-library-members.md) (where it was found) · [SPEC012](SPEC012-library-relink.md) (paths bound across hosts) · [SPEC046](SPEC046-star-sync.md) · [SPEC082](SPEC082-asking-musicbrainz.md) · [REQ007](REQ007-android.md) `[REQ-AND-212]` · [LOG014](../LOG014-library-work.md) `[LOG-LIBW-360]`

---

## 1. What went wrong, measured

**`[SPEC-PNM-001]` One folder, two spellings, one file lost on the way to a card.** On 2026-12-09 the hub sent the tablet its whole library `[SPEC-WLM-040]`:

- **On the hub.** *Greatest Hits*, one file, was catalogued on 2026-08-09 under `Alice In Chains\`. *Jar of Flies* came on 2026-11-10, most likely by the CD import (its `Artist\Album (Year)` shape), as `Alice in Chains\Jar of Flies (1994)\…`. Windows filed it inside the existing folder, and the catalogue kept the spelling it had asked for. One folder on disk, two spellings in the catalogue.
- **On the tablet.** The bundle unpacked into Android's case-sensitive staging as two folders. Placing onto the exFAT card, which is case-insensitive, put the seven *Jar of Flies* files under `Alice in Chains/`. *Greatest Hits* was not placed.
- **The hub's record.** The hub counted it delivered anyway. It would never have been sent again.
- **Scope.** Measured across the hub's 7,452 catalogued paths: this is the only folder spelled two ways. All 7,452 are in NFC; 7 differ from the disk's spelling, and none is missing. The fleet's nodes are not yet measured. A Pi that received both spellings by `send_bundle` holds them as two real folders.

The mechanism is general: **a writer composed a name, the file system resolved it to something else, and the catalogue kept the composition.**

**`[SPEC-PNM-002]` One artist, several folders.** A scan of the hub's music folder on 2026-12-12 found 24 artists filed under two to four top-level folders, by spellings the fold `[SPEC-PNM-010]` does not join: `-` or `_` for `/` (`AC-DC`, `AC_DC`), a leading article (`Beatles`, `The Beatles`), name order (`Dylan, Bob`, `Bob Dylan`), `&` or `and`, and apostrophes (`Guns 'n Roses`, `Guns N’ Roses`). Tom Petty had four. Grouping folders by the artist the catalogue credits found 32 such groups: the 24, and misspellings no comparison of names could join (`Vega, Susan` beside `Suzanne Vega`). An older layout filed artists `Last, First`, often with `_` for spaces; later imports wrote `First Last`. Nothing fails on Windows, but each split is a second folder on every node and card the music is sent to. The cure is not a looser fold but a name computed from who the artist is `[SPEC-PNM-100]`.

## 2. Where Lempi's files live

**`[SPEC-PNM-005]` Every rule here assumes the least forgiving of these.**

| where | file system | case | forbids |
| :--- | :--- | :--- | :--- |
| the hub (Windows) | NTFS | insensitive, preserving | `<>:"/\|?*`, controls, trailing dot or space, `CON` `PRN` `AUX` `NUL` `COM1-9` `LPT1-9` |
| a Pi (bose, lempi02w, …) | ext4 | **sensitive** | `/` and NUL only |
| Android staging (`cacheDir`) | f2fs or ext4 | **sensitive** | `/` and NUL only |
| Android shared storage, `/storage/emulated` | FUSE over `/data/media` | insensitive | Windows' set, as MediaProvider enforces |
| a phone's or tablet's card, a USB stick | exFAT or FAT32 | insensitive | Windows' set |
| a Mac, should one join | APFS | insensitive by default, and NFD-tolerant | `:` |

A name is **portable** when every row above holds it as the same, single name.

## 3. The rule

**`[SPEC-PNM-010]` Within one folder, no two names are equal under the fold. Within the catalogue, each folder has one spelling.**

- **The fold.** `fold(name)` is the name in Unicode NFC, then lower-cased character by character: Python `str.lower`, Rust `char::to_lowercase`. NTFS and exFAT compare by a simple upper-case table, not full case folding: `ß` and `ss` are two names there. So the fold copies what they do, not Unicode's `casefold`.
- **One spelling.** For every folder prefix in the catalogue, every path through it spells it the same way, byte for byte.
- **One fold, written once.** In a new Python module, `portable_names`, and its Rust twin, `lempi_core::names`. Both are tested against one table of cases, `fixtures/names/fold.tsv`, so they cannot drift `[GDE-CLI-100]`.

**`[SPEC-PNM-012]` Names are stored in NFC.** A name arriving in NFD, as a Mac writes it, is normalized when it is composed `[SPEC-PNM-020]`. NFD and NFC spellings of one name are two names on ext4 and one on APFS, the same hazard as case. Measured 2026-12-09: the catalogue is all NFC already.

**`[SPEC-PNM-015]` One cleaner for characters, in the same module.** It holds:
- Windows' forbidden set and control characters, each replaced by `_`;
- no trailing dot or space;
- the reserved device names, with or without an extension, prefixed `_` (`NUL.mp3` becomes `_NUL.mp3`).

It replaces `ingest_cd.safe_name` and `pending.safe`. Each of those carries its own copy of the forbidden set, and neither knew the reserved names. Lengths stay `[SPEC-NAM-030]`'s.

## 4. One folder per artist

**`[SPEC-PNM-100]` An artist's folder is named from the artist's MusicBrainz sort name.** The maintainer's preference, 2026-12-12: the old `Last, First` pattern, as MusicBrainz gives it (`Dylan, Bob`, `Who, The`). Music lies at `<artist>/<album>/<file>`, and the artist part is computed, never typed: the album's artist `[SPEC-PNM-105]`, by sort name `[SPEC-PNM-110]`, cleaned `[SPEC-PNM-015]` and in NFC `[SPEC-PNM-012]`. So `AC/DC` is filed `AC_DC`, and `R.E.M.` as `R.E.M`.

**`[SPEC-PNM-105]` An album's artist comes from the catalogue's credits, album by album, never from a file's tags.** An album is a folder holding audio; a file loose in an artist's folder is an album of one, and its sidecars (the same stem: `.cue`, `.log`) go with it. In order:

1. **Various Artists**, when it holds more than one file and more than half were taken from a release credited to Various Artists (`file_releases`). One track from a soundtrack is its own artist's song.
2. **The artist credited on at least 80% of its credited files.** A file's artist is its one passage's highest-weighted credit; a file holding a whole album or a mix is the artist of 80% of its album passages, or no one's. A recording credited to two artists equally, as a duet is, counts for the one credited on more files in the library: the catalogue keeps a credit's weight but not its order (maintainer, 2026-12-12).
3. **Otherwise it stays with its folder**, and the check reports it: a mixed album, or one with no file credited. It goes where its folder goes. A folder holding no album that is any one artist's goes to the artist whose folder name has exactly its words, in any order (`Roger Waters` to `Waters, Roger`), and otherwise stays as it is.

A top-level folder already named for an artist whose albums it holds stays that artist's, however many guests' albums lie beside them. An artist's folder nested inside another's, or inside the artist's own, is emptied into the artist's own folder, and what lies loose in it goes too. It is known by its name, the artist's words in any order (`Donald Fagen` for `Fagen, Donald`), and by holding at least one album folder, disc folders aside: a folder of tracks named for its artist is a self-titled album, and moves whole. Its loose files do not decide it, since a whole album in one file with its CUE sheet lies loose in many an artist's folder (2026-12-13, `[LOG-LIBW-380]`).

A solo record or side project goes to its own artist, out of the band's folder: Donald Fagen's records leave `Steely Dan`, *Bella Donna* leaves `Fleetwood Mac` (maintainer, 2026-12-12).

By album, because a majority over a whole artist folder files a band under a guest: measured that way, `Doors, The` came out as Jim Morrison, and a cast recording's folder as one of its singers. Each refinement above was found reading the hub's plan of 2026-12-12: *Tranceport*, a DJ mix in one file, credited Paul van Dyk on 2 of its 12 tracks; Pharrell's *Happy*, from a soundtrack, made his folder a compilation's. By credits, because tags can lie: 54 files in five *Greatest Hits* folders carry Heart's artist and titles in their own tags, while the catalogue credits each to its real recording.

Measured on the hub 2026-12-12, of 926 album folders: 823 stay with the artist whose folder holds them, 19 go to another artist's, 67 to Various Artists, and 17 stay where they are, 13 mixed and 4 uncredited. Those counts are before the kept folder `[SPEC-PNM-120]` is set aside.

**`[SPEC-PNM-110]` A sort name counts only as MusicBrainz gave it.** Most of the catalogue's `artists.sort_name` did not come from there: 518 of 1,431 rows hold a real MBID from another source, 465 of them inherited from mulib, which wrote sort keys of its own. It has `Ten Thousand Maniacs`, `Thirty Eight Special`, `Ac Dc` and `Guns N Roses`; MusicBrainz names those artists `10,000 Maniacs`, `38 Special`, `AC/DC` and `Guns N’ Roses`. So:
- each artist with a real MBID is read from its MusicBrainz artist record once, through the machine-wide pace `[SPEC082]`: about ten minutes for the 518;
- what it gives is stored in a table of its own, `artist_names` (`mbid`, `sort_name`, `disambiguation`, `area`, `folder`, `read_at`), leaving `artists` as it is (maintainer, 2026-12-12). The table is in a database of its own beside the pair, `data/artist_names.db`, because star sync merges every table the catalogue holds. The writers find it by `LEMPI_ARTIST_NAMES`, which the console sets. No folder is named from a sort name that table does not hold;
- an artist with no MusicBrainz identity, a local edition's (`Mangocats`) or a `local:` row, is filed under its name as the catalogue holds it.

How `artist_names` reaches the nodes is open `[SPEC-PNM-935]`.

**`[SPEC-PNM-115]` Two artists, one folder name: the disambiguation.** Distinct MusicBrainz artists can share a sort name: measured, two John Williams, credited on 15 files and 1. Their folders are told apart once, and the result is kept:

1. **Group** every artist the library credits by the fold of its cleaned sort name `[SPEC-PNM-010]`. A group of one needs nothing.
2. **Merge `local:` rows first.** A `local:` artist whose name and sort name equal exactly one MusicBrainz artist's in the group is that artist, and is filed with it: Bob Dylan has one of each, on 12 files and 42. A `local:` row matching two is not guessed at: the check reports it, and its albums stay where they are.
3. **One keeps the bare name**, in order: the artist already recorded in `artist_names.folder` under it; else the one whose albums are already in a folder of that name on the hub's disk; else the one credited on more files; else the earlier `first_seen`.
4. **Each other is filed `<sort name> (<disambiguation>)`**, with MusicBrainz's `disambiguation` text from the artist record `[SPEC-PNM-110]`, cleaned `[SPEC-PNM-015]`. Where MusicBrainz has none, its `area` stands in, and where it has neither, the first eight characters of its MBID: never nothing, so two artists never fall back to one folder.
5. **The result is written to `artist_names.folder`**, and stands. A later change in file counts does not move an artist out of a name it holds; only a person clearing the row does.

The check reports every group of more than one, with each artist's folder, so a disambiguation is never silent `[GDE-DEP-060]`.

**`[SPEC-PNM-120]` Only the artist folder is computed, and one folder is kept.** An album folder and a file keep their names, apart from cleaning and adopting a spelling already there `[SPEC-PNM-020]` `[SPEC-PNM-945]`. Album folders keep the three styles they arrived in (`Title (Year)`, `Under_scored`, and others), and a file loose in an artist's folder stays loose there, moving with its album of one (maintainer, 2026-12-12). Measured 2026-12-12: of 7,453 catalogued files, 7,078 lie at `<artist>/<album>/<file>`, 338 loose in an artist's folder, and 37 one level deeper, all of them *Bella Donna* inside `Fleetwood Mac`, which `[SPEC-PNM-105]` moves to its own artist. A top-level folder a person made as a category is not an artist. Its albums go where `[SPEC-PNM-105]` sends them, as `Various` (107 files) does, unless the folder is on the kept list, `fixtures/names/kept.txt`. One is, by the maintainer's word of 2026-12-12: `Children's` (135 files). A kept folder is not emptied, and no album moves into it. A top-level folder whose name starts `_` is the system's, kept without being listed: `_Rips` is the CD import's inbox, `_Retired` the files a merge retired.

**`[SPEC-PNM-125]` A catalogued file loose in the music folder goes where the hub keeps it.** It is in no artist's folder, so the artist rule does not move it. On a node, the hub's own place for the same audio, by `audio_md5`, is the answer: `artist_folders.py hub-map` writes the hub's, and `plan --hub-layout` moves each loose file into those folders, making any missing, keeping its own file name. It runs only once the artist plan has nothing left to do there, so the folders it lands in are the ones on disk. A file the hub keeps in no folder, or whose folder clashes with another spelling on a disk that minds case, stays, and is said. Files that are not music -- the 2025 scripts and reports copied with the first library, an old `wkmp.db` -- are not catalogued, and are left.

## 5. The safety net

Four places, so a name is right when made, recorded as it is, adopted where it lands, and checked where it travels.

**`[SPEC-PNM-020]` Composing a path adopts the spelling already there.** `portable_names.place(root, parts)` is used by every writer that names a destination from tags or MusicBrainz: the CD import, induction (`pending.induct`), `ingest_folder`, the local edition (`/finish`), and retiring. For each part, in order, it:

1. cleans it `[SPEC-PNM-015]` and normalizes it to NFC `[SPEC-PNM-012]`;
2. lists the parent folder, if it exists, and looks for an entry whose fold equals the part's;
3. **uses that entry's spelling if there is one.** The first spelling a folder was given is the one it keeps. Otherwise it uses the cleaned part.

*Jar of Flies* would have gone into `Alice In Chains\` under that spelling. An album folder named for a different release still gets its own folder: only names equal under the fold are joined. **The artist part is computed, not adopted** `[SPEC-PNM-100]`, by every writer that knows the album's artist; only a writer that does not, filing unidentified files, adopts it as it does the rest.

**`[SPEC-PNM-030]` The catalogue records what the disk holds, not what was asked.** After a file is written or moved, its path is read back from the file system, component by component, by listing each parent folder. Asking the OS for the path is not enough: on Windows that echoes the spelling asked for. A writer that cannot read it back refuses to catalogue the file, and says so `[GDE-DEP-060]`.

**`[SPEC-PNM-040]` Where music lands, the importer adopts the spelling there.** `lempi_core::bundle::place` resolves each part of a bundle's path against the destination folder the same way `[SPEC-PNM-020]`, before it writes:

- on a card, a bundle bringing `Alice In Chains/x.mp3` to a card that has `Alice in Chains/` places `x.mp3` there;
- the catalogue on the device records the device's spelling `[SPEC-PNM-030]`;
- "placed in an existing folder spelled differently" is counted in the import summary, as a line, not a failure.

This alone would have placed *Greatest Hits*. It is needed even once the hub is clean: a device's existing folders, and the order bundles arrive in, are its own. Each host keeps one spelling of its own; hosts need not agree with each other. It joins only names equal under the fold, so a host still holding `Bob Dylan/` when the hub sends `Dylan, Bob/` gets a second folder. That is accepted while the fleet waits for the hub `[SPEC-PNM-080]`: the host's own migration merges the two `[SPEC-PNM-070]`.

**`[SPEC-PNM-045]` A bundle never carries two spellings of one folder.** `export_bundle.py` folds every `bundle_path` and refuses a bundle in which two spellings meet, naming them, before a byte is copied. It refuses the same way a bundle with a file not on disk, which until 2026-12-13 it copied around and failed at the end. With the catalogue clean `[SPEC-PNM-075]` none can. So a refusal means the catalogue has drifted, and the check `[SPEC-PNM-050]` will say where. Speakers' bundles (`send_bundle.py`) and members' (`member_bundles.py`) go through it alike.

**`[SPEC-PNM-047]` A bundle never carries a file under its bare name.** A file's place in a bundle is its path below the music folder the export was given. A file under none given had, until 2026-12-13, its bare name instead, silently, and every receiver filed it loose in its music folder. So on 2026-11-24 the console's export of 86 new files sent every one bare to five nodes: its `--root` ended in an invisible carriage return, from 2026-11-20 to 12-01, and matched no file. `export_bundle.py` now refuses, before a byte is copied, an audio file under no music folder given, or any audio with none given at all, naming each. A payload sent without audio is not refused: it places nothing.

**`[SPEC-PNM-050]` The check: a new tool, `check_names`, read-only, on any host's pair.** It reports four things, each by name:

- **catalogue folds:** two spellings of one folder among the catalogue's paths;
- **catalogue against disk:** a path whose spelling differs from what the file system lists, or which is missing;
- **disk siblings:** two entries in one music folder equal under the fold. Only a case-sensitive host can hold them, and they are what breaks a card;
- **artist folders:** an album not under its artist's folder `[SPEC-PNM-105]`, an album left where it is and why, an artist named from a sort name MusicBrainz did not give `[SPEC-PNM-110]`, and a catalogued file loose in the music folder itself `[SPEC-PNM-125]`.

It runs, and **reports without stopping anything** (the maintainer's choice, 2026-12-13):
- in the console at start and daily, with its result on the System page, kept beside the pair as `names-check.json`;
- before every export, as one line of the export's log, from that kept result;
- in every star-sync round's `SUMMARY.md`, as one line, from the hub's kept result. Paths are no part of a round, so the check decides nothing there; checking each node's own disk waits for the fleet's turn and the Rust twin.

The one refusal is the export's own, of the bundle's files alone `[SPEC-PNM-045]`. Stopping exports or rounds on the whole check was weighed and declined: most findings cost a card nothing, and a gate on what a round does not carry would withhold its patches, as five dangling `id_checks` rows once did `[LOG-LIBW-300]`.

A check that cannot run, with no library or the disk unreadable, says so as a failure, never as a clean result `[GDE-DEP-060]`. A kept result older than two days is said to be stale.

**`[SPEC-PNM-055]` A member's report names what it did not place.** The member's word that it imported a bundle `[REQ-AND-235]` lists by `audio_md5` every file it did not place. The hub leaves those out of what it counts as held, so they are offered again. Until this, a file refused on the device was recorded as delivered and never resent `[SPEC-PNM-001]`. This belongs to SPEC088's channel. It is here because it is the last line of the net: whatever the cause, a file not placed is not forgotten.

## 6. Migrating what is stored

**`[SPEC-PNM-060]` Audit first, on each host, before anything changes.** `check_names --report` on the hub and on every node, over ssh as star sync reaches them, writes what it finds to a report. Nothing is written to any catalogue or disk until a person has read the reports `[GOV002]`.

**`[SPEC-PNM-065]` The standard spelling of a folder is chosen by rule, and shown before it is applied.** An artist's folder is named by `[SPEC-PNM-100]`. For any other set of spellings equal under the fold, in this order:

1. **the spelling on the hub's disk.** Windows holds exactly one, and it is the oldest;
2. on a node holding two real folders, **the spelling the hub chose**, so a node converges on the hub's;
3. where the hub has none, **the spelling with the most files**, then the earliest `first_seen`.

The maintainer's leave, 2026-12-09: folders distinct only by case may be merged automatically, and standardized on one of their spellings. *Alice in Chains* is now named by `[SPEC-PNM-100]`, not by this rule.

**`[SPEC-PNM-070]` Folders are merged on disk.** On a case-sensitive host this applies to every set of spellings; on every host, to an artist's folders. Every entry of each other folder moves into the standard one:

- **a name only in one:** moved;
- **the same name in both, same bytes** (SHA-256): one copy kept, the other removed, and every catalogue row pointed at the one kept. Both are hashed again the moment before the removal, which stops if they differ; `undo` makes the copy again from the one kept;
- **the same name in both, different bytes:** both kept, the incoming renamed ` (2)` before its extension, and listed in the report for a person;
- **two folders of one name:** not merged by the tool; the plan refuses, for a person.

Names are compared as the music folder's own file system compares them, measured on the folder, not inferred from the host: smartboardpc is Linux, and its music is on exFAT, which ignores case (2026-12-13).

Moves are all or nothing per folder, as `[SPEC-NAM-050]`'s are: one that fails part-way puts back what it moved. For case alone, nothing moves on Windows or a card: there is one folder already, and only the catalogue is wrong. Measured 2026-12-12: no two album folders meet in any of the hub's 32 artist merges.

**`[SPEC-PNM-075]` The catalogue is rewritten in one transaction, with a backup first.**
- **What is rewritten:** `files.path` in the library, and `file_checks.path` in the listener, which is keyed by `audio_md5` and holds the path only to show it.
- **What is not:** the console's `jobs.target` is a history of what was run, and stays as it was written.
- **How:** the pair is backed up beside it first, with the backup and its expiry entered in LOG014, as all library work is.
- **Verified:** the check is run again, and the migration is done only when it reports nothing it should have fixed.

**`[SPEC-PNM-080]` The fleet, in order.**
1. **The hub:** first the sort names `[SPEC-PNM-110]`, then the plan, shown to the maintainer before any move, then disk and catalogue, with the player stopped: a paused player holds its next track open, and Windows will not rename the folder around it. Done 2026-12-13 `[LOG-LIBW-370]`: 1,992 files moved, 406 top-level folders became 389, verified byte for byte.
2. **Nothing else, until the maintainer says the hub is done:** stable, complete, and organized as wanted (maintainer, 2026-12-12). Every node and member stays as it is until then.
3. **Each node, from its own audit:** disk moves and merges, then its catalogue. A node's paths are its own, as its files are, so each is migrated against its own disk. Star sync moves no paths: `file_checks` is `LOCAL`, and a node's catalogue rows are bound by identity, not by path `[SPEC012]`. A library partition mounted read-only, as `bose`'s is, is opened for the run by `lempi-btctl library-rw on` and closed by `off` however the run ends, once the catalogue is read to be a rollback journal still `[LOG-LIBW-470]`.
4. **Members** (phones, the tablet) need `[SPEC-PNM-040]` in their build for case. The tablet's card was given the artist folders 2026-12-13 `[LOG-LIBW-460]`; the phones' are open `[SPEC-PNM-940]`.
5. **The one file not placed** on the tablet is released from its delivered record by `[SPEC-PNM-055]`'s mechanism, or by hand before it. It is then sent again.

## 7. What it does not change

**`[SPEC-PNM-090]` Only file-system names.** An artist's name, as tagged and as MusicBrainz has it, is untouched, and so are the catalogue's credits. Lempi shows "Alice in Chains" if the tags say so, whatever the folder is called. This is `[SPEC-NAM-060]`'s rule: the name a file system needs is not the name a person reads.

## 8. Open

**`[SPEC-PNM-900]` Partly built, 2026-12-12, for the hub.** In order, with what stands:
1. the module, with the fold table and the artist rule (`[SPEC-PNM-010]`..`[SPEC-PNM-015]`, `[SPEC-PNM-100]`..`[SPEC-PNM-120]`): `portable_names.py` and `artist_folders.py`. The Rust twin, `lempi_core::names`, is not built; nothing in Rust composes a hub path yet;
2. the sort names read from MusicBrainz `[SPEC-PNM-110]`: `artist_folders.py names`;
3. the check `[SPEC-PNM-050]`: `check_names.py`; daily in the console and on its System page, and as a line in each export and star-sync round, since 2026-12-13. Not yet at the end of an ingest, nor on a node's own disk;
4. the migration: `artist_folders.py commit`, journaled, with `resume` and `undo`; run on the hub after a person has read its plan;
5. the composers `[SPEC-PNM-020]`: the CD import's proposed folder and its add, and induction. `ingest_folder`, `/finish` and retiring are not yet, nor the read-back `[SPEC-PNM-030]`;
6. the importer `[SPEC-PNM-040]`: not built. The export's refusal `[SPEC-PNM-045]`: built 2026-12-13;
7. the member's report `[SPEC-PNM-055]`, which needs an app build: not built.

Steps 5 and 6 hold the hub and members to the rule from then on. Steps 1 to 4 clean what exists.

**`[SPEC-PNM-910]` Whether `/storage/emulated` lists a folder in the spelling it was created with**, or as MediaProvider stores it, is unmeasured. `[SPEC-PNM-040]` reads the listing either way.

**`[SPEC-PNM-935]` How `artist_names` reaches the nodes.** Either star sync carries it as a catalogue table, or each node reads MusicBrainz itself. Not needed until the fleet's turn `[SPEC-PNM-080]`.

**`[SPEC-PNM-940]` A member's artist folders.** `[SPEC-PNM-040]` will not join `Bob Dylan/` and `Dylan, Bob/`. Either the app moves its own folders by the same rule, which needs an app build, or the member is sent its library again -- or, where a shell can write its music folder, as on the tablet `[LOG-LIBW-460]`: the folders moved by `artist_folders.py` against a stand-in catalogue, the hub's with each path set to where the same bytes lie, and the app's own scan rebinding each moved file by byte hash `[REQ-AND-260]`. The phones, reached only by `adb`, are open.

**`[SPEC-PNM-945]` File names stay as they were imported.** The maintainer's word, 2026-12-12: what is wanted is consistent folders, and a file keeps the name it arrived with. Some, from the older layout, use `_` for spaces and repeat the artist (`(Bob_Dylan)Greatest_Hits-01-Rainy_Day_Woman_#12_&_35.mp3`); newer ones read `01. Rotten Apple.mp3`. Nothing fails or splits because of it, and Lempi names tracks from the catalogue. No rule here renames a file, beyond cleaning `[SPEC-PNM-015]` and adopting a spelling already there `[SPEC-PNM-020]`.

**`[SPEC-PNM-950]` Audio not in the catalogue.** 25 files under the hub's music folder are not catalogued, most of them a folder of sound effects. The migration never moves one on its own account. One inside a folder that moves goes with it, as a cover image does, and the plan reports each.

---

**Traceability:** `[SPEC-PNM-001..950]` · cites `[REQ-AND-212]`, `[REQ-AND-235]` · footer added 2026-12-10 from the document's own tags
