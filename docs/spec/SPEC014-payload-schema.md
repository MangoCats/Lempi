# SPEC014: Derived-Data Payload Schema

**Design Specification — Tier 2 · built on both sides (`tools/payload.py`, `player/core/src/bundle.rs`); each later rule is dated where it was built**

The one payload `[SPEC-DF-065]` promises and does not contain. Written because `[SPEC-SUI-130]` puts two implementations, in two languages under two licences, on either end of it.

> **Related:** [SPEC006 §3–4](SPEC006-data-flow-and-portability.md#3-what-travels-and-what-must-not) · [SPEC013 §5](SPEC013-vipunen-console.md#5-export--new-music-to-a-remote-lempi) · [SPEC008](SPEC008-database-schema.md) · fixtures in [`fixtures/payload/`](../../fixtures/payload/README.md) · serializer [`tools/payload.py`](../../tools/payload.py)

---

## 1. What this is

**`[SPEC-PL-010]`** `[SPEC-DF-065]` states the requirement — *"one serializer, one parser, one schema version"* — and then describes three envelopes without ever giving the thing inside them. That cost nothing while nothing implemented it. An exporter in Python and an importer in Rust make the absence expensive: the format would otherwise be defined by whichever was written first, and discovered by the other.

**`[SPEC-PL-015]` One payload, three envelopes.** Embedded tags `[SPEC-DF-060]`, per-file sidecars `[SPEC-DF-091]` and the bundle `[SPEC-SUI-095]` carry the same object. A bundle is many payload entries and the audio they describe; a sidecar is one entry and no audio. Nothing about the schema changes between them.

---

## 2. Shape — two arrays, because there are two scopes

**`[SPEC-PL-020]`** The payload is keyed by binding scope `[SPEC-DF-040]`, not by table.

```jsonc
{
  "payload_version": 1,
  "generator": "vipunen-payload@0.1",
  "encodings": [{                    // binds by audio_md5 — this exact rip
    "audio_md5": "b34c1da3…",
    "bundle_path": "Frisina, Gerardo/Duala - Lindeza/… 01 Duala.mp3",
    "sha256": "9f2c…",               // bundle only: the shipped file's bytes
    "format": "mp3", "duration_ms": 284250,
    "tags": { "title": "Duala", "artist": "Gerardo Frisina", … },
    "passages": [{
      "kind": "radio", "start_ms": 0, "end_ms": 284250,
      "lead_in_ms": null, "lead_out_ms": null, "gain_db": null,
      "boundary_src": "ingest:whole-file",
      "fade_in_ms": 20, "fade_out_ms": 20,
      "fade_in_curve": "exponential", "fade_out_curve": "exponential",
      "recordings": [{ "mbid": "local:audio:b34c…", "weight": 1.0, "source": "local:ingest" }]
    }]
  }],
  "recordings": [{                   // binds by recording_mbid — this music, any encoding
    "mbid": "local:audio:b34c…", "title": "Duala", "length_ms": 284250,
    "source": "local:ingest", "artists": [],
    "flavor": [{ "characteristic": "danceability", "class": "danceable",
                 "value": 0.9992…, "source": "local:essentia-2.1-beta2+gaia-beta1",
                 "accuracy": null }],
    "lyrics": { "text": "…", "source": "mulibplay", "fetched_at": "2026-…" }   // only if it has words
  }]
}
```

**They are two arrays and not one tree** because a recording may be referenced by several encodings — the schema's own many-to-many `[SPEC-SC-050]`, not a serialisation preference. Nesting would duplicate a 71-row flavor vector once per rip.

**`[SPEC-PL-025]` `bundle_path` is bundle scope — a third thing, and neither of the other two.** It says which arriving file an entry describes. It is **not** machine scope, because it never names a location on either machine, and it is not identity: the hash proves the answer and this string only shortens the search. Written with forward slashes, always. A backslash is a legal filename character on Linux, so shipping a Windows separator would not look wrong — it would name a different file `[SPEC-RLK-020]`.

**`[SPEC-PL-030]` `null` means "not analysed" and must survive as `null`.** `lead_in_ms`, `lead_out_ms` and `gain_db` are absent on all four reference tracks because amplitude analysis `[SPEC-SA-075]` has not run — 252 of 16,409 passages are in that state. Coercing them to `0` would assert a measured silence of zero length, which the player would then act on.

**`[SPEC-PL-032]` `fade_in_ms`/`fade_out_ms`/`fade_in_curve`/`fade_out_curve` `[SPEC-SC-046]` travel too, and mean something different when absent than `lead_in_ms` does.** Fade is this passage's own volume envelope, orthogonal to lead, and — unlike lead/gain — has no "not analysed" state to preserve: `passages.fade_in_ms` etc. are `NOT NULL DEFAULT` in SPEC008, so a migrated source always has a real value to send. The keys are absent from a payload only when the *sender* predates `[SPEC-SUI-226]` — a database `tools/add_fade_columns.py` has never touched — and a receiver reads that absence as "use the schema's own default," exactly what a bare `INSERT` omitting the columns would produce, not as `null`'s "no opinion, apply no ramp." `tools/payload.py`'s `build()` and `player/core/src/bundle.rs`'s importer agree on this, checked against `fixtures/payload/09-fade-fields.json` — `01` itself still shows the absent case, since the real library it is generated from predates the migration.

---

## 3. What does not travel, measured

**`[SPEC-PL-040]` Most of the database is Vipunen's workings.** Measured 2026-08-20 on the 1,072 MB live library:

| table | size | why it stays |
| :--- | ---: | :--- |
| `musicbrainz_cache` | **547 MB** | so Vipunen need not re-query a rate-limited service `[SPEC-SC-085]`. A player never queries. |
| `lowlevel_cache` | **202 MB** | feeds classification `[SPEC-SC-080]`; the extractor is x86-only `[SPEC-SA-018]`, so an appliance could not use it if it had it. |
| `identification_cache` | 37 MB | as above. |

**73% of the file is cache a receiver has no use for.** This is the measured form of `[SPEC-SUI-095]`'s argument, and it is stronger than the size comparison that motivated it: shipping the database is not merely 25× the audio, it is 786 MB of answers to questions the receiver will never ask.

**`[SPEC-PL-045]` Also absent, each for its own reason.** Class D — the `listener_*` tables — never travels `[SPEC-DF-055]`, and is excluded by table prefix rather than by judgement `[SPEC-SC-020]`. `ingest_decisions` and `selection_decisions` describe process, not music `[SPEC-SC-100]`. `player_state` is operational `[SPEC-SC-098]`. Machine scope — `path`, `mtime`, `size_bytes` — is supplied by the receiver from the file it actually holds `[SPEC-DF-030]`.

**`[SPEC-PL-050]` `tags` travel although they are re-derivable, and the reason is a measured one.** The four reference recordings have **no artists at all** in `recording_artists`: they carry `local:audio:` ids and never met MusicBrainz. The player resolves a display name MusicBrainz → tag → filename, so the file's own `artist` tag is the only place *"Gerardo Frisina"* exists. Omitting it would land the music artist-less until the receiver ran a probe pass — recovering what the sender already knew. The cost is 127 bytes per track.

**`[SPEC-PL-052]` `lyrics` travel on their recording** `[SPEC-LYR-025]`, emitted since 2026-09-25 so a phone has words without writing them beside the audio `[REQ-AND-202]`. Absent, not `null`, when a recording has none — the common case. A receiver ranks them as it ranks flavor `[SPEC-DF-070]`: a `manual` text is kept, otherwise the later `fetched_at` wins, so a resend changes nothing.

**`[SPEC-PL-054]` A recording's `artists` are written by the receiver, not only carried.** Each is the credit (`mbid`, `weight`, `source`) with the artist's `name` and `sort_name`. The payload had always carried them; `import_bundle` read none until 2026-10-01, when 49 files sent to three speakers arrived artist-less and Cyndi Lauper's eight albums were missing from Browse by Artist on every one. The receiver adds an `artists` row it lacks and a `recording_artists` credit it lacks, and overwrites or removes neither: a credit already there is its own. An artist with no name in the payload is not credited, since it would list as no one. The Export page's diff compares credits, so a file sent before this is repaired by its next send, payload alone `[SPEC-HOLD-080]`.

---

## 4. Acceptance

**`[SPEC-PL-060]` Compatible means the receiver can construct what it requires, and nothing more.** `[SPEC-SUI-165]` names two ways a payload fails, and a checker implementing only the first passes fixture `04`.

*Required set* — read off SPEC008's `NOT NULL` constraints rather than chosen, which is what makes it normative rather than descriptive:

| object | required |
| :--- | :--- |
| encoding | `audio_md5`, `bundle_path`, `format`, `duration_ms`, ≥1 passage |
| passage | `kind`, `start_ms`, `end_ms`, `boundary_src` |
| credit | `mbid`, `weight`, `source` |
| recording | `mbid`, `title`, `source` |
| flavor | `characteristic`, `class`, `value`, `source` |
| lyrics, where present | `text`, `source`, `fetched_at` |

*Unresolvable conflict* — a payload disagreeing with **itself**. `[SPEC-DF-070]` ranks a payload against the receiver's values by provenance then recency; nothing ranks it against itself, so two titles for one mbid have equal claim and choosing either would be a guess recorded as a fact. CHECK violations belong here too: a row SQLite would refuse is not a value to reconcile.

**`[SPEC-PL-065]` `payload_version` is recorded and never consulted for acceptance.** Ordering two version numbers answers the wrong question `[SPEC-SUI-165]`: a *newer* payload that dropped a required field is incompatible, an older one may be perfectly usable. Fixture `02` declares version 2 and must be accepted.

**`[SPEC-PL-070]` Rejection is whole, and it names the unmet requirement.** One transaction; the target byte-identical. A partial import leaves a library that is neither the old one nor the new one, with nothing recording which parts are which.

**`[SPEC-PL-075]` Acceptance and arrival are different axes.** Acceptance is per bundle and all-or-nothing. Whether the audio for a given encoding actually turned up is per encoding and partial by nature — missing audio is a transfer gap, and audio that hashes wrong is `corrupt`, never `unknown` `[SPEC-RLK-055]`. Neither is a schema disagreement, and folding them into the same verdict would reject three good tracks over one truncated file.

**`[SPEC-PL-080]` Idempotent by identity, not by flag** `[SPEC-SUI-180]`. `files.audio_md5` is `UNIQUE` and `passages_span` is unique on `(file_id, kind, start_ms, end_ms)`, so a re-import matches existing rows rather than duplicating them. **Existence is checked explicitly; `INSERT OR IGNORE` is forbidden here** — it turns a `NOT NULL` violation into nothing happening, which is exactly how `apply_reviews` came to be unable to apply anything `[REQ-LIB-165]`.

**`[SPEC-PL-085]` The import binds what it creates.** Relink never creates a row `[SPEC-RLK-090]`, so it cannot bind an arriving one; the importer hashes each file it is given, verifies it against the payload `[SPEC-DF-070]`, stats it for the machine-scope columns and writes the path itself. **A separate scoped relink pass is therefore not needed for a bundle** — refining `[SPEC-SUI-105]`, whose work turns out to be the same walk. Relink proper remains for the whole-library case.

**`[SPEC-PL-087]` A bundle also carries `sha256`, the hash of each shipped file's bytes — because it is cheap, and was once the only check a phone had.** A phone computed no signature until 2026-09-27 `[REQ-AND-270]`, `[REQ-AND-230]`. Bundle scope, like `bundle_path`: `export_bundle.py` writes it from the copy it ships, and a sidecar or embedded payload has no file to hash and omits it. **It is not identity** — a rewritten tag changes it and leaves `audio_md5` alone — so it proves only that the file which arrived is the file that was sent. Optional, since an older sender omits it; present and not 64 lower-case hex digits is refused whole, like a bad duration. The receiver checks the bytes where the hash is given, then `audio_md5` wherever the host passes a hasher `[SPEC-RLK-152]`; with the bytes matched and no hasher, `audio_md5` is carried as sent and no hasher is recorded for it. With neither, the file is **unverifiable**: reported, not written, and not called corrupt, since nothing disagreed.

---

**`[SPEC-PL-088]` An encoding the CD import marked carries `"gapless": true`.**
Since 2026-10-30 a file the import writes is decoded with its MP3 encoder
delay and padding trimmed, and every passage on it is placed against that
decode ([SPEC069](SPEC069-a-disc-ripped-again.md) `[SPEC-AGN-062]`), so a
receiver that did not trim would play each one 1,105 samples early. Sent only
when `files.gapless` is 1; absent leaves the receiver's value alone, since a
sender from before the setting says nothing about it. The receiver writes it
on a new file and on one it already holds. A player built before it ignores
the key, and plays the file untrimmed.

## 5. Size, and a correction

**`[SPEC-PL-090]`** Measured on fixture `01` — four recordings, full 71-characteristic flavor:

| form | per recording | whole library (8,330) |
| :--- | ---: | ---: |
| JSON, indented | 16.9 KB | 141 MB |
| JSON, compact | 11.0 KB | 91 MB |
| **gzip(compact)** | **1.27 KB** | **10.4 MB** |

The estimate in `[SPEC-DF-093]` — *"~1–2 KB per recording"* — **is true only of the compressed form**, and it was reasoning about the uncompressed one: it weighs readable JSON against "a packed fp16 form" saving "~1.5 KB". Readable JSON is roughly **nine times** that estimate.

**The decision it was defending survives intact, and is now better supported.** Compression reaches 1.27 KB per recording while keeping every property the packed form would have cost: inspectable, exact, debuggable, parseable by every tool including our own. The packed alternative would save fractions of a kilobyte against *this* baseline rather than the stated 1.5 KB. So: **stored readable, transported compressed**, and `[SPEC-DF-093]`'s arithmetic is corrected without its conclusion moving.

**`[SPEC-PL-095]` A bundle travels as a folder, or as one `.zip` of the same folder.** `export_bundle.py --zip` writes `<out>.zip` beside the folder, with `payload.json` first and the audio under `audio/`. It is *stored*, not deflated: the audio is already compressed, and a receiver can read the payload before the audio. The zip exists because a phone's share sheet and "Open with" hand over files, not folders `[REQ-AND-230]`. A phone takes either form. It unpacks into private staging, accepting only `payload.json` and `audio/…` and nothing whose path leaves the folder. It verifies every file there against its `sha256` (`[SPEC-PL-087]`), and only then copies it into `Music/Lempi/` `[REQ-AND-210]`, so a damaged file never reaches shared storage. What it holds already is not copied, and a byte-identical file already in place is bound rather than copied beside itself `[REQ-AND-240]`. Measured on the Moto G, 2026-09-26: a four-track zip imported, and a second import of it copied nothing. A zip with one byte changed in one track placed the intact track and reported the other as damaged.

A bundle can also carry **only the payload**. `--payload-only` sends no audio; each encoding carries the catalogue's recorded `sha256`, and `--sha256-file` selects encodings by the byte hashes a phone found in its own storage. A receiver makes each file it holds as tags-only whole *where it lies* `[REQ-AND-260]`, and copies nothing. Such a payload may come **in parts**, `payload-001.json`, `payload-002.json`, … (`--part-size`), so a phone parses a few MB at a time rather than tens. Acceptance stays per bundle: every part is checked before any is written `[SPEC-PL-070]`. A found file unchanged in size and age since its scan is not hashed again, and one that has changed is checked first, and left as it is if its bytes no longer match.

**`[SPEC-PL-097]` A payload carries the library's retired keys.** `aliases` is a
list of `{old, new, generator}`, every row of `audio_md5_aliases`
`[SPEC-RLK-155]`, not only those of the encodings sent, and in every part: a
receiver may hold a file under an old key that this bundle does not carry. The
importer applies them before it looks any key up. It rewrites the key in every
table keyed by it, in one transaction, and records the pair in its own
`audio_md5_aliases`. It rewrites only where the old key is held and the new one
is not; both held is left alone and logged. Absent where the library was never
re-keyed; ignored by an older receiver, which is no worse off than before.
*Added 2026-09-27, when the phone held 60 of the 61 keys the re-key retired.*

**`[SPEC-PL-098]` A replacement the system refuses is done with the user's leave.** Android lets an app overwrite only
files it created, so replacing a rewritten file the phone found for itself `[REQ-AND-250]` fails with `EPERM`. The
importer reports each refusal in full: the phone's copy, the staged file and its byte hash. The app finds each copy in
the media store and asks leave in Android's own dialog (`MediaStore.createWriteRequest`), keeping staging meanwhile.
Allowed, it writes each replacement through the media store, which honours that leave, and imports the same bundle
again. That checks the bytes, and brings the catalogue's record up to date, since a copy already holding the payload's
bytes has its row made to agree. Refused, nothing changes. Either way staging is removed. *Measured 2026-09-27 on the
Moto G:* one file, both answers, as described in `[REQ-AND-250]`.

---

## 6. Open

1. **`[SPEC-PL-100]` `flavor.accuracy` is `NULL` on all 578,452 rows.** `[SPEC-SC-070]` says it carries the model's measured error into the distance metric `[SPEC-FD-120]`, populated from the model manifest, and nothing has ever populated it. The payload carries the field; today it carries nothing in it. Whether the importer should fill it from its *own* manifest — the accuracies are a property of the model, not the recording — is unsettled and probably yes.
2. **`[SPEC-PL-105]` Releases and cover art travel.** *Emitted since 2026-09-27.* `releases` lists, for the payload's recordings, each one's chosen release and each of its releases with a front cover: what the player's cover lookup needs, not the ~37 releases per recording the catalogue knows of. Each carries its tracks for these recordings only, and a `cover` naming `covers/<release>-<side>.<ext>` with the image's `sha256`. In that name, each character of the release outside `A-Za-z0-9._-` is a `-`, so a local edition's `local:release:<hex>` `[SPEC-FIN-090]` travels as `covers/local-release-<hex>-front.jpg`. Windows refuses a `:` in a file name, as a phone's or a stick's FAT does: bose's export of 2026-11-24 failed at its first such cover. The release keeps its own id; a receiver reads the picture by `file` and never rebuilds the name from the id, and two pictures the rule would put in one file are refused at export. The image travels as that file beside the payload, never inside it, and `export_bundle.py --no-covers` sends the releases without it. The importer upserts releases, links a track only to a recording it holds, and stores a cover only if its bytes match the hash. It adds the columns an older catalogue lacks: the phone's `releases` had four of ten, and `release_recordings` had no `chosen`. On a phone this archive is the only cover source a bundle can add, since Android keeps pictures out of `Music/` (133 of 133 refused on the Moto G) `[REQ-AND-205]`. A host that may write there also places each cover beside its audio, with `place_covers`: `cover.jpg` and `back.jpg`, only in a folder that is that release's alone, and never over a cover already there. `import_bundle --apply` does this. Measured 2026-09-27: 60 files took 39 pictures (2.3 MB), and on the Moto G the player's own lookup then gave 123 passages exactly the hub's front cover. Additive `[SPEC-PL-065]`.

3. **`[SPEC-PL-106]` A file's own cover travels on its encoding.** *Emitted since 2026-09-27.* A file with no release has a cover of its own in `file_art`, by its signature `[SPEC-COV-040]`. It travels as an encoding's `cover`, in the same shape as a release's, naming `covers/file-<audio_md5>-<side>.<ext>`. The importer stores it in `file_art` under the same hash check. `--no-covers` drops it with the rest. Additive `[SPEC-PL-065]`.

4. **`[SPEC-PL-107]` A mesh member asks for its catalogue updates, and is sent only what changed.** *Built 2026-09-28* (`tools/member_updates.py`, and the phone's "Get catalogue updates from the hub"). This is what a payload-only bundle carried by hand did `[SPEC-PL-095]`, asked for over the members' channel `[SPEC-MTR-200]`:
   - **The ask:** the phone sends a manifest of its catalogue's files, by byte hash and signature.
   - **The difference:** the hub builds the payload for the files it knows, and takes a digest of each file's share: its encoding, the recordings it credits, those recordings' releases (tracks narrowed to them) with their covers' hashes, and its own cover. A file whose digest differs from the one last delivered to that phone goes into a payload-only bundle, made by the same `export_bundle.py`. The phone can also ask for all of it.
   - **The import:** the phone imports with the importer every bundle goes through. Only its acknowledgement records the digests as delivered.

   *Measured on the Moto G:* the first ask sent all 5,649 files it shares with the hub, a 209 MB bundle that is mostly covers. It was prepared, fetched, checked by hash and imported in about four minutes, and all 5,649 were unchanged, which confirms the phone was current. Asked again, the answer was "up to date", prepared in about 9 s.

5. **`[SPEC-PL-108]` A file already held takes the passages' recordings the payload credits.** *Built 2026-10-14.* Until then the importer wrote a held file's recordings, its hold and its release, and left which recording each passage is as it was -- so a track re-identified on Vipunen never reached a phone or a speaker by a bundle, however often it was sent. Found by the review of 2026-10-14, after Woodstock's and *An American Treasure*'s second discs were re-linked `[SPEC-CDI-099]`. A payload passage is matched to the one here by its exact span, as a hold is `[SPEC-HOLD-080]`, and its recordings replace this library's: they were decided on Vipunen. A passage the payload gives no `recordings` says nothing; one with no span matching is not guessed at, and its file is named in the report. The importer's report, `import_bundle`'s output and the phone's both count the passages corrected.
6. **`[SPEC-PL-109]` A member update is taken as delivered only where it landed.** *Built 2026-10-14.* The phone's acknowledgement names the files whose credited passages it had no span for -- a boundary moved on Vipunen, which no bundle carries to a file already held -- and `member_updates.delivered()` records every other file's digest, not those: the next ask offers them again, and the status names them (`not_delivered`). An app from before this does not name them; its update is taken as delivered as before, and the status says the app did not say (`credits_unreported`). Until 2026-11-25 a boundary moved on Vipunen did not reach a held file, and this made that visible rather than silent; `[SPEC-PL-111]` now carries it.

7. **`[SPEC-PL-110]` A file already held takes the uid a passage of it lacks.** *Built 2026-11-17.* A passage a bundle from before passage uids brought has none, and nothing else gives it one `[IMPL-UID-061]`. A payload passage carrying its uid and birth key is matched to the one here without a uid by its exact span, the hub's now or failing that the one it was born at, and only where exactly one has it. The uid is checked against its birth key, as a new passage's is, and one this library already holds is never given to a second. A file still holding a passage without a uid is named in the report. The importer's report, `import_bundle`'s output and the phone's import log line count the uids filled; the phone's app does not yet show them.

8. **`[SPEC-PL-111]` A file already held takes the hub's timing for a passage it finds by its uid.** *Built 2026-11-25.* A passage keeps its uid through every boundary edit `[SPEC-UID-030]`, so the uid finds the passage here where the span the edit moved cannot. Found the same day: the Pixel 7a held 439 passages at their ends from before the 6 Nov fix, up to 104 s short, and no update had moved them. The payload's start and end replace this library's, with what is measured on that span: lead-in and lead-out, gain, fades and boundary source. A column the payload does not carry is left as it is here. A span another passage here already has is left alone, as is a uid here on another file or kind, and the file is named. This runs first, so a hold `[SPEC-HOLD-080]` and the recordings `[SPEC-PL-108]` find the passage at its new span. Both now find a passage by its uid where the payload sends one. By span, they find only a passage without a uid of its own: one with another uid is another passage, and is never written for this one. The importer's report, `import_bundle`'s output and the phone's import log line count the timings taken. *Measured 2026-11-25:* offline, on a copy of the Pixel 7a's catalogue, the hub's payload for its 227 such files gave all 439 passages the hub's timing, and changed no other passage and no number. On the Moto G itself, `0.1+029f897` imported the payload for its 274 such files. Read from its disk, all 530 of its moved passages hold the hub's timing. So do 27 more in the same files, whose span already matched but whose lead-in and lead-out the hub had measured since. One file the phone's scan held tags-only was made whole `[REQ-AND-260]`: its passage took a new number and kept its uid. An import started from outside, with the player not running, writes nothing to the app's log, so the disk was the evidence.

---

**Traceability:** `[SPEC-PL-010..111]` · satisfies `[REQ-PORT-110]`, `[REQ-PORT-130]` · derived from `[SPEC-DF-050]`, `[SPEC-DF-065]`, `[SPEC-DF-093]`, `[SPEC-SUI-165]`, `[SPEC-SUI-180]`
