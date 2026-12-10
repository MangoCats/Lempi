# SPEC056: CD Import, From Vipunen's Own Page

**Design Specification — Tier 2 · written 2026-09-29 · accepted 2026-09-29 (decisions in §10), built 2026-09-29, first albums added at the desk the same day · the ripper is CUERipper since that session, EAC the alternative `[SPEC-CDI-012]` · build plan in [IMPL018](../IMPL018-cd-import-page.md) · the guide it opens: [GUIDE037](../GUIDE037-ripping-a-cd.md)**

Bringing a CD into the library worked, but only for someone who reads
specifications and types command lines: rip in EAC with the right settings,
put the files in the folder the album will live in forever, then run
`ingest_cd.py` by hand. This makes it a page in Vipunen a person can use without
either -- and puts the how-to beside the controls it describes.

> **Related:** [SPEC025](SPEC025-cd-ripping.md) (ripping, as decided) · [SPEC027](SPEC027-cd-ripping-windows-automation.md) `[SPEC-RIP-088]` (person-assisted: Vipunen never drives EAC's window or the drive) · [SPEC028](SPEC028-cd-ripping-identification.md) (Disc ID, CD-TEXT, AcoustID) · [SPEC024](SPEC024-dao-segmentation-cascade.md) (album files with no track list) · [LOG005](../LOG005-cd-ripping-hardware-findings.md) (this desktop's drive and EAC)

---

## 1. The experience

**`[SPEC-CDI-010]` Put the disc in, press one button in the ripper, press one
in Vipunen.** After a one-time setup that Vipunen itself checks, a person inserts a
CD, presses **Go** in CUERipper (or chooses *Copy Image & Create CUE Sheet* in
EAC), and walks away. Vipunen
notices the finished rip on its own, says what it is and whether it ripped
cleanly, and offers **Add to library**. Nothing is typed: no paths, no command
lines, no release ids. Every step on the page has a **?** that opens the guide
at that step, in a panel beside the controls.

**`[SPEC-CDI-012]` CUERipper is the ripper; EAC is the alternative.** Decided at
the desk, 2026-09-29, after EAC 1.8 on the desktop closed itself every time it
opened a file window -- saving a rip, or browsing for a folder -- in burst and
secure mode alike, with Vipunen stopped, after a clean reinstall, and in every
Windows compatibility mode tried. Windows' own log has the same crash on
2026-09-03, the night of the first rip, so it predates this work
([LOG005](../LOG005-cd-ripping-hardware-findings.md) `[LOG-RIP-110]`). CUERipper (CUETools 2.2.6, GPL-2.0-or-later) ripped the same
disc cleanly at the first attempt, and writes what the flow already reads: one
image, a CUE sheet, and a log in EAC's own format -- `cd_toc.parse_eac_log`
read it unchanged. It also shows the drive's read offset from AccurateRip's list
of drives, where EAC has it typed by hand. Vipunen checks whichever is
installed, CUERipper first; nothing after the rip depends on which one ran.

**`[SPEC-CDI-015]` What stays as SPEC027 decided.** Vipunen still never touches
the optical drive or the ripper's window `[SPEC-RIP-088]`: EAC is GUI-only
`[LOG-RIP-060]`, and clicking it for the person proved fragile. What changes is
everything around that one click -- setting up, finding the rip, naming it,
filing it, and checking it.

## 2. One-time setup, checked rather than trusted

**`[SPEC-CDI-020]` An inbox, not a destination per disc.** The ripper is set once
to a single rip inbox (default: `_Rips` inside the music folder) -- CUERipper by
its output path, `%music%\_Rips\%artist% - %album%\%artist% - %album%.cue`, which
gives each rip a folder of its own there; EAC by *Use this directory*. Vipunen
moves each album to its permanent home when it is added (§5). So the person
never chooses a folder per disc, and a rip abandoned half-way never pollutes the
library.

**`[SPEC-CDI-025]` Vipunen reads the ripper's settings and ticks them off.** The
page shows each setting the flow depends on with a tick, or with one line saying
how to fix it and a **?** into the guide. CUERipper keeps its settings in a text
file, `settings.txt`, written when it closes -- in `%APPDATA%\CUERipper` when a
file named `user_profiles_enabled` sits beside the program, as it does in the
portable zip:

| Setting (as CUERipper names it) | Why | Checked by |
| :--- | :--- | :--- |
| the output path, into the inbox | rips land where Vipunen looks, one folder each | `PathFormat` |
| the mode slider on *Secure* | a verified read | `SecureMode` (0 Burst, 1 Secure, 2 Paranoid) |
| *image*, not tracks | one file and a CUE sheet, as §3 reads | `ComboImage` (0 image) |
| *EAC log style* (Options, Extraction) | Vipunen reads the log's EAC wording | `CreateEACLOG` (1 on) |

The key names are read from CUERipper 2.2.6's own binaries, and the slider's
values from the order of its own labels. The rest was read from the desk's
first `settings.txt`, 2026-10-01, written with *Secure* and *image* chosen:
`SecureMode=1`, `ComboImage=0`, and every switch as `1` or `0` -- not `True`,
which the first version of the check had assumed, showing a red cross on a log
style that was on.

EAC keeps its options in the registry (`HKCU\Software\AWSoftware\EACU`),
readable by any program:

| Setting (as EAC names it) | Why | Checked by |
| :--- | :--- | :--- |
| *Use this directory* = the inbox | rips land where Vipunen looks | `DirectoryUse`, `DirectorySpecification` |
| *Automatically write status report after extraction* | the log is the rip's verdict | `AutoSaveStatus` |
| *Append checksum to status report* | the log can be proven unedited | `AddChecksumLogFile` |
| *Create log files always in english language* | Vipunen reads the log's English | `CreateEnglishLogFile` |
| *Use CD-Text information in CUE sheet generation* | titles when MusicBrainz has none | `AddCDTextToCUESheet` |
| *Use AccurateRip with this drive* | per-track proof against others' rips | the drive's `UseAccurateRip` |
| *Secure mode*, read offset set | a verified read, aligned for AccurateRip | the drive's `ExtractionMode`, `SampleOffset` |

It **reads and never writes**: each ripper owns its settings and must be closed
to have them changed under it. The on/off values read unambiguously (`ff` on, `00` off,
measured 2026-09-29); the multi-valued ones -- the extraction mode, the offset
-- are shown for a person to confirm until each is calibrated against EAC 1.8
(IMPL018 Phase 2). On this desktop the check fails today on five counts: no
automatic log, no log checksum, no English log, the directory still
`C:\tmp\eac-test\` and not in use, and a read offset of 0 -- measured, not
assumed.

**`[SPEC-CDI-028]` Missing pieces are said plainly, not failed on.** No ripper
found, its settings not yet written, ffmpeg absent: each is a line on the page saying
what is missing and where to get it `[SPEC-RIP-024]`, `[SPEC-RIP-052]`.

## 3. Finding the rip

**`[SPEC-CDI-030]` Vipunen watches the inbox.** While the page is open it looks
every few seconds, and groups what it finds by CUE sheet: the `.cue`, the audio
file it names, and the log. A rip is **in progress** while its audio file is
growing or its log is absent, and **finished** once the log is written -- both
rippers write it last. Each rip becomes a card on the page.

**`[SPEC-CDI-035]` The card says whether the rip is good, in words.** From the
log: *every track accurately ripped* (AccurateRip matched), *ripped, not in
AccurateRip's database* (secure mode said it read cleanly; nothing to compare
against), or *track 7 had read errors* -- with what to do about it (clean the
disc, rip again with *Test & Copy*). EAC's own `CheckLog.exe` confirms the log's
checksum where one was written. A bad rip can still be added
`[SPEC-RIP-054]`; it is marked, never silently accepted.

## 4. Knowing what it is

**`[SPEC-CDI-040]` The preview is real and quick.** Opening a card looks the
disc up -- MusicBrainz Disc ID, then the CUE's CD-TEXT -- and shows the album
as it will be added: artist, title, year, cover, and the track list with titles
and times. Where MusicBrainz knows several editions, the person picks one here,
once, rather than later in the review queue. Nothing is encoded or written to
preview. Until 2026-09-29 the dry run did both: `ingest_cd.py` encoded the whole
MP3 and left it on disk before reporting (fixed that day, `997e35d`).

**`[SPEC-CDI-045]` Already in the library is said before anything is done.** A
disc whose Disc ID or chosen release the catalogue already holds is flagged on
its card, with the album it matches.

**`[SPEC-CDI-047]` A whole edition already held is added again only when asked.**
Decided 2026-10-01. When the disc resolves to one edition and every recording
the rip would add -- each track it has, for a tracks-mode rip -- is already in
the library, the preview says so and offers **Add it again anyway**; **Add**
stays off until it is ticked. The add refuses without it too, so a stale page
or a command line (`--allow-duplicate`) cannot slip one past, and it refuses
before anything is encoded or moved: the rip is left as it was. A partial
overlap -- a compilation sharing a few songs -- is said, never refused; the same
disc ripped again is a merge, [SPEC069](SPEC069-a-disc-ripped-again.md). Asking
for a second copy of an edition is not asking for the same file twice: an
encoded track whose audio hash the library already holds is still refused.

## 5. Adding it

**`[SPEC-CDI-050]` One button, a progress bar, and a finished album.** *Add to
library* runs one job: move the rip from the inbox to `Artist\Album (Year)` in
the music folder (the name shown, and editable, on the card; a long album name
held short, and the files renamed to match, [SPEC063](SPEC063-album-names-held-short.md)), encode the MP3
`[SPEC-RIP-045]`, write the passages from the CUE with the edition chosen,
record the rip's verdict `[SPEC-RIP-054]`, and remove the WAV
`[SPEC-RIP-040]` -- a FLAC copy kept first when the Settings switch says so `[SPEC-CDI-058]`. Until 2026-09-29 the WAV was never removed -- about 630 MB left beside
each album (fixed that day, `997e35d`). Anything still uncertain goes to the existing
review queue, linked from the finished card.

**`[SPEC-CDI-055]` Afterwards, the next steps are buttons too.** *Make it
playable here* asks the local player to reload (as the Jobs page does); *Send
to the speakers* opens the Export page with this album already chosen
`[SPEC-SUI-095]`. The page says that a speaker only plays an album once its
audio has reached it -- a catalogue entry alone is refused by star sync
`[SPEC-STAR-080]`.

**`[SPEC-CDI-096]` A whole disc can be marked Christmas, or children's, as it
is added.** Asked for 2026-10-01: such a disc is that from its first track to
its last, and marking each recording in the preference panel was the chore.
The preview offers two boxes, ticked in advance when the disc's or an
edition's title suggests the occasion ("Christmas", "Xmas", "Noël"; "Kids",
"Children", "Lullabies"), and the person's to change before **Add**. Ticked,
every recording on the disc is written fully that occasion in `flavor` --
`user.christmas`/`christmasy` 1.0 and `not_christmasy` 0.0, or
`user.childrens`/`for_children` -- the shape MuLibPlay's inherited tagging has,
with source `cd:import`. So the panel shows it as inherited, a person's own
value still overrides it, Reset returns to it `[SPEC-PREF-085]`, and the
catalogue carries it to the speakers. An equal mark already there is left as
it was; unticked writes nothing -- no opinion, never "not Christmas".

**`[SPEC-CDI-098]` The disc is its recordings' album.** When the edition is
certain (one exact Disc ID match, or a person's pick), each track's recording
is linked to it in `release_recordings`, `chosen`, source `cd:import`, and
`chosen` comes off any other release it was on. Browse by Album names an
album by that link; until 2026-10-01 an add wrote none, and 162 of 169 newly
added radio passages had no album on the desktop or any speaker.
`choose_release.py` does not re-score a disc's choice, and a speaker keeps one
chosen release per recording as it imports one. `backfill_cd_releases.py`
links the rips added before.

**`[SPEC-CDI-099]` A track's number is its place on the disc in hand.** A
release is cut to that disc before any track is looked up: the medium listing
the rip's own Disc ID, else the one whose track count and lengths fit; a set
whose disc cannot be told is left out, not guessed. Until 2026-10-14 the first
disc was always taken, and Woodstock's and *An American Treasure*'s second
discs went in as their first discs' songs -- 20 tracks, re-linked by
`relink_cd_disc.py`, which checks every rip against MusicBrainz.

## 5a. A rip with a file per track

**`[SPEC-CDI-090]` A tracks-mode rip is added as one MP3 per track, each with
one radio and one album passage.** Built 2026-10-01, at the maintainer's
direction, for a disc a damaged track would stop as one image. Its CUE names a
`FILE` per track, and each track's times are its own file's. Every track is
encoded and identified as an image rip's are (`_resolve_track`, shared), and
the album passage is the whole file -- the track as the disc plays it, with any
gap the ripper put in the file -- so the album passages played in order are
the disc `[SPEC-SC-047]`. The radio passage starts at the track's own INDEX 01
and ends with the file; amplitude analysis sets its crossfade window, as for
any radio passage. A track lives in the file holding its INDEX 01: with gaps
appended, its `TRACK` line and INDEX 00 sit at the end of the file before.

**`[SPEC-CDI-092]` Where the disc's positions come from.** A tracks-mode sheet
has none -- each file starts at zero -- so the Disc ID comes from the rip log's
table of contents (`cd_toc.toc_from_log`), the disc's own sectors and leadout:
on *The Essential Cyndi Lauper* it gives the Disc ID and the freedb id
`B90E090E` that the image rip of 2026-09-03 gave. With no log, there is no
Disc ID; the sheet's barcode (`CATALOG`) is looked up instead, and for any rip
whose Disc ID finds nothing, a CD stub included; then the disc's CD-TEXT `[SPEC-CDI-093]`.
A barcode names a product, not a pressing: on *Sugar Ray* (2001) it found two editions.

**`[SPEC-CDI-094]` A track the ripper never wrote is named, and does not keep
the rest out.** CUERipper rips the whole disc in every mode and has no way to
leave a track out; on *Sugar Ray* a scratch stopped secure, burst and
tracks-mode rips alike at track 11, and an aborted rip writes no log. The
card and the preview name the missing track; the tracks there are added,
unverified when there is no log; the missing one is recorded
(`ingest_decisions`, outcome `track_missing`). A damaged track that was
written is recorded and held as an image rip's is `[SPEC-HOLD-030]`.

## 6. Album files with no track list

**`[SPEC-CDI-060]` The same page splits an existing album file.** A second panel
finds, by search, a file that holds a whole album and no track list -- a DAO
capture `[SPEC024]` -- and splits it with the same preview-then-add
shape: find its release, show where the cascade would cut, open the existing
boundary editor to adjust, then commit. Until 2026-09-29 that was the `segment-dao`
job with a hand-typed track count or durations, and no page at all (`393b186`).

## 7. The guide beside the controls

**`[SPEC-CDI-070]` One guide, opened in place.** A **How to** button opens a
panel beside the controls; each step's **?** opens it at that step's section,
and each failed setup check links to its fix. The panel renders
[GUIDE037](../GUIDE037-ripping-a-cd.md) -- the same Markdown a reader
sees on GitHub -- so there is one source and it cannot drift into two. The
renderer is small and takes no raw HTML.

## 8. What a person types

**`[SPEC-CDI-080]` Nothing, after choosing the inbox once.** The inbox has a
default and a **Use this** button; the album folder name is proposed and
editable; every action is a button. The command-line tools stay, for scripts
and for the operator, with the same behaviour the page has.

## 9. Measured on this desktop

EAC 1.8 is installed; its menu and option names above are quoted from its own
`Languages/English.txt`, not recalled. The drive is the HL-DT-ST GP65NS60 whose
extraction LOG005 proved through EAC `[LOG-RIP-040]`.

CUERipper 2.2.6 is unpacked, not installed. Its first rip, 2026-09-29: secure
mode, read offset +6 (the same as EAC's log of 2026-09-03), every track
accurately ripped and confirmed by AccurateRip and CTDB. Its CUE sheet is in the
Windows code page, not UTF-8 -- found by a curly apostrophe in a title -- and is
now read as such and stored as UTF-8. Four albums went through the page that
afternoon.

## 10. Decided by the maintainer, 2026-09-29

- **D1** A rip inbox, as §2 describes -- not a folder per disc.
- **D2** The setup check reads EAC's registry and never writes it.
- **D3** The WAV is removed after adding. A lossless copy is **not** offered per
  disc: one switch on the Lempi skin's Settings page, *keep a lossless FLAC copy
  of CD rips*, off by default `[SPEC-CDI-058]`.
- **D4** The guide is the GitHub-readable Markdown, rendered in the panel.
- **D5** The album-file splitter (§6) is in this build, as its last phase.
- **D6** EAC's default action is *Copy Image & Create CUE Sheet*; *Test & Copy*
  is for a scratched or rare disc. The same holds for CUERipper's **Test & Copy**.
- **D7** (at the desk) CUERipper is the ripper; EAC stays, as the alternative
  the page checks when CUERipper is not found `[SPEC-CDI-012]`.

**`[SPEC-CDI-058]` Keeping a lossless copy is a standing choice, not a
question.** The switch is stored in the desktop player's own settings
(`player_settings`, key `keep_lossless_rips`) and read by Vipunen when it adds a
rip: on, a FLAC copy is made beside the MP3 before the WAV is removed. It shows
only on a player built with Vipunen support -- the desktop that rips -- never
on an appliance, which has no drive and no rips to keep.

## 11. Open

**`[SPEC-CDI-900]`** Multi-disc sets and hidden audio stay with
[SPEC026](SPEC026-cd-ripping-passages.md). Whether the page should also send an
album to the speakers without the Export page's own confirmation is left to use.
CUETools also ships a command-line ripper, `CUETools.Ripper.Console.exe`; whether
it reopens SPEC027's automation question `[SPEC-RIP-088]` is not examined.
Adding a rip analyses it, flavor and amplitude, for the album's own folder, in
the same job `[REQ-LIB-305]`; a stage that fails is said in red and in the
result, the album stays added, and *Finish analyzing* beside it finishes it `[REQ-LIB-307]`.

---

**Traceability:** `[SPEC-CDI-010..099]` (with `[SPEC-CDI-012]`, `[SPEC-CDI-047]`, `[SPEC-CDI-058]`), `[SPEC-CDI-900]` · satisfies `[REQ-LIB-310]` · builds on `[SPEC-RIP-020]`, `[SPEC-RIP-088]`, `[SPEC024]`, `[SPEC028]` · corrects, when built, the dry run and WAV retention of `tools/ingest_cd.py`
