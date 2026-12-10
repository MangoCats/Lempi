# SPEC087: Phone Files

**Design Specification — Tier 2 · written and built 2026-12-03**

Each file the hub holds either may go to phones or does not. A phone export sends only those that may, a phone offers to remove those that may not, and Vipunen's Phone page lists every file with a tick box to change it.

> **Related:** [REQ007](REQ007-android.md) `[REQ-AND-235]` (the Export page's bundle for a phone) · [SPEC062](SPEC062-named-programmes.md) `[SPEC-PGM-210]` (Vipunen's sidecar) · [SPEC013](SPEC013-vipunen-console.md) (the console) · [GUIDE041](../GUIDE041-simulating-a-year-of-play.md) (`playsim`)

---

## 1. The choice

**`[SPEC-PHF-010]` One choice per file, by its `audio_md5`: to phones, or not** (the maintainer, 2026-12-03). It is the hub's choice about what it sends, not a fact about the music. **A file with no choice recorded goes to phones**, so a file inducted after the last seeding goes until a person says otherwise.

## 2. Where it is kept

**`[SPEC-PHF-020]` In Vipunen's sidecar, `library.console.db`, table `phone_files`**, beside the hub's programmes `[SPEC-PGM-210]`:

| column | |
| :--- | :--- |
| `audio_md5` | the file, as `files.audio_md5` names it; the key |
| `to_phone` | 1 goes, 0 does not |
| `set_by` | `person`, or what seeded it |
| `set_at` | when, UTC |

**Not in the library pair**, for three reasons:

- **No node needs it.** Only the hub builds a phone's bundle.
- **Nothing should carry it.** Star sync copies only the catalogue tables it names and never reads the sidecar. `tools/payload.py` reads `files` whole, so a column there would have travelled in every bundle.
- **The console stays read-only towards the library** `[IMPL-SUI-040]`. `tools/phone_files.py` writes the sidecar, as `tools/programmes.py` does.

## 3. What reads it

**`[SPEC-PHF-030]` The phone export leaves out every file marked not to go**, after the files the phone holds already `[REQ-AND-235]`. `member_bundles.plan` counts them as `not_for_phone`. The Export page says how many it left out, and a selection that leaves nothing to send says why.

Speakers are not affected: a bundle for a speaker ignores the choice. Nor is a phone or tablet the hub sends the whole library [SPEC088](SPEC088-whole-library-members.md) `[SPEC-WLM-020]`.

**`[SPEC-PHF-060]` A phone removes the unticked files it holds, when a person there says yes** (the maintainer, 2026-12-03).

- **What it is told.** The members' channel hands a phone the hub's whole list, `GET /member/phone-files`. The phone finds which of those it holds (`phone_files::held`), and its Mesh screen says how many and how many MB, under *Music the hub no longer sends*.
- **Nothing goes without a yes.** *Remove from this phone* asks first, saying how many files and MB.
- **Deleting.** A file Lempi put on the phone is deleted through the media store. Any other, one the phone found for itself, needs the person's leave in Android's own dialog (`createDeleteRequest`), one dialog for all of them, as replacing one does `[SPEC-PL-098]`.
- **Forgetting.** The rows of every file now gone are removed (`phone_files::forget_gone`): its passages, their credits and checks, its tags, release and art. A file still there stays catalogued and playable. So does one whose folder is gone too, as a card taken out would be. Recordings and releases stay, and plays stay in the history. The player then rebuilds its choices.
- **The hub is told** what went, `POST /member/phone-files/removed`, and drops those files from both records of what the phone holds. A file ticked again is then sent again by the next export.

*Done on the Pixel 7a 2026-12-03, at the maintainer's tap, on `f69bf7d`:* 1,500 of the hub's 2,096 withheld files were on it, 6,701 MB. All 1,500 were deleted and forgotten, none still on the phone and none with its folder gone. The hub had recorded all 1,500 as held there, and dropped them. The player rebuilt its choices in 995 ms, and the phone had 18 GB free afterwards.

## 4. The Phone page

**`[SPEC-PHF-040]` Vipunen's `/phone` lists every file, by path, with a tick box each** (the maintainer, 2026-12-03).

- **Names.** Each file is named by the catalogue where it can be: its release's title, and the recording and artist of its first radio passage. Its tags fill any gap. A file holding several passages says how many more it holds.
- **Search and filter.** A search matches every word typed against the path, artist, album and title. Three buttons show all files, those going, or those not.
- **Totals.** The page counts files and bytes going and not going, for the whole library and for the files matching.
- **A tick is saved as it is made** (`POST /api/phone/file`). The file must be one the library holds. A tick that fails to save is put back, and says why.
- **Who set it.** Each row says whether a person or a seeding set it, and when.

## 5. Seeding from simulated years

**`[SPEC-PHF-050]` `phone_files.py seed-from-sims` sets every simulated file from `playsim` years.**

- **A file goes** if any passage from it played in any of the years.
- **A file does not go** if none did. That includes a file whose passages are all held, which no simulation can play.
- **A file the simulation did not hold** gets no row, and so goes.
- **It refuses a table that has rows already**, so a person's choices are never overwritten by a simulation.

*Run 2026-12-03 on the hub, at the maintainer's word*, from three years on the pair of 2026-11-30:

- **The years:** distance with the desktop's Pause 00:30–06:30, direction with it, and distance at 0.91 without it (`data/sim/pause-2026-12-03/merged.db`, runs 1–3).
- **Result:** 5,348 files go and 2,096 do not, 8.47 GiB. The 2,096 are the 2,065 files no year played and the 31 whose passages are all held. 5 files inducted since the snapshot have no row, and go.
- **Backup.** The sidecar was copied before the seeding to `data/sim/pause-2026-12-03/library.console.pre-phone-files.db`. Dropping the table undoes it.

## 6. Open

**`[SPEC-PHF-900]` Not done:**

- **A folder or album at once.** Ticks are one file at a time, as asked.
- **The phone's own choice.** A phone takes the hub's list whole. It cannot keep one file the hub withholds except by declining the whole removal, or Android's dialog for the files Lempi did not put there.
- **Empty folders.** An album's folder stays when its files go, with any cover written beside them `[REQ-AND-205]`.

---

**Traceability:** `[SPEC-PHF-010..900]` · cites `[REQ-AND-205]`, `[REQ-AND-235]` · footer added 2026-12-10 from the document's own tags
