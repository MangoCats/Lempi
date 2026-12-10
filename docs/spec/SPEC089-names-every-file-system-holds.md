# SPEC089: Names Every File System Holds

**Design Specification — Tier 2 · proposed 2026-12-09, not yet built**

Lempi's music crosses file systems that disagree about names. Windows and a phone's card hold `Alice In Chains` and `Alice in Chains` as one folder; a Pi and Android's own staging hold them as two. This spec gives every music path one spelling per folder, made where names are made, recorded as the disk holds it, adopted where music lands, and checked everywhere it travels. It also specifies the one-time migration of what is already stored.

> **Related:** [SPEC063](SPEC063-album-names-held-short.md) `[SPEC-NAM-030]` (names the computer cannot hold) · [SPEC088](SPEC088-whole-library-members.md) (where it was found) · [SPEC012](SPEC012-library-relink.md) (paths bound across hosts) · [SPEC046](SPEC046-star-sync.md) · [REQ007](REQ007-android.md) `[REQ-AND-212]`

---

## 1. What went wrong, measured

**`[SPEC-PNM-001]` One folder, two spellings, one file lost on the way to a card.** On 2026-12-09 the hub sent the tablet its whole library `[SPEC-WLM-040]`:

- **On the hub.** *Greatest Hits*, one file, was catalogued on 2026-08-09 under `Alice In Chains\`. *Jar of Flies* came on 2026-11-10, most likely by the CD import (its `Artist\Album (Year)` shape), as `Alice in Chains\Jar of Flies (1994)\…`. Windows filed it inside the existing folder, and the catalogue kept the spelling it had asked for. One folder on disk, two spellings in the catalogue.
- **On the tablet.** The bundle unpacked into Android's case-sensitive staging as two folders. Placing onto the exFAT card, which is case-insensitive, put the seven *Jar of Flies* files under `Alice in Chains/`. *Greatest Hits* was not placed.
- **The hub's record.** The hub counted it delivered anyway. It would never have been sent again.
- **Scope.** Measured across the hub's 7,452 catalogued paths: this is the only folder spelled two ways. All 7,452 are in NFC; 7 differ from the disk's spelling, and none is missing. The fleet's nodes are not yet measured. A Pi that received both spellings by `send_bundle` holds them as two real folders.

The mechanism is general: **a writer composed a name, the file system resolved it to something else, and the catalogue kept the composition.**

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

## 4. The safety net

Four places, so a name is right when made, recorded as it is, adopted where it lands, and checked where it travels.

**`[SPEC-PNM-020]` Composing a path adopts the spelling already there.** `portable_names.place(root, parts)` is used by every writer that names a destination from tags or MusicBrainz: the CD import, induction (`pending.induct`), `ingest_folder`, the local edition (`/finish`), and retiring. For each part, in order, it:

1. cleans it `[SPEC-PNM-015]` and normalizes it to NFC `[SPEC-PNM-012]`;
2. lists the parent folder, if it exists, and looks for an entry whose fold equals the part's;
3. **uses that entry's spelling if there is one.** The first spelling a folder was given is the one it keeps. Otherwise it uses the cleaned part.

*Jar of Flies* would have gone into `Alice In Chains\` under that spelling. An album folder named for a different release still gets its own folder: only names equal under the fold are joined.

**`[SPEC-PNM-030]` The catalogue records what the disk holds, not what was asked.** After a file is written or moved, its path is read back from the file system, component by component, by listing each parent folder. Asking the OS for the path is not enough: on Windows that echoes the spelling asked for. A writer that cannot read it back refuses to catalogue the file, and says so `[GDE-DEP-060]`.

**`[SPEC-PNM-040]` Where music lands, the importer adopts the spelling there.** `lempi_core::bundle::place` resolves each part of a bundle's path against the destination folder the same way `[SPEC-PNM-020]`, before it writes:

- on a card, a bundle bringing `Alice In Chains/x.mp3` to a card that has `Alice in Chains/` places `x.mp3` there;
- the catalogue on the device records the device's spelling `[SPEC-PNM-030]`;
- "placed in an existing folder spelled differently" is counted in the import summary, as a line, not a failure.

This alone would have placed *Greatest Hits*. It is needed even once the hub is clean: a device's existing folders, and the order bundles arrive in, are its own. Each host keeps one spelling of its own; hosts need not agree with each other.

**`[SPEC-PNM-045]` A bundle never carries two spellings of one folder.** `export_bundle.py` folds every `bundle_path` and refuses a bundle in which two spellings meet, naming them. With the catalogue clean `[SPEC-PNM-075]` none can. So a refusal means the catalogue has drifted, and the check `[SPEC-PNM-050]` will say where. Speakers' bundles (`send_bundle.py`) and members' (`member_bundles.py`) go through it alike.

**`[SPEC-PNM-050]` The check: a new tool, `check_names`, read-only, on any host's pair.** It reports three things, each by name:

- **catalogue folds:** two spellings of one folder among the catalogue's paths;
- **catalogue against disk:** a path whose spelling differs from what the file system lists, or which is missing;
- **disk siblings:** two entries in one music folder equal under the fold. Only a case-sensitive host can hold them, and they are what breaks a card.

It runs:
- in the console at start and daily, with its result on the System page;
- before every export, which it blocks on a catalogue fold;
- before a star-sync run is promoted, on the hub and on every node's snapshot `[SPEC-STAR-*]`;
- at the end of every ingest.

A check that cannot run, with no library or the disk unreadable, says so as a failure, never as a clean result `[GDE-DEP-060]`.

**`[SPEC-PNM-055]` A member's report names what it did not place.** The member's word that it imported a bundle `[REQ-AND-235]` lists by `audio_md5` every file it did not place. The hub leaves those out of what it counts as held, so they are offered again. Until this, a file refused on the device was recorded as delivered and never resent `[SPEC-PNM-001]`. This belongs to SPEC088's channel. It is here because it is the last line of the net: whatever the cause, a file not placed is not forgotten.

## 5. Migrating what is stored

**`[SPEC-PNM-060]` Audit first, on each host, before anything changes.** `check_names --report` on the hub and on every node, over ssh as star sync reaches them, writes what it finds to a report. Nothing is written to any catalogue or disk until a person has read the reports `[GOV002]`.

**`[SPEC-PNM-065]` The standard spelling of a folder is chosen by rule, and shown before it is applied.** For each set of spellings equal under the fold, in this order:

1. **the spelling on the hub's disk.** Windows holds exactly one, and it is the oldest: `Alice In Chains`;
2. on a node holding two real folders, **the spelling the hub chose**, so a node converges on the hub's;
3. where the hub has none, **the spelling with the most files**, then the earliest `first_seen`.

The maintainer's leave, 2026-12-09: folders distinct only by case may be merged automatically, and standardized on one of their spellings.

**`[SPEC-PNM-070]` On a case-sensitive host, the folders are merged on disk.** Every entry of each other spelling moves into the standard folder:

- **a name only in one:** moved;
- **the same name in both, same bytes** (SHA-256): one copy kept, the other removed, and every catalogue row pointed at the one kept;
- **the same name in both, different bytes:** both kept, the incoming renamed ` (2)` before its extension, and listed in the report for a person.

Moves are all or nothing per folder, as `[SPEC-NAM-050]`'s are: one that fails part-way puts back what it moved. On Windows and on a card nothing moves. There is one folder already, and only the catalogue is wrong.

**`[SPEC-PNM-075]` The catalogue is rewritten in one transaction, with a backup first.**
- **What is rewritten:** `files.path` in the library, and `file_checks.path` in the listener, which is keyed by `audio_md5` and holds the path only to show it.
- **What is not:** the console's `jobs.target` is a history of what was run, and stays as it was written.
- **How:** the pair is backed up beside it first, with the backup and its expiry entered in LOG014, as all library work is.
- **Verified:** the check is run again, and the migration is done only when it reports nothing.

**`[SPEC-PNM-080]` The fleet, in order.**
1. **The hub:** catalogue only, 7 rows on 2026-12-09.
2. **Each node, from its own audit:** disk merges where it holds two folders, then its catalogue. A node's paths are its own, as its files are, so each is migrated against its own disk. Star sync merges no paths: `file_checks` is `LOCAL`, and a node's catalogue rows are bound by identity, not by path `[SPEC012]`.
3. **Members** (phones, the tablet) need no migration once `[SPEC-PNM-040]` is in their build. Each keeps the spelling it holds.
4. **The one file not placed** on the tablet is released from its delivered record by `[SPEC-PNM-055]`'s mechanism, or by hand before it. It is then sent again.

## 6. What it does not change

**`[SPEC-PNM-090]` Only file-system names.** An artist's name, as tagged and as MusicBrainz has it, is untouched. Lempi shows "Alice in Chains" if the tags say so, whatever the folder is called. This is `[SPEC-NAM-060]`'s rule: the name a file system needs is not the name a person reads.

## 7. Open

**`[SPEC-PNM-900]` Not built.** To build, in order:
1. the module, with the fold table (`[SPEC-PNM-010]`..`[SPEC-PNM-015]`);
2. the check `[SPEC-PNM-050]`, and the audit of the hub and each node `[SPEC-PNM-060]`;
3. the migration, after a person has read the reports;
4. the composers and the read-back `[SPEC-PNM-020]` `[SPEC-PNM-030]`;
5. the importer `[SPEC-PNM-040]` and the export's refusal `[SPEC-PNM-045]`;
6. the member's report `[SPEC-PNM-055]`, which needs an app build.

Steps 4 and 5 hold the hub and members to the rule from then on. Steps 1 to 3 clean what exists.

**`[SPEC-PNM-910]` Whether `/storage/emulated` lists a folder in the spelling it was created with**, or as MediaProvider stores it, is unmeasured. `[SPEC-PNM-040]` reads the listing either way.

---

**Traceability:** `[SPEC-PNM-001..910]` · cites `[REQ-AND-212]`, `[REQ-AND-235]` · footer added 2026-12-10 from the document's own tags
