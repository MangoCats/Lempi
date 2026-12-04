-- Lempi database schema. Executable form of SPEC008 [SPEC-SC-010..120].
--
-- Governing rules, restated because they are easy to erode:
--   * lempi.db is a CACHE, never a source [SPEC-SC-010]. Everything except
--     listener_* re-derives from audio.
--   * No field without a consumer [SPEC-SC-015]. MuLibPlay carried six columns
--     NULL for 8,116 rows across six years; none are reproduced here.
--   * Class D is segregated behind the listener_ prefix [SPEC-SC-020] so the
--     export contract is a table-set selection, not a per-column judgement.
--   * Provenance is non-nullable wherever a value was derived [SPEC-SC-025].

PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

-- ============================================================ identity spine

-- Encoding scope. audio_md5 is the MD5 of the encoded audio stream with
-- container and tags excluded, so it survives retagging, renaming and moving
-- [SPEC-DF-020]. Computed by `hash_audio` (symphonia) [SPEC-RLK-152];
-- `md5_generator` names the hasher of each row.
CREATE TABLE IF NOT EXISTS files (
    file_id      INTEGER PRIMARY KEY,
    audio_md5    TEXT    NOT NULL UNIQUE,
    path         TEXT    NOT NULL,          -- machine scope; never transported
    size_bytes   INTEGER NOT NULL,
    mtime        REAL    NOT NULL,
    format       TEXT    NOT NULL,
    duration_ms  INTEGER NOT NULL,
    first_seen   TEXT    NOT NULL,
    last_seen    TEXT    NOT NULL,
    -- Which hasher produced `audio_md5`, as `name@version` -- `symphonia@0.5.5`
    -- [SPEC-RLK-152], [SPEC-SC-038].
    --
    -- `audio_md5` keys four tables and is treated as a stable identity, but it
    -- implements no standard: it is whatever the demuxer that computed it did.
    -- The incumbent values are an Essentia/libav artefact [SPEC-RLK-080], and
    -- an ffmpeg upgrade could in principle orphan rows with nothing reporting
    -- it as anything but missing music. This makes such a disagreement
    -- diagnosable instead.
    --
    -- **NULL means the row predates this column, and stays NULL.** No
    -- back-annotation: the generator of a value written before anyone recorded
    -- it is an inference, and an inferred provenance is worth less than an
    -- absent one. Same rule as `listener_play_history.selected_by`.
    md5_generator TEXT,
    -- SHA-256 of the file's bytes [REQ-AND-960], [SPEC-PL-087]. Not identity
    -- -- a rewritten tag changes it -- but the one fingerprint a phone can
    -- compute, so Vipunen can tell a phone exactly which of its files it holds
    -- already. Set at induction (tools/ingest_folder.py) and by a bundle
    -- import that verified it; tools/add_byte_hashes.py fills existing rows.
    -- NULL means not yet hashed.
    sha256        TEXT,
    -- 1: decode this file with its MP3 encoder delay and padding trimmed
    -- [SPEC-AGN-062], so a position in it is the audio's own -- the CUE's, and
    -- ffmpeg's. Set only by the CD import (tools/ingest_cd.py) for the files it
    -- writes, and carried to a speaker in its bundle. NULL: decoded as every
    -- file was before 2026-10-30, 1,105 samples early, which is what every
    -- boundary already on it -- some set by ear -- was set against.
    gapless       INTEGER
);
CREATE INDEX IF NOT EXISTS files_path ON files(path);
CREATE INDEX IF NOT EXISTS files_sha256 ON files(sha256);

-- The file's own tags, as read from the container. Encoding scope, and part of
-- the library rather than a cache: the player resolves a display name
-- MusicBrainz -> tag -> filename, so for audio with no MusicBrainz entry this
-- is the ONLY place an artist name exists [SPEC-PL-050]. It is why tags travel
-- in a payload, and why a library built from this file could not receive one
-- until the table was named here -- added 2026-08-20, when a bundle import into
-- a fresh schema failed on "no such table: file_tags".
CREATE TABLE IF NOT EXISTS file_tags (
    file_id     INTEGER PRIMARY KEY REFERENCES files(file_id) ON DELETE CASCADE,
    title       TEXT,
    artist      TEXT,
    album       TEXT,
    track_no    INTEGER,
    disc_no     INTEGER,
    has_art     INTEGER NOT NULL DEFAULT 0,
    scanned_at  INTEGER NOT NULL
);

-- Recording scope: this music, any encoding. Portable across installations.
-- mbid is a MusicBrainz recording MBID, or 'local:audio:<md5>' where
-- identification has not happened -- unidentified audio must still be
-- playable [ENT-MP-035].
CREATE TABLE IF NOT EXISTS recordings (
    mbid       TEXT PRIMARY KEY,
    title      TEXT NOT NULL,
    length_ms  INTEGER,
    source     TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS artists (
    mbid       TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    sort_name  TEXT,
    source     TEXT NOT NULL
);

-- The six after `source` are what `fetch_releases.py` and `choose_release.py`
-- read a release by -- an album or a compilation, official or not. They were
-- added to every library by those tools and missing here until 2026-10-02.
-- `artist_credit` is the release's own credit, as MusicBrainz writes it,
-- joins and all: what Browse shows an album under [REQ-VIS-183] -- "Various
-- Artists" for Woodstock, not whoever sings its first track. Said here, not
-- inside the table: SQLite keeps a comment there in the table's own SQL, and
-- one after the last column made `DROP COLUMN` fail with "incomplete input".
CREATE TABLE IF NOT EXISTS releases (
    mbid             TEXT PRIMARY KEY,
    title            TEXT NOT NULL,
    release_date     TEXT,
    source           TEXT NOT NULL,
    release_group    TEXT,
    status           TEXT,
    primary_type     TEXT,
    secondary_types  TEXT,
    country          TEXT,
    track_count      INTEGER,
    artist_credit    TEXT
);

-- ================================================================= passages

-- Each recording in each file yields TWO passages [SPEC-SC-040]: 'album' with
-- full boundaries, and 'radio' trimmed with segue points and gain. The Program
-- Director selects only 'radio' [REQ-PD-120].
CREATE TABLE IF NOT EXISTS passages (
    passage_id    INTEGER PRIMARY KEY,
    file_id       INTEGER NOT NULL REFERENCES files(file_id) ON DELETE CASCADE,
    kind          TEXT    NOT NULL CHECK (kind IN ('album','radio')),
    start_ms      INTEGER NOT NULL,
    end_ms        INTEGER NOT NULL,
    lead_in_ms    INTEGER,
    lead_out_ms   INTEGER,
    gain_db       REAL,
    -- 'manual' outranks everything and is never silently recomputed
    boundary_src  TEXT    NOT NULL,
    -- This passage's own volume envelope [SPEC-SC-046], [SPEC-SUI-226].
    -- Missing here until 2026-09-26, while tools/add_fade_columns.py added
    -- them to every existing library: a library built from this file could
    -- not refill its queue at all, which the Android spike found.
    fade_in_ms     INTEGER NOT NULL DEFAULT 20,
    fade_out_ms    INTEGER NOT NULL DEFAULT 20,
    fade_in_curve  TEXT    NOT NULL DEFAULT 'exponential',
    fade_out_curve TEXT    NOT NULL DEFAULT 'exponential',
    -- Held back from the Program Director, and why: a damaged rip, or a
    -- person's choice [SPEC-HOLD-010]. NULL or empty: the Director may pick it.
    -- A person can still play it on purpose. Added to an existing library by
    -- tools/passage_hold.py, and to a speaker's by star_patch.py.
    director_hold  TEXT,
    -- The passage's permanent identity, the same on every installation
    -- [SPEC-UID-030]: the first 128 bits of SHA-256 over its birth key, as 32
    -- hex characters. The birth key is the passage as it was first written,
    -- and nothing changes it: a boundary edit moves start_ms/end_ms, never
    -- these. Given by tools/passage_uid.py on the hub and by the player for a
    -- passage born on a node; never computed for one the hub already has
    -- [IMPL-UID-052]. The listener names a passage by this and only this
    -- [IMPL-UID-060]. The hub's catalogue also has two triggers refusing a
    -- passage without one; a node's has none, since its bundle import writes
    -- the passage first and its uid after (tools/assign_passage_uids.py).
    passage_uid    TEXT,
    birth_md5      TEXT,
    birth_kind     TEXT,
    birth_start_ms INTEGER,
    birth_end_ms   INTEGER,
    birth_salt     INTEGER,
    CHECK (end_ms > start_ms)
);
CREATE INDEX IF NOT EXISTS passages_file ON passages(file_id);
CREATE UNIQUE INDEX IF NOT EXISTS passages_span ON passages(file_id, kind, start_ms, end_ms);
CREATE UNIQUE INDEX IF NOT EXISTS passages_uid ON passages(passage_uid);

-- Many-to-many with weights: a passage may hold a medley, a recording may
-- appear in many files. No rows here == unidentified, which is legal.
CREATE TABLE IF NOT EXISTS passage_recordings (
    passage_id  INTEGER NOT NULL REFERENCES passages(passage_id) ON DELETE CASCADE,
    mbid        TEXT    NOT NULL REFERENCES recordings(mbid),
    weight      REAL    NOT NULL DEFAULT 1.0,
    source      TEXT    NOT NULL,
    PRIMARY KEY (passage_id, mbid)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS recording_artists (
    mbid         TEXT NOT NULL REFERENCES recordings(mbid) ON DELETE CASCADE,
    artist_mbid  TEXT NOT NULL REFERENCES artists(mbid),
    weight       REAL NOT NULL DEFAULT 1.0,
    source       TEXT NOT NULL,
    PRIMARY KEY (mbid, artist_mbid)
) WITHOUT ROWID;

-- `chosen` marks the one release that names a recording's album -- Browse by
-- Album and the cover lookup both order by it, and a library made from this
-- file alone failed there until 2026-10-02, when it was added here. `disc`
-- and `track_length_ms` are the release's own numbering and timing. All
-- three in the order the tools append them to an existing library.
CREATE TABLE IF NOT EXISTS release_recordings (
    release_mbid     TEXT NOT NULL REFERENCES releases(mbid) ON DELETE CASCADE,
    mbid             TEXT NOT NULL REFERENCES recordings(mbid) ON DELETE CASCADE,
    position         INTEGER,
    source           TEXT NOT NULL,
    track_length_ms  INTEGER,
    chosen           INTEGER DEFAULT 0,
    disc             INTEGER,
    PRIMARY KEY (release_mbid, mbid)
) WITHOUT ROWID;

-- The release each FILE was taken from [SPEC-SC-125] -- the disc a rip came
-- off, the album a folder holds. A recording is on many releases, and a
-- chosen one per recording files every copy of a hit under one album; this
-- names the album a passage is shown under, its track number and its cover,
-- before the recording's chosen release. Keyed by audio_md5, as file_art is,
-- so it travels. `source`: cd:import, folder:match, manual.
CREATE TABLE IF NOT EXISTS file_releases (
    audio_md5     TEXT PRIMARY KEY,
    release_mbid  TEXT NOT NULL,
    source        TEXT NOT NULL,
    decided_at    TEXT
);

-- Covers, from the catalogue alone [SPEC-COV-010]: a release's front and
-- back, and a file's own where no release covers it [SPEC-COV-040].
-- `caa_asked_at` is when the Cover Art Archive was last asked [SPEC-COV-060].
CREATE TABLE IF NOT EXISTS cover_art (
    release_mbid  TEXT PRIMARY KEY,
    front         BLOB,
    back          BLOB,
    source        TEXT NOT NULL,
    fetched_at    TEXT NOT NULL,
    caa_asked_at  TEXT
);
CREATE TABLE IF NOT EXISTS file_art (
    audio_md5   TEXT PRIMARY KEY,
    front       BLOB,
    back        BLOB,
    source      TEXT NOT NULL,
    fetched_at  TEXT NOT NULL
);

-- Related recordings: block and damp each other in selection [SPEC-DIR-115].
-- Superseded for same-song blocking by `works`/`recording_works` [GDE-WRK-037],
-- which does it by identity rather than by a graded pairwise relation. Kept
-- because a graded relation is still the only way to express "related, but
-- weaker", which identity cannot.
CREATE TABLE IF NOT EXISTS recording_relations (
    mbid          TEXT NOT NULL REFERENCES recordings(mbid) ON DELETE CASCADE,
    related_mbid  TEXT NOT NULL REFERENCES recordings(mbid) ON DELETE CASCADE,
    strength      REAL NOT NULL DEFAULT 1.0,
    source        TEXT NOT NULL,
    PRIMARY KEY (mbid, related_mbid)
) WITHOUT ROWID;

-- A MusicBrainz Work is the song; a Recording is one rendering of it. The
-- third and widest identity tier selection blocks on [GDE-WRK-035]: hearing
-- any passage of a work holds every other passage of that work.
CREATE TABLE IF NOT EXISTS works (
    mbid   TEXT PRIMARY KEY,
    title  TEXT,
    source TEXT NOT NULL
) WITHOUT ROWID;

-- Many-to-many on purpose: a medley performs several works, and 68 of this
-- library's recordings link to more than one [GDE-WRK-070].
CREATE TABLE IF NOT EXISTS recording_works (
    mbid       TEXT NOT NULL REFERENCES recordings(mbid) ON DELETE CASCADE,
    work_mbid  TEXT NOT NULL REFERENCES works(mbid) ON DELETE CASCADE,
    source     TEXT NOT NULL,
    PRIMARY KEY (mbid, work_mbid)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS recording_works_by_work ON recording_works(work_mbid);

-- =================================================================== flavor

-- Long and narrow, not 71 columns [SPEC-SC-060]: partial vectors are normal,
-- provenance is per characteristic, and user-defined characteristics must be
-- addable without DDL changes.
CREATE TABLE IF NOT EXISTS flavor (
    subject_kind    TEXT NOT NULL CHECK (subject_kind IN ('recording','passage')),
    subject_id      TEXT NOT NULL,
    characteristic  TEXT NOT NULL,
    class           TEXT NOT NULL,
    value           REAL NOT NULL CHECK (value >= 0.0 AND value <= 1.0),
    source          TEXT NOT NULL,
    accuracy        REAL,                   -- measured err/beta [SPEC-FD-120]
    PRIMARY KEY (subject_kind, subject_id, characteristic, class)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS flavor_subject ON flavor(subject_kind, subject_id);

-- Corpus constants for the distance metric [SPEC-FD-052]. Stored, not hardcoded:
-- beta is a property of the corpus being searched, and measuring it on the wrong
-- corpus has already produced two wrong answers [LOG-I6-030].
CREATE TABLE IF NOT EXISTS flavor_constants (
    characteristic  TEXT PRIMARY KEY,
    beta            REAL NOT NULL,
    reliability     REAL NOT NULL,
    measured_on     TEXT NOT NULL,
    measured_at     TEXT NOT NULL
) WITHOUT ROWID;

-- ============================================================ derivation cache

-- The most valuable table here [SPEC-SC-080]. Extraction costs ~27 s/track and
-- is the only stage needing audio decode; improving a classifier re-runs
-- classification over these and never re-decodes a user's library.
CREATE TABLE IF NOT EXISTS lowlevel_cache (
    audio_md5     TEXT    NOT NULL,
    start_ms      INTEGER NOT NULL,         -- 0 / -1 == whole file
    end_ms        INTEGER NOT NULL,
    features      BLOB    NOT NULL,         -- zlib-compressed Essentia JSON
    extractor     TEXT    NOT NULL,
    extracted_at  TEXT    NOT NULL,
    PRIMARY KEY (audio_md5, start_ms, end_ms)
) WITHOUT ROWID;

-- The AcoustID key is rate-limited and a single point of failure
-- [SPEC-SA-055]; a re-run must never re-query.
CREATE TABLE IF NOT EXISTS identification_cache (
    audio_md5    TEXT NOT NULL,
    service      TEXT NOT NULL,             -- 'fpcalc' | 'acoustid' | 'musicbrainz'
    request_key  TEXT NOT NULL,
    response     BLOB NOT NULL,
    fetched_at   TEXT NOT NULL,
    PRIMARY KEY (audio_md5, service, request_key)
) WITHOUT ROWID;

-- =========================================================== listener state
-- CLASS D [SPEC-SC-020]. The only irreplaceable data in the system. Never
-- travels with music [SPEC-DF-055]; exported on a schedule [SPEC-DF-094].

-- `selected_by` [REQ-VIS-300] is not in this table's DDL: PlayerStore adds it
-- on open (`ensure_history_columns`), as it does heard_ms/span_ms to an older
-- file. Said here, not after the last column, for the reason `releases` gives.

CREATE TABLE IF NOT EXISTS listener_play_history (
    play_id     INTEGER PRIMARY KEY,
    played_at   INTEGER NOT NULL,           -- unix seconds
    -- The passage by its uid, never its number [IMPL-UID-060]: a number is
    -- its catalogue's own, and this history is read beside other catalogues.
    passage_uid TEXT,
    -- denormalised on purpose: six years of history must survive a rescan
    -- that renumbers passages [SPEC-SC-095]
    mbid        TEXT,
    -- How much of the passage was heard, and how long it was, in ms
    -- [REQ-VIS-250]. NULL on rows written before this column existed -- an
    -- absent percentage, never a claimed 0%.
    heard_ms    INTEGER,
    span_ms     INTEGER
);
CREATE INDEX IF NOT EXISTS listener_play_time ON listener_play_history(played_at);
CREATE INDEX IF NOT EXISTS listener_play_mbid ON listener_play_history(mbid);

-- Words, keyed by the recording rather than the passage [SPEC-LYR-020]. A
-- recording's words do not change because it was ripped twice, and two passages
-- of one recording share them -- the same scope `flavor` and `recordings` use.
--
-- Class C: they travel [SPEC-LYR-025]. Reference data about a recording, not an
-- account of one person's listening.
CREATE TABLE IF NOT EXISTS lyrics (
    mbid       TEXT PRIMARY KEY REFERENCES recordings(mbid),
    text       TEXT NOT NULL,
    source     TEXT NOT NULL,           -- where they came from, e.g. 'mulibplay'
    fetched_at TEXT NOT NULL
);

-- Declining a song is not a play [SPEC-PLAY-010], and this table is why it can
-- still matter. Recorded ONLY so a passage the listener rejected is not offered
-- back immediately [SPEC-PLAY-050]; it feeds no ramp, no artist damping and no
-- count. Class D, never travels [SPEC-DF-055].
--
-- `kind` separates the two ways of declining, because they earn different
-- windows [SPEC-PLAY-055]: 'skip' is a passage stopped after it began sounding,
-- 'dequeue' is one removed from the queue before it ever played.
CREATE TABLE IF NOT EXISTS listener_rejections (
    rejection_id INTEGER PRIMARY KEY,
    rejected_at  INTEGER NOT NULL,          -- unix seconds
    kind         TEXT NOT NULL,             -- 'skip' | 'dequeue'
    passage_uid  TEXT,                      -- by uid [IMPL-UID-060]
    -- denormalised for the same reason as listener_play_history [SPEC-SC-095]
    mbid         TEXT,
    -- Set only for 'skip' -- a 'dequeue' never sounded, so it has no
    -- percentage to report [REQ-VIS-250].
    heard_ms     INTEGER,
    span_ms      INTEGER
);
CREATE INDEX IF NOT EXISTS listener_reject_mbid ON listener_rejections(mbid, kind);

-- rotation/recovery are log-scale: seconds = 10^v * 3600 [SPEC-DIR-110].
-- Defaults when absent: track 2.0/2.6, artist 1.0/1.0, restraint 0.0
-- [SPEC-DIR-120] -- they matter, since only 36% of MuLibPlay tracks were tuned.
CREATE TABLE IF NOT EXISTS listener_preferences (
    subject_kind  TEXT NOT NULL CHECK (subject_kind IN ('recording','artist')),
    subject_id    TEXT NOT NULL,
    rotation      REAL,
    recovery      REAL,
    restraint     REAL,
    updated_at    TEXT NOT NULL,
    PRIMARY KEY (subject_kind, subject_id)
) WITHOUT ROWID;

-- Master multipliers over every block and ramp DURATION [SPEC-DIR-118]. One
-- dial each for artists and recordings: 1.0 is inert, 0.5 halves every
-- window, 2.0 doubles it. Per-subject values are log-scale, so "everything a
-- bit sooner" is not otherwise expressible without editing thousands of rows.
-- The range is enforced here as well as in code -- a stored value out of
-- range would silently change selection everywhere.
--
-- `recording_time_scale` was `track_time_scale` until [SPEC-VOC-010]; an
-- existing database is migrated by `tools/rename_recording_time_scale.py`,
-- not by re-running this file.
CREATE TABLE IF NOT EXISTS listener_settings (
    id                    INTEGER PRIMARY KEY CHECK (id = 1),
    artist_time_scale     REAL NOT NULL DEFAULT 1.0
                          CHECK (artist_time_scale BETWEEN 0.0001 AND 100.0),
    recording_time_scale  REAL NOT NULL DEFAULT 1.0
                          CHECK (recording_time_scale BETWEEN 0.0001 AND 100.0),
    -- Programme start times are wall-clock [SPEC-DIR-180]: a 22:00 programme
    -- means ten at night where the listener is. std has no timezone, so the
    -- appliance stores its offset rather than the player guessing.
    utc_offset_minutes    INTEGER NOT NULL DEFAULT 0
                          CHECK (utc_offset_minutes BETWEEN -1440 AND 1440),
    updated_at            TEXT NOT NULL
);

-- Seasonal curves [SPEC-DIR-130]. Data, not code: a new occasion is rows here
-- plus flavor values, with no edit to the engine. MuLibPlay hardcoded four
-- ([C] [W] [S] [K]) into a switch, which is why it had exactly four.
-- The value side lives in `flavor` -- an occasion IS a user characteristic.
CREATE TABLE IF NOT EXISTS listener_occasions (
    characteristic  TEXT NOT NULL,          -- e.g. 'user.christmas'
    class           TEXT NOT NULL,          -- e.g. 'christmasy'
    interp          TEXT NOT NULL DEFAULT 'step'
                    CHECK (interp IN ('step','linear')),
    -- What a person is offered this as, in the preference panel
    -- [SPEC-PREF-080]. Data for the same reason the curve is: a label can
    -- read properly ("Children's") where the characteristic cannot
    -- ('user.childrens'), and a label can be changed without rewriting every
    -- row that names the characteristic. NULL falls back to the
    -- characteristic's own last segment, title-cased, so an occasion loaded
    -- before this column existed still shows up named rather than blank.
    label           TEXT,
    PRIMARY KEY (characteristic, class)
) WITHOUT ROWID;

-- Control points around a wrapped year. Multiplier must be positive: zero or
-- below would be a suppression the weight product cannot recover from, and
-- negative would invert it.
CREATE TABLE IF NOT EXISTS listener_occasion_points (
    characteristic  TEXT    NOT NULL,
    class           TEXT    NOT NULL,
    month           INTEGER NOT NULL CHECK (month BETWEEN 1 AND 12),
    day             INTEGER NOT NULL CHECK (day BETWEEN 1 AND 31),
    -- At least x0.000001, "never" [SPEC-DIR-132]: `linear` blends in log space.
    multiplier      REAL    NOT NULL CHECK (multiplier >= 0.000001),
    PRIMARY KEY (characteristic, class, month, day),
    FOREIGN KEY (characteristic, class)
        REFERENCES listener_occasions(characteristic, class) ON DELETE CASCADE
) WITHOUT ROWID;

-- The listener's own hand-set value for a registered characteristic
-- [SPEC-PREF-085] -- MuLibPlay's `occasions` tags and its profanity slider,
-- which were editable there and, until this, were carried by Lempi but
-- settable by nothing.
--
-- Listener-side rather than a `flavor` row, though `flavor` is where the same
-- value inherited from the migration lives, for a reason that is not
-- stylistic: once `tools/split_database.py` has run, `library.db` is ATTACHed
-- READ-ONLY by the player [PI-DB-020], so the player cannot write `flavor` at
-- all. It is also true on the merits -- this is a person's judgment about
-- their own music, Class D like every other `listener_*` table, and it
-- outranks the derived value rather than being averaged with it.

CREATE TABLE IF NOT EXISTS listener_characteristics (
    subject_kind    TEXT NOT NULL CHECK (subject_kind IN ('recording')),
    subject_id      TEXT NOT NULL,
    characteristic  TEXT NOT NULL,
    class           TEXT NOT NULL,
    value           REAL NOT NULL CHECK (value >= 0.0 AND value <= 1.0),
    updated_at      TEXT NOT NULL,
    PRIMARY KEY (subject_kind, subject_id, characteristic, class)
) WITHOUT ROWID;

-- A programme is a list of exemplar passages, not tuned parameters
-- [SPEC-DIR-140].
CREATE TABLE IF NOT EXISTS listener_programs (
    program_id  INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    start_time  TEXT,                       -- 'HH:MM'; every slot has one [ENT-SLOT-010].
                                            -- Nullable only because SQLite cannot add
                                            -- NOT NULL in place; the page, the node and
                                            -- the hub all refuse a slot without.
    pause       INTEGER NOT NULL DEFAULT 0  -- 1: a Pause slot, which pauses the player
                                            -- while it is on air [SPEC-PAU-010].
);
CREATE TABLE IF NOT EXISTS listener_program_seeds (
    program_id  INTEGER NOT NULL REFERENCES listener_programs(program_id) ON DELETE CASCADE,
    mbid        TEXT    NOT NULL,
    position    INTEGER NOT NULL,
    PRIMARY KEY (program_id, mbid)
) WITHOUT ROWID;
-- The programme those time slots make, as a whole [SPEC-PGM-200]: what it is
-- called, its content fingerprint [SPEC-PGM-110], and whether it is the
-- hub's version or this node's own. One row; the player makes it.
CREATE TABLE IF NOT EXISTS listener_programme (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    name        TEXT,
    fingerprint TEXT NOT NULL,
    source      TEXT NOT NULL CHECK (source IN ('node', 'hub')),
    hub_version INTEGER,
    updated_at  TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS listener_likes (
    like_id     INTEGER PRIMARY KEY,
    mbid        TEXT    NOT NULL,
    weight      REAL    NOT NULL,           -- negative == dislike
    recorded_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS listener_likes_mbid ON listener_likes(mbid);

-- "Please look at this" from the listener's own chair, not a finding
-- [REQ-VIS-265]. Set from a play-history row, cleared the same way, at any
-- time -- a plain flag, not a judgement, so it carries no verdict of its own.
-- Keyed the way `flavor` already is [SPEC-SC-060]: a recording when the play
-- had one, a passage when it did not, because a track worth flagging for
-- review is often exactly the one with no MBID yet.
-- `origin` [SPEC-DF-107]: NULL for a flag set here, else the hostname of the
-- installation it was pulled from -- the same provenance discipline
-- [SPEC-DF-104] already gives id_reviews/boundary_reviews/artist_reviews.
CREATE TABLE IF NOT EXISTS listener_flags (
    subject_kind TEXT NOT NULL CHECK (subject_kind IN ('recording','passage')),
    subject_id   TEXT NOT NULL,
    flagged_at   TEXT NOT NULL,
    origin       TEXT,
    PRIMARY KEY (subject_kind, subject_id)
) WITHOUT ROWID;

-- Words saved for a passage [SPEC-LYR-140], by a person, in the player's
-- editor. In the listener half, because the player cannot write the catalogue,
-- where the imported `lyrics` are. Keyed by what the passage is and never by
-- its number [SPEC-DF-035]: every node receives every row, whether or not it
-- holds the file [SPEC-LYR-200].
--
-- A passage's own entry is the newest row of its file and kind that is the
-- same segment as the passage is now [SPEC-LYR-150], so a row under a former
-- start is superseded, not orphaned. No row is deleted [SPEC-LYR-155]: an
-- empty `text` with `no_words` 0 is a clearing, and reads as no entry.
-- `no_words` 1 says the passage has none [SPEC-LYR-130]. `mbid` is the
-- passage's heaviest recording when saved, for a node without the file
-- [SPEC-LYR-160]. `origin` is the node it was saved on.
CREATE TABLE IF NOT EXISTS passage_lyrics (
    audio_md5   TEXT    NOT NULL,
    kind        TEXT    NOT NULL,
    start_ms    INTEGER NOT NULL,
    end_ms      INTEGER NOT NULL,
    mbid        TEXT,
    text        TEXT    NOT NULL,
    no_words    INTEGER NOT NULL DEFAULT 0,
    updated_at  TEXT    NOT NULL,
    origin      TEXT,
    -- The passage it was saved for, by uid [IMPL-UID-063]: set by the hub for
    -- a row saved before it existed, and by a save since. A passage's words
    -- are the newest row with its uid; a row without one, by its segment.
    passage_uid TEXT,
    PRIMARY KEY (audio_md5, kind, start_ms)
);
CREATE INDEX IF NOT EXISTS passage_lyrics_mbid ON passage_lyrics(mbid);

-- ================================================================ visibility
-- Describes process, not music, so never travels [SPEC-SC-100].

CREATE TABLE IF NOT EXISTS ingest_decisions (
    decision_id  INTEGER PRIMARY KEY,
    audio_md5    TEXT NOT NULL,
    stage        TEXT NOT NULL,
    outcome      TEXT NOT NULL,
    confidence   REAL,
    detail       BLOB,                      -- candidates considered and rejected
    decided_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS ingest_decisions_md5 ON ingest_decisions(audio_md5);

CREATE TABLE IF NOT EXISTS selection_decisions (
    decision_id  INTEGER PRIMARY KEY,
    selected_at  INTEGER NOT NULL,
    passage_uid  TEXT,                      -- by uid [IMPL-UID-060]
    program_id   INTEGER REFERENCES listener_programs(program_id) ON DELETE SET NULL,
    -- full weight decomposition plus the runners-up that lost [REQ-VIS-100]
    detail       BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS selection_decisions_time ON selection_decisions(selected_at);

-- ============================================================ player state

-- Resume point across restart [REQ-AUD-140]. Single row.
--
-- Deliberately NOT listener_*: this is operational state, not listener history.
-- Losing it costs one track position, so it is excluded from the class-D
-- export [SPEC-DF-090], which exists for data that cannot be reconstructed.
--
-- Playback has two states only, playing and paused [REQ-AUD-142]; there is no
-- "stopped", so `playing` is a boolean rather than an enum.
CREATE TABLE IF NOT EXISTS player_state (
    id           INTEGER PRIMARY KEY CHECK (id = 1),
    passage_uid  TEXT,                      -- by uid [IMPL-UID-060]
    position_ms  INTEGER NOT NULL DEFAULT 0,
    playing      INTEGER NOT NULL DEFAULT 0,
    volume       REAL    NOT NULL DEFAULT 1.0,
    updated_at   TEXT    NOT NULL
);

-- Operational settings, saved queue and file checks: `player_settings`,
-- `player_queue` and `file_checks` live in listener.db alongside player_state
-- [SPEC-SC-099], but are created and managed at runtime by PlayerStore
-- (player/core/src/db/player_store.rs), as is `listener_programme_pending`.

-- ================================================================== metadata

CREATE TABLE IF NOT EXISTS schema_meta (
    key    TEXT PRIMARY KEY,
    value  TEXT NOT NULL
) WITHOUT ROWID;
INSERT OR REPLACE INTO schema_meta VALUES ('schema_version','1');
INSERT OR REPLACE INTO schema_meta VALUES ('spec','SPEC008');
