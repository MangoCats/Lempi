# SPEC079: Editing Lyrics, and Which Words a Passage Shows

**Design Specification — Tier 2 · specified 2026-11-12, from the maintainer's request and answers given that day · built the same day, all four steps of §8; a phone's share of the sync is not `[SPEC-LYR-210]` · `[SPEC-LYR-176]` corrected, `[SPEC-LYR-178]` and `[SPEC-LYR-204]` added 2026-11-13 after a review of the build, and not yet deployed**

Until 2026-11-12 Lempi showed the words MuLibPlay collected and had no way to add or correct any. This restores MuLibPlay's two-column lyric page: an editor on the left, a web search for the song on the right. It also changes what the words belong to. They are saved for a passage, and a passage with none of its own shows the nearest words the library has.

> **Related:** [SPEC019](SPEC019-lyrics.md) (the imported words, the endpoint, the MuLibPlay skin's window) · [REQ006](REQ006-visibility-words-and-the-rest.md) `[REQ-VIS-330]` to `[REQ-VIS-350]` (what is asked) · [SPEC029](SPEC029-listener-preference-editing.md) (the other editor MuLibPlay had, and the pattern followed here) · [SPEC046](SPEC046-star-sync.md) (how an edit reaches other nodes) · [SPEC075](SPEC075-permanent-identity-and-a-movable-hub.md) (why no passage number is stored) · [GUIDE012](../GUIDE012-work-based-song-blocking.md) (the same three tiers, used for blocking)

---

## 1. What MuLibPlay had

Read from its source, 2026-11-12 (`trackController.cpp`, `lyricEditForm` and `lyricEntryForm`).

- A **Lyrics** button on a track's ratings page opened a frameset of two equal columns.
- The left frame held the track's description as a heading, one text box 35 rows by 60 columns holding the track's words, **Save** and **Exit**.
- The right frame was `https://google.com/search?igu=1&q=lyrics+` followed by the track's description.
- Save wrote `tracks.lyrics`, one text per track. An empty box was ignored, so words could be replaced and never removed.
- `radioController.cpp` has the same frameset with a left frame that was never written: it prints `lyricEntry` and the track number.

2,288 of its 8,116 tracks carried words entered this way `[SPEC-LYR-010]`.

## 2. What Lempi had

Measured on the hub's pair, 2026-11-12, before any of this was built: 24,053 passages (12,027 album, 12,026 radio) on 7,247 files.

| | |
| :--- | ---: |
| rows in `lyrics`, every one `source = 'mulibplay'` | 2,265 |
| passages those reach, by recording | 4,739 (19.7%) |
| passages naming more than one recording | 1 |
| recordings with a work, of 11,740 a passage names | 7,472 |
| works on more than one recording | 534 |

Those words are keyed by recording `[SPEC-LYR-020]`, in the catalogue half, which the player attaches read-only `[PI-DB-020]` and never writes `[SPEC-LYR-030]`. Only the MuLibPlay skin shows words `[REQ-VIS-213]`.

## 3. Which words a passage shows

**`[SPEC-LYR-100]` Four tiers, searched in order, and the first that holds anything is shown:**

| tier | whose words | how it is matched |
| ---: | :--- | :--- |
| 1 | the passage's own | saved for this passage `[SPEC-LYR-140]` |
| 2 | another passage of the same audio | the same file, and the same segment `[SPEC-LYR-110]` |
| 3 | the same recording, in any file | the passage's recording MBID: words saved for another passage of it, or the imported row |
| 4 | the same work, in any file | any work the passage's recording performs, through `recording_works` |

Tiers 1, 3 and 4 are the three identities selection already blocks on `[GDE-WRK-035]`. Tier 2 is added because an album cut and a radio cut of one track are two passages, and words typed for one are the words of the other.

**`[SPEC-LYR-110]` Two passages of one file are the same segment when the stretch they share is at least half of the longer of the two.** Their kinds do not matter. Measured on the hub, 2026-11-12, over the 12,029 pairs of passages in one file that share any audio:

| share of the longer passage | pairs |
| :--- | ---: |
| 90% or more | 11,995 |
| 60% to 90% | 32 |
| 20% to 60% | 0 |
| under 20% | 2 |

Half sits in the empty part. 12,027 of the pairs are an album cut and a radio cut. 24,048 passages have exactly one such sibling, three have two, and two have none.

**`[SPEC-LYR-115]` A passage's recordings are read heaviest first** (`ORDER BY weight DESC, mbid`), **and tier 3 shows the first that has words.** That is what `GET /lyrics` did before 2026-11-12, by joining the imported table and then taking the heaviest. One passage in the library names two. Until 2026-11-13 tier 3 asked the heaviest alone, so a passage whose heavier recording had no words showed nothing. Tier 4 reaches the works of all of them. The heaviest is still the one the passage is named by, and the one a save stores with its row `[SPEC-LYR-160]`. A recording that performs several works, of which there are 69, matches through any of them.

**`[SPEC-LYR-120]` Within a tier, words a person saved come before imported ones, and newer before older.** A tie is broken by the entry's key, so every node reads the same answer from the same rows. The order matters most in tier 4: 54 works have words on more than one recording, and in 33 of them the texts differ.

**`[SPEC-LYR-125]` Tier 4 reaches 494 passages that show nothing today** (248 radio, 246 album, through 238 recordings), taking the library from 4,739 worded passages to 5,233. This needs no new table, and is the first step of §8. *Measured on the desktop's running player once built, 2026-11-12, every radio passage asked for over `GET /lyrics`:* of 12,100, by then, 2,612 show words, 2,364 by their recording and 248 by a work. One imported row holds only a line break, and its passage now shows nothing where it showed an empty box. A request took 12 ms on average and 51 ms at most, with `passage_lyrics` all but empty; what a request reads once it is not is `[SPEC-LYR-178]`.

**`[SPEC-LYR-130]` A passage can be marked as having no words, and the mark is an answer, not an absence.** Found in tier 1 or tier 2 it ends the search and nothing is shown: tier 2 is the same audio, so what is true of one cut is true of the other. A mark is never read in tiers 3 or 4, since another recording of a song may be sung where this one is not. Without it, tier 4 would show a song's words over an instrumental version of it.

## 4. Where an edit is kept

**`[SPEC-LYR-140]` A table `passage_lyrics`, in the listener half.**

```sql
CREATE TABLE passage_lyrics (
    audio_md5   TEXT    NOT NULL,
    kind        TEXT    NOT NULL,
    start_ms    INTEGER NOT NULL,
    end_ms      INTEGER NOT NULL,
    mbid        TEXT,                        -- the passage's heaviest recording when saved
    text        TEXT    NOT NULL,            -- '' with no_words = 0: cleared
    no_words    INTEGER NOT NULL DEFAULT 0,  -- 1: this passage has no words
    updated_at  TEXT    NOT NULL,
    origin      TEXT,                        -- the node it was saved on
    PRIMARY KEY (audio_md5, kind, start_ms)
);
```

It is in the listener half because the player cannot write the catalogue on a split node, which is every node, and for the reason `[SPEC-PREF-085]` gives for a listener's own tags: this is a person's edit, backed up and synced with their others. `lyrics` stays as it is, a source the player reads and never writes.

The table is in `sql/schema.sql`, and the player makes it on opening a listener that lacks it. `updated_at` is UTC to the millisecond, so two saves a moment apart on either side of a boundary edit read in their order. The hourly listener backup `[REQ-LIB-160]` takes the table: nothing else can make these words again. The logic is `player/core/src/db/lyrics.rs`.

**`[SPEC-LYR-145]` No passage number is stored.** A number means nothing on another node `[SPEC-DF-035]`, and a new listener column holding one is what `[SPEC-UID-070]` exists to refuse. The key is the name `[SPEC-UID-010]` uses until a passage has a permanent identity: the file's `audio_md5`, the passage's kind and its start. A retired `audio_md5` is followed through `audio_md5_aliases` `[SPEC-RLK-155]`. When `passage_uid` exists `[SPEC-UID-030]`, this table takes it with the other listener tables.

**`[SPEC-LYR-150]` A passage's own entry is found by segment, so a boundary edit does not orphan it.** The own entry is the newest row of the passage's file and kind that is the same segment as the passage is now `[SPEC-LYR-110]`. A passage whose start is moved therefore keeps its words, and its end is not in the key at all. Save writes under the passage's present start and end. An older row left under a former start is the same entry, superseded, and is never shown. **Superseded means for the passage as it is now, not by another row.** A row that no passage reaches now, its passage having moved, is shown nowhere and speaks in no tier. Until 2026-11-13 rows were measured against each other. A passage saved at 0–100 s and again at 50–150 s, then moved back to 0–90 s, lost the first row to the second, which no longer reached it, and showed the second's words through tier 3. On a node without the file there is no passage to measure by, so each segment's newest row speaks, for its stored recording `[SPEC-LYR-160]`.

**`[SPEC-LYR-155]` A row is never deleted.** Clearing writes an empty text, and unmarking writes `no_words = 0`, each with a new `updated_at`. A missing row cannot be told from one never written `[SPEC-STAR-050]`, and a cleared one can. A cleared row is read as no entry at all.

**`[SPEC-LYR-160]` The row carries its recording, so tiers 3 and 4 work on a node without the file.** A node's catalogue leaves out the files it does not hold `[SPEC-STAR-082]`, and keeps every recording and work. So a row saved for a file this node lacks is matched by its stored `mbid`. Where the node does hold the file, the passage's present recording is used instead, because an identification may have been corrected since the words were saved.

## 5. Reading and writing

**`[SPEC-LYR-170]` `GET /lyrics/:passage_id` keeps its shape and takes the new order.** It answers the text `[SPEC-LYR-100]` chooses, or 404 for none and for a mark. No skin changes to follow it `[SPEC-LYR-040]`, and the MuLibPlay skin's scrolling is untouched `[SPEC-LYR-090]`. **A failure is not a 404.** A table the library predates reads as none. Any other failure is answered as `[SPEC-LYR-174]` answers one, 503 with `Retry-After` while the listener is busy and 500 otherwise, and is logged. The skins empty the box, as for none, and after a 503 ask again once `Retry-After` has passed, five requests at most for a passage. Until 2026-11-14 every failure was a 404, so a listener held at a track change left that song without its words and said nothing.

**`[SPEC-LYR-172]` `GET /lyrics/:passage_id/sources` answers everything the editor shows:**

- the heading: title, artist and release, by the expressions the preference panel uses `[SPEC-PREF-090]`
- the passage's own entry: its text, whether it is marked, when and where it was saved
- every other source that has text, in the order of `[SPEC-LYR-100]` and `[SPEC-LYR-120]`, each with its tier, its text, and what names it: the other cut's kind, or the recording's title, artist and release, and either *imported from MuLibPlay* or when and where it was saved

A text that appears more than once is listed once, at its highest place. Marks and cleared rows are not sources. A failure is answered as the save answers one `[SPEC-LYR-174]`, and the page says a busy library is busy and asks again. Until 2026-11-14 every failure here was a 500.

**`[SPEC-LYR-174]` `POST /lyrics/:passage_id` saves one passage, and nothing else.** The body is JSON, `{"text": …, "no_words": …}`, not a query string: the longest text held is 5,820 characters. Line ends are stored as `\n`, and a text of only white space is empty. A text over 64 KiB is refused with **413**, before the file is opened: the one refusal that is the request's. An unknown passage is a 404. Any other failure is the server's: **503** with `Retry-After` while the listener is busy, **500** otherwise. Until 2026-11-13 every failure was a 400, so a listener held by a long read told the editor its request was wrong. The answer is the entry as stored, `{"own": …}`, with `null` once cleared. Clearing a passage that never had an entry writes nothing. The route writes `passage_lyrics` and no other table: words reached through tiers 2 to 4 are read-only, here and on the page.

**`[SPEC-LYR-176]` The files written for a guest's clients take the same order, for a song that has no file yet.** Decided 2026-11-12. The cache `[SPEC-LYR-070]` and the sidecar `[SPEC-LYR-080]` choose a passage's words by `[SPEC-LYR-100]`, where today they join the imported table. A marked passage gets no file. The cache holds one file for an artist and title, so where two passages share both, the words are those of the nearer tier `[SPEC-LYR-100]`, within a tier the first by `[SPEC-LYR-120]`, and of equals the lower-numbered passage's. The tier is compared since 2026-11-13: `[SPEC-LYR-120]` orders within a tier only, and by it alone a passage's own words lost the file to words that another passage of the same name borrowed through its work, where those were saved later. Neither writer replaces a file that is already there, which is unchanged `[SPEC-LYR-900]`.

Each writer opens the catalogue, so the player puts the saved words in its reach: it attaches the listener half read-only, copies `passage_lyrics` into a temporary table of the writer's own, and detaches the listener before the writer's walk begins. Until 2026-11-13 the listener stayed attached. A writer reads saved words while its walk over every radio passage is still being stepped, and SQLite ends a connection's read only when none of its statements is active, so the first passage with saved words left a read lock on the listener until the walk ended. On a rollback-journal listener that refuses every commit the player makes in that time `[SPEC-STAR-106]`; a test holds a commit landing mid-walk on such a file. Where the saved words cannot be read, the files are written from the imported words alone, and the setting's own line says so as well as the log.

**`[SPEC-LYR-178]` A request for one passage reads the saved rows that can bear on it, and no others.** Since 2026-11-13. Until then each `GET /lyrics`, each opening of the editor and each save read every row of `passage_lyrics`, and then asked the catalogue once per entry for its passage's present recording `[SPEC-LYR-160]`. That is every track change on every node, and every node holds every row `[SPEC-LYR-200]`, so the cost grew with the words saved anywhere. A request now reads, in order and only as far as it needs:

- nothing more, where the table is empty
- the rows of the passage's own file, which settle tiers 1 and 2
- for tier 3, and after it tier 4: the rows stored with one of the tier's recordings, by the table's index, and the rows of the files here that hold one, found by one pass over `passage_recordings`, which has no index by recording. That pass took 0.8 ms on the hub's 24,226 rows, and does not grow with the words saved.

Each read takes every row of each file it touches, a retired `audio_md5` followed, so which rows are superseded `[SPEC-LYR-150]` is decided as a read of the whole table decides it. The file writers still read every entry once, for a whole run. The tests in `lyrics.rs` ask every question both ways and require one answer. Not measured on a node: the 12 ms of `[SPEC-LYR-125]` is the desktop's, before this.

## 6. The page

**`[SPEC-LYR-180]` A small link, *lyrics*, beside what is playing, in the Lempi and MuLibPlay skins.** It is shown whenever a passage is playing and hidden when none is, whether or not the passage has words. `core.js` sets its target (`Lempi.lyricsLink`), since a skin builds no URL `[REQ-VIS-160]`. It opens `GET /lyrics/:passage_id/edit` in the same tab. The player is the server's, so the music does not stop.

**`[SPEC-LYR-181]` The same link is on Lempi's passage page, `/passage/:id`** `[REQ-VIS-270]`. Decided 2026-11-12. Browse links to that page on every node, so the words of any passage can be edited without playing it.

**`[SPEC-LYR-182]` Two equal columns, and the left one is filled.** The editor and the reference box each take the column's full width, and share between them all the height the heading, the controls and the drop-down leave, growing and shrinking with the window. Neither is a box of fixed rows and columns, as MuLibPlay's was: asked for by the maintainer 2026-11-12, on seeing a fixed box leave most of the column empty. In a window too narrow for two columns, they stack, editor first.

```
+----------------------------+----------------------------+
| Title by Artist from Album |  open this search in a     |
| [ editor: this passage   ] |  new window                |
| [                        ] | +------------------------+ |
| [ ] This passage has no    | | web search:            | |
|     lyrics                 | | lyrics Title Artist    | |
| [Save]  Back to the player | |                        | |
| ( reference, read-only   ) | |                        | |
| (                        ) | |                        | |
| [v Recording: MuLibPlay ]  | +------------------------+ |
| [Copy all to editor]       |                            |
+----------------------------+----------------------------+
```

**`[SPEC-LYR-184]` The editor holds the passage's own words, and starts empty when it has none.** Decided 2026-11-12: words shown through a lower tier are not put in the box. Nothing becomes the passage's own until a person puts it there and saves.

**`[SPEC-LYR-186]` Under the editor, a read-only box shows one other source, chosen by a drop-down beneath it.** The drop-down lists every source of `[SPEC-LYR-172]`, and **None**, which is offered even when sources exist: it hides the box and gives its height to the editor. The page opens on the first source. With no source, neither the box nor the drop-down is shown. The text can be selected and copied in whole or in part, and **Copy all to editor** puts the whole of it in the editor, asking first if the editor already holds text.

**`[SPEC-LYR-188]` Save, clear and the mark.** Decided 2026-11-12:

- **Save** stores the editor's text as the passage's own, and says when it has.
- **Saving an empty editor** clears the passage's own words, and the lower tiers show again `[SPEC-LYR-155]`.
- **This passage has no lyrics**, ticked and saved, stores the mark `[SPEC-LYR-130]`. The editor's text is kept under the mark and not shown while it stands, so unticking brings it back.
- Leaving with unsaved text asks first.

**`[SPEC-LYR-190]` The page stays on the passage it was opened for.** While the passage playing is another one, the page says which, with a link to that passage's page. It does not follow by itself, because the editor may hold unsaved text. The page takes the skin's look and the player's socket without the player's markup (`Lempi.startWatching`).

**`[SPEC-LYR-192]` The right column is a frame on a web search for `lyrics`, the title and the artist.** The title and artist are the heading's, so unidentified audio is searched by its file tags. The address is MuLibPlay's, `https://www.google.com/search?igu=1&q=…`. Measured 2026-11-12 from the hub: with `igu=1` the answer carries no `X-Frame-Options`, and without it, `SAMEORIGIN`. A headless browser the same day drew Google's page inside the frame, and that page was its check for automated traffic, not results. The maintainer's own browser on the hub, the same day, showed the search's results in the frame of the same test page. So the frame works on a desktop, and a phone's WebView is still to be seen `[SPEC-LYR-915]`. The parameter is undocumented, and a page cannot learn that a frame was refused, so *open this search in a new window* is always shown above the frame. The frame is given `referrerpolicy="no-referrer"`, so the search is not told the player's address.

**`[SPEC-LYR-194]` Lempi still reaches no network.** The search is made by the person's browser, from the person's machine. The player fetches nothing, so SPEC019 §6's *no online lookup* stands. On a node with no route out, the frame fails and the editor works.

**`[SPEC-LYR-196]` Whoever can open the player can edit.** The page asks for nothing the preference panel does not `[REQ-VIS-285]`.

## 7. Reaching other nodes

**`[SPEC-LYR-200]` `passage_lyrics` is a shared table of the star sync, last write wins on `updated_at`** `[SPEC-STAR-040]`, keyed by its primary key. Words are reference data about music and travel `[SPEC-LYR-025]`. Because the key holds no local number, the table needs none of the translation `[SPEC-STAR-049]` and `[SPEC-STAR-051]` do for a node's passage ids. Because no row is deleted, it needs no removal evidence. **Every node receives every row, whether or not it holds the file** — every appliance, and a phone as `[SPEC-LYR-215]` says, which receives every row and authors none. That is what lets tiers 3 and 4 work there `[SPEC-LYR-160]`, and it means the words are already on a node when the audio arrives by bundle. Two nodes that save one passage under different starts, on either side of a boundary edit, leave two rows that are one entry, and each node reads the newer `[SPEC-LYR-150]`.

**`[SPEC-LYR-204]` A commit that carries only words rebuilds nothing, and the merge compares a stamp to its millisecond.** Both since 2026-11-13. A node rebuilds its Director after a commit that changed its catalogue or the household's preferences, 57.9 s to 73.9 s on `lempi02w`. Words are read from the file at each request and the Director holds none, so a listener patch naming `passage_lyrics` alone asks for no rebuild. Any other table beside it does, and so does a table the build does not know. The merge had cut every stamp to its second, so two saves of one passage within a second read as a tie and the first node by name was kept, whichever was later; it now keeps the fraction `[SPEC-LYR-140]` (`star_merge.norm_time`).

**`[SPEC-LYR-202]` A player older than the table is sent none of it, and that is said.** A player applies a listener patch only if every table it names is one the player's own list allows, and refuses the whole patch otherwise. So a node whose snapshot holds no `passage_lyrics` is a player from before 2026-11-12, and its patch leaves the table out and carries the rest (`star_sync.signed_tables`). The run's summary and its log name the table as not sent. A current player makes the table when it starts and always sends it, so the first sync after a node is deployed brings it every row.

**`[SPEC-LYR-205]` It is tested over nodes numbered unlike each other** `[SPEC-UID-020]`. In `tools/test_star_merge.py`, two nodes hold the same music under each other's numbers: the latest save wins, a cleared row travels, and each node's copy holds every row under the same key, one for a file it lacks included. Two saves 800 ms apart are a newer and an older, not a tie. In `tools/test_star_sync.py`, an older player's patch never names the table. In `lyrics.rs`, a row for a file the node lacks is shown for its stored recording. In `star_node.rs`, a patch of one row is rehearsed and committed through the player's own `apply_with` under its own list of shared tables, which is what a node runs and the hub's tests do not, and is read back by the passage it is for `[SPEC-LYR-204]`.

**`[SPEC-LYR-210]` A phone neither sends nor receives the table.** *Overtaken 2026-12-10 by `[SPEC-LYR-215]`.* A phone shares three tables over its own channel `[REQ-AND-330]`, and its patch was limited to them, so nothing reached it that it would refuse.

**`[SPEC-LYR-215]` A phone receives the household's saved words, shows them, and does not edit them** `[REQ-AND-203]` (the maintainer, 2026-12-10). Its player has no `edits_lyrics` capability: `POST /lyrics/:uid` answers 403 and writes nothing, and the skins hide the editor's link. Its upload carries its copy of `passage_lyrics` only as the baseline the hub makes its patch against (`RECEIVED` in `mesh_sync.rs` and `tools/mesh.py`, held equal by a test); the merge reads that copy like any node's, and it holds only what the phone was sent. The hub puts the table in a phone's patch only when the upload holds it with the hub's own columns, so a phone app from before 2026-12-10 is never offered a table it would refuse whole `[SPEC-LYR-202]`. Tested in `tools/test_mesh_sync.py` (both phones), `mesh_sync.rs` and `web/mod.rs`. Not yet run on a phone.

## 8. Build order

Each step can be used alone. All four were built 2026-11-12, and go out in the order the fleet takes any player change: this machine, one node, then the rest.

| step | what | where | how it is proved |
| ---: | :--- | :--- | :--- |
| 1 | The order of `[SPEC-LYR-100]` | `player/core/src/db/lyrics.rs`, behind `Library::lyrics` | its own tests, one per tier and rule |
| 2 | `passage_lyrics`, the three routes, the page, the link in two skins and on the passage page | `web/lyrics.rs`, `lyrics.html`, `lyrics.js`, `core.js` | a route test over a real split pair; `build/verify-skins.js` drives the page and reads what Save posts |
| 3 | The table in the star sync | `tools/star_merge.py`, `tools/star_sync.py`, `mesh_sync.rs` | `[SPEC-LYR-205]` |
| 4 | The cache and the sidecar by the same order `[SPEC-LYR-176]` | `lyrics_cache.rs`, `lyrics_sidecar.rs`, `host.rs` | a test of each, with a saved passage and a marked one; in `host.rs`, over a split pair on disk, as the player runs them |

## 9. What this does not do

Each decided by the maintainer, 2026-11-12.

- **`[SPEC-LYR-900]` A corrected text does not replace a file already written for a guest's client.** Neither writer keeps a record of what it wrote, so a file that differs is taken for someone else's and kept `[SPEC-LYR-176]`. Replacing Lempi's own would need that record.
- **`[SPEC-LYR-905]` A bundle carries no saved words** `[SPEC-PL-052]`. They are on a node before its audio is `[SPEC-LYR-200]`. Words saved since the last sync arrive with the next, and a phone outside the mesh receives none.
- **`[SPEC-LYR-910]` The Lempi skin shows no words.** It gets the link only. The WinAmp skin gets neither.
- **`[SPEC-LYR-920]` A row's stored recording can go stale on a node without the file**, when the passage is identified again elsewhere `[SPEC-LYR-160]`. Saving that passage again corrects it. One catalogue on every node `[SPEC-UID-110]` removes the case.
- **`[SPEC-LYR-925]` Vipunen's console neither shows nor edits these words.** The passage page is the way to a passage that is not playing `[SPEC-LYR-181]`.

## 10. Open

1. **`[SPEC-LYR-915]` What the frame shows in a phone's WebView has not been seen.** A desktop browser shows results `[SPEC-LYR-192]`. Whether a phone gets results or a check for automated traffic is known only by looking, and the maintainer put that off on 2026-11-12.
2. ~~**A phone's share of the sync** `[SPEC-LYR-210]`.~~ *Settled 2026-12-10 by `[SPEC-LYR-215]`:* a phone receives the saved words and edits none.
---

**Traceability:** `[SPEC-LYR-100..925]` · derives `[REQ-VIS-330]`, `[REQ-VIS-335]`, `[REQ-VIS-340]`, `[REQ-VIS-345]`, `[REQ-VIS-350]` · extends `[SPEC-LYR-040]` and `[REQ-VIS-213]` · reuses the tiers of `[GDE-WRK-035]` · applies `[SPEC-DF-035]`, `[SPEC-UID-010]`, `[SPEC-STAR-040]`
