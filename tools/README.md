# `tools/` — Vipunen

Everything here is Vipunen: the library-building side of Lempi, Python, AGPL-3.0-or-later — see [GUIDE002 §2](../docs/GUIDE002-rearchitecture-plan.md#2-architectural-decisions) (`[GDE-ARC-010]`) for why it's a separate entity from `player/`. 134 files in one flat directory with no subpackages, 128 of them `.py`; this index exists so "where is the code that does X" has an answer without moving anything, per `[GDE-CHT-040]`'s scope discipline — restructuring into subpackages was considered and set aside precisely because the flat layout is what every doc's CLI example, every path Vipunen's own job runner builds, and every `test_*.py`'s import already assume.

Each script is run directly — `python tools/<script>.py --help` for its own arguments — and most carry a runnable example in their own module docstring. `test_<name>.py` beside `<name>.py` is that module's own tests, run the same way (`python` on it, from `tools/`); a handful of `test_console_*.py` files test slices of `console.py` instead of a same-named module. **`pytest` is not the runner here and reports 59 errors if you try it** — every one of them `fixture 'tmp' not found`, because these files pass their own temporary directory in from a `__main__` block rather than taking a pytest fixture. The tests are fine; the runner is wrong. Fifty-two of the 53 pass when run directly with no arguments; the fifty-third, `test_split_parity.py`, is a harness rather than a self-contained test — it takes `--pair DIR --whole lempi.db` and runs the read-only tools against both database shapes to compare their answers (`HOWTO.md` §3b). Run bare it exits 2 on its own argument parser, which is not a failure of anything it tests.

---

## Console & orchestration

The Vipunen console — a local web UI over the library, and the job runner it drives. Stage 2/3 of [IMPL003](../docs/IMPL003-vipunen-console-build.md).

| script | what |
| :--- | :--- |
| `console.py` | The console itself: read-only views (library, folder, profile), plus the routes that submit jobs and the one deliberate write exception `[SPEC-DF-116..117]`. |
| `jobs.py` | Runs one job at a time as a subprocess — the same CLI a person would run by hand — and reports its progress back to the console `[SPEC-SUI-080]`. |
| `lempi_control.py` | Everything that talks to the co-resident player's own process or HTTP API: liveness, capability and staleness checks, starting it, signaling a flag write `[SPEC-SUI-170]`, `[SPEC-SUI-227]`. |
| `console_web/` | The console's own HTML/CSS/JS, served by `console.py` — not Python, listed here because it's the other half of the same UI. |

## Ingest & library building

Bringing audio into the library and keeping its schema current.

| script | what |
| :--- | :--- |
| `ingest_folder.py` | Bring a folder of audio into the library `[REQ-LIB-100]`. |
| `extract_library.py` | Extract lowlevel features and classify them into flavor `[LOG-FEX-102]`. |
| `fingerprint_ids.py` | Check every recording MBID against the audio itself `[REQ-LIB-165]`. |
| `verify_ids.py` | Are the recording MBIDs on these passages actually right? |
| `segment_dao.py` | Segment a disc-at-once capture into its tracks — grid search, DP assembly, RMS fallback, extra-track merging `[SPEC-SA-070]`, `[SPEC024]`. |
| `analyze_amplitude.py` | Automatic lead-in/lead-out detection `[SPEC-SA-075]`, with the parameters in `player/src/web/boundary-params.json` that the waveform editor tunes `[SPEC-SUI-229]`. |
| `backfill_album_cuts.py` | Give an old radio-only passage the album twin it never got `[SPEC-SA-110]`. |
| `backfill_file_tags.py` | Re-read tags for a file whose `file_tags` row came back entirely empty. |
| `repair_durations.py` | Repair `files.duration_ms` from the decoded length `[REQ-LIB-145]`. |
| `repair_passage_ends.py` | Repair a passage that stops before the music does: radio ends where the fade gets quiet, album reaches the file's edge or its neighbour `[SPEC-SA-112]`. A rehearsal unless told `--write`. |
| `audio_duration.py` | A file's real, decoded duration — never a header/bitrate estimate. |
| `add_fade_columns.py` | Schema migration: add the fade columns to `passages` `[SPEC-SUI-226]`. |
| `rename_recording_time_scale.py` | Schema migration: rename a `listener_settings` column. |
| `migrate_mulib.py` | Migrate MuLibPlay's database into the Lempi schema `[GDE-PHS-010]`. |
| `migrate_mulib_art.py` | Bring MuLibPlay's hand-curated album art into `cover_art`. |

## Identification & release matching

Resolving what a file actually is, against MusicBrainz.

| script | what |
| :--- | :--- |
| `choose_release.py` | Which release is a file actually from? Vipunen S3, selection half. |
| `fetch_releases.py` | Fill `releases` and `release_recordings` `[SPEC-SA-030]`. Vipunen S3, release half. |
| `fetch_chosen_tracks.py` | The track listing of each chosen release. Vipunen S3, third pass. |
| `suggest_release.py` | Suggest a MusicBrainz release for a folder of already-split files. |
| `fetch_cover_art.py` | Fetch missing cover art from the Cover Art Archive `[REQ-VIS-170]`. |
| `fetch_release_credits.py` | Fill `releases.artist_credit` for the releases Browse names albums after `[REQ-VIS-183]`. |
| `relink_cd_disc.py` | Re-link a CD's tracks catalogued as another disc's recordings to the disc they are `[SPEC-CDI-099]`. |
| `portable_names.py` | One fold, one cleaner and one placer for every music path: a name each host holds as one, spelled as the folder already there spells it, and read back from the disk `[SPEC-PNM-010..030]`. Its cases are `fixtures/names/fold.tsv`. |
| `artist_folders.py` | Each artist one folder, named from its MusicBrainz sort name: `names` reads the sort names into `data/artist_names.db`, `plan` says what would move, `commit` moves and rewrites the paths with a journal, `resume` and `undo` finish or reverse a run `[SPEC-PNM-100..120]`. `hub-map` on the hub, then `plan --hub-layout` on a node, puts a catalogued file loose in its music folder where the hub keeps it `[SPEC-PNM-125]`. Also the artist folder the CD import and induction file new music under. |
| `check_names.py` | The names check, read-only: one folder spelled two ways, a path the disk spells otherwise, fold-equal siblings, an album outside its artist's folder. Exit 0 clean, 1 findings, 2 could not run `[SPEC-PNM-050]`. The console runs it daily and keeps the result beside the pair (`names-check.json`, or `--save` by hand); an export and a star-sync round print it as one line, and are never stopped by it. |
| `backfill_retired.py` | Record the files merges retired before a merge recorded them itself, from a copy of the library taken before each merge `[SPEC-RTF-015]`. |
| `identify_cd_rips.py` | Identify the waiting tracks of CD rips already added, by the rules an add uses now; take a person's pick of edition after the add; `--audit` measures the lookups `[SPEC-CDI-095]`. |
| `import_lyrics.py` | Bring MuLibPlay's lyrics into Lempi `[SPEC-LYR-030]`. |

## Review & sync

Folding reviewed decisions into the library, and syncing them — and flags — between installations `[SPEC006 §9-10]`.

| script | what |
| :--- | :--- |
| `apply_reviews.py` | Fold reviewed id decisions into the library `[REQ-LIB-165]`. |
| `apply_boundary_reviews.py` | Fold reviewed boundary edits into the library `[SPEC021 §5]`. |
| `drop_review_copies.py` | Drop the review copies of `[SPEC-STAR-051]` and the orphan reviews from the hub; the next sync removes them everywhere `[IMPL-UID-044]`. |
| `assign_passage_uids.py` | Give every passage in the hub's catalogue its permanent `passage_uid`, with the index, lineage table and triggers; the next round carries them to the nodes `[IMPL-UID-052]`. Run only in Stage A's window. |
| `drop_dangling_checks.py` | Drop the `id_checks` rows naming a passage the catalogue no longer holds, one of which withholds every node's catalogue patch `[SPEC-NKP-080]`. Both tools keep what they drop with `row_drop.py`. |
| `accept_remote_basis.py` | Accept a remote's current value as this library's new local value for one review. |
| `export_changes.py` / `apply_changes.py` | Export applied edits for a remote installation, and apply them there — the three-way merge core. |
| `export_flags.py` / `import_flags.py` | Export/land flagged recordings and passages between installations. |
| `remote_flags.py` | Fetch a remote's flagged recordings and passages directly, no database copy `[SPEC-DF-119]`. |
| `remote_peek.py` | Read exactly one row from a remote installation over `ssh`, no database copy. |
| `remote_snapshot.py` | Build a tiny local snapshot of exactly what a `changes.json` needs, over targeted reads `[SPEC-DF-120]`. |
| `push_file_tags.py` | Push locally-known `file_tags` to a remote whose own copy is behind. |
| `star_merge.py` | Merge every node's snapshot into the hub's pair, and write each node's own copy `[SPEC046]`. Plays are never merged `[REQ-PD-113]`. |
| `star_patch.py` | Turn a node's snapshot and its copy into a patch; on the node, apply it only where nothing changed since, and back up, restore or fingerprint a live database `[SPEC-STAR-080]`. |
| `star_distribute.py` | The ssh node path, a manual tool since 2026-10-04 `[SPEC-STAR-100]`: carry the patches to one node: rehearse read-only against its live files, then `--commit` with the node's current pair kept as a backup there. |
| `star_sync.py` | The routine sync, one command per stage (`snapshot`, `merge`, `items`, `verdict`, `approve-all`, `patch`, `rehearse`, `commit`), every node reached by signed request `[SPEC-STAR-100]`; refuses a commit until every conflict has a verdict `[SPEC-STAR-116]`. Plus the hub's daily `backup` and a `status` that fails when it goes stale `[SPEC-STAR-085..087]`. Reads `fleet/star-plan.json`. |
| `pair_journal.py` | Says the journal mode of each half of a pair, and with `--wal` sets it to WAL after backing both up -- the player stopped first. The hub's pair was in rollback-journal mode until 2026-11-12, where one long read shuts out every write `[SPEC-STAR-106]`. Exit 0 both WAL, 1 one is not, 2 it could not run. A node's own listener is set by its player at each start, from a build of 2026-11-13 `[SPEC-STAR-107]`; this is for the hub's pair. Not for a catalogue on a read-only mount. |
| `sync_console.py` | What the console's `/sync` page knows: where a run stands, its conflicts in words and in pages, verdicts, and what blocks a commit `[SPEC-STAR-120]`. |
| `hub_backup.cmd` | What Task Scheduler runs each night at 03:30: `star_sync.py … backup` -- the backup and the re-read of its objects -- then `verify_library.py`, with a message on screen if either fails `[SPEC-STAR-086]`. |
| `hub_mirror.cmd` | What Task Scheduler runs every quarter hour, without a window: `star_sync.py … mirror`, the backup's mirror brought up to date whenever it can be reached `[SPEC-STAR-088]`. |
| `install_hub_tasks.ps1` | Creates or updates the hub's two scheduled tasks, *Lempi hub backup* and *Lempi hub mirror* -- run once on a new or rebuilt hub ([GUIDE039](../docs/GUIDE039-running-the-star-sync.md)). |
| `verify_library.py` | Every catalogued file re-hashed against its recorded SHA-256: ok, re-tagged, damaged, missing, unreadable; each rip's recorded sidecars read again; audio no row claims listed as strays, the CD inbox apart; read-only, the result kept in `data/verify/` `[GDE-INT-115]`, `[GDE-INT-175]`. |
| `sidecars.py` | A CD rip's log, AccurateRip report and CUE sheet, hashed into `ingest_decisions` when the rip is added; `--adopt` records those already in the library, as they are today `[GDE-INT-175]`. |
| `catalogue_integrity.py` | A catalogue row that names a row the catalogue does not hold: found at the star merge, left, removed or repaired from a node as a person decides, and carried by the commit `[SPEC070]`. |
| `bundle_ledger.py` | What each applied send touched on each speaker (`sync/bundled.json`), for the next star sync to ask that speaker about `[SPEC-STAR-945]`. |

## Flavor extraction & classifier training

The Gaia/Stage B pipeline — reproducing AcousticBrainz's own extraction chain locally, per [GUIDE003](../docs/GUIDE003-feature-extraction-strategy.md). The biggest cluster here, matching `[GDE-PHS-000]`'s billing as the project's highest-risk unknown.

| script | what |
| :--- | :--- |
| `gaia_classify.py` | Classify lowlevel features into the 71-dimension flavor vector. |
| `gaia_history.py` | Read Gaia `.history` transformation chains. |
| `gaia_predict.py` | Apply a Gaia chain to lowlevel features, and check it against the reference. |
| `model_store.py` | Persistence for the Stage B distilled classifiers. |
| `train_stageb.py` | Distil AcousticBrainz's highlevel classifiers. Route 3, step 2. |
| `train_final.py` | Retrain the final Stage B model selection and persist it. |
| `build_stageb_dataset.py` | Build the paired lowlevel → highlevel dataset. Route 3, step 1. |
| `stageb_iter2.py`, `stageb_iter3.py`, `stageb_iter4.py`, `stageb_iter5.py` | Successive Stage B iterations, each building on the last's confirmed findings. |
| `derive_constants.py` | Re-derive the flavor constants on locally extracted values `[SPEC-FD-090]`. |
| `pool_params.py` | Re-derive the pool parameters against the local library `[SPEC-DIR-200]`. |
| `ab_harvest.py` | Tier 0 harvest: extract library flavor vectors from the archived AcousticBrainz dumps. |
| `passage_duration_experiment.py` | Does slice duration degrade flavor? `[SPEC-SA-090]` |
| `provenance_consistency_test.py` | Does provenance consistency beat per-track accuracy? `[SPEC-FD-130]` |
| `recompute_floor.py` | Recompute the reproducibility floor on our own library. |

## Export & portability

| script | what |
| :--- | :--- |
| `export_bundle.py` | Build a bundle for a remote Lempi `[SPEC-SUI-095]`, `[SPEC014]`; `--zip` also writes it as one file, for a phone `[SPEC-PL-095]`. Refuses, before copying, audio under no `--root` given, which would land loose `[SPEC-PNM-047]`, and one name in two spellings `[SPEC-PNM-045]`. |
| `payload.py` | Build the derived-data payload that travels between installations `[SPEC014]`. |

## Everything else

| script | what |
| :--- | :--- |
| `check_docs.py` | Documentation governance checks `[GOV-DOC-010..040]`. |
| `check_forbidden_names.py` | Fails if a retired project name appears outside the one file allowed to record it `[GOV-FBN-010..020]`. |
| `echo_skew.py` | How far apart two echo nodes really are, sampled continuously from each node's own anchor `[GDE-ARC-037]`. Replaces `echo_skew.sh` for anything longer than a spot check. `--clocks` asks each node's own chrony what its clock error is, so a reading is never ambiguous about clock-versus-audio `[GDE-ARC-038]`. |
| `lempi_db.py` | Opens a database whichever shape it is, a whole file or either half of a split pair with the other attached `[IMPL-DBSPLIT-025]`. Its `sqlite_uri` is the one place here a SQLite address is written: a path's `#`, `?` and `%` are escaped, since an address put together by hand names another file where the path holds one. `test_sqlite_uri.py` refuses a new one written by hand. |
| `load_occasions.py` | Load MuLibPlay's four seasonal curves as data `[SPEC-DIR-134]`. |
| `secret.py` | Where credentials come from, in one place. |
| `staged.py` | What a commit stages, read one way by the pre-commit checks (`check_exec_bits.py`, `check_fleet_leaks.py`, `check_joined_lines.py`): the lines it adds, checked against git's own count whatever the user's diff config, and their exit codes -- 1 a finding, 2 the check could not look. A new check that reads the staged diff uses this rather than parsing `+++ b/` itself, which is how two checks once read nothing and passed. |
| `tool_io.py` | `say` and `sha256_file`, which 53 tools and three had each written for themselves until 2026-12-10. `say` prints whatever the console's code page, so a title it cannot show is a `?`, not a crash. A database helper goes in `lempi_db.py` instead, `has_column` among them. `star_patch.py` keeps its own copies, since it is uploaded alone to each node. |
