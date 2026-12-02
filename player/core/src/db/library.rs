//! The read-only query surface over `lempi.db` `[REQ-VIS-170]`.
//!
//! [`Library::open`] is `SQLITE_OPEN_READ_ONLY` -- the guard that protects
//! the library from a player bug, narrower than "only Vipunen writes" per that
//! method's own doc: [`super::PlayerStore`] is the one writable handle and
//! the only place a table gets created. Everything here returns
//! [`crate::queue::QueueEntry`] or a page-shaped struct of its own -- so this
//! layer adds no vocabulary the rest of the player does not already speak.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use rusqlite::OpenFlags;

use crate::queue::{Naming, QueueEntry};

use super::{BUSY_WAIT, DbError, PassageUid, QualifyingConn, TAG_TABLE};

pub struct Library {
    conn: QualifyingConn,
}

/// Fill in what a passage is called, and how often it has been heard
/// `[REQ-VIS-170]`.
///
/// Deliberately NOT part of `COLS`. The Director loads the whole radio pool
/// through those columns -- 8,078 rows -- and five correlated subqueries there
/// would be five subqueries eight thousand times, to answer a question about
/// weighting that names have nothing to do with. Display metadata is fetched
/// for the dozen passages actually on screen, where it costs under a
/// millisecond each.
///
/// `?1` is the recording, `?2` the passage (NULL where there is none): the
/// album is the passage's file's release where that is known
/// `[SPEC-SC-125]`, else the recording's chosen one.
fn describe_sql(file_releases: bool) -> String {
    let album = if file_releases {
        format!(
            "COALESCE({}, {CHOSEN_ALBUM})",
            file_release_title("(SELECT p2.file_id FROM __LIB__.passages p2 WHERE p2.passage_id = m.passage_id)")
        )
    } else {
        CHOSEN_ALBUM.to_string()
    };
    format!(
        "SELECT (SELECT r.title FROM __LIB__.recordings r WHERE r.mbid = m.mbid), \
                (SELECT a.name FROM __LIB__.recording_artists ra \
                   JOIN __LIB__.artists a ON a.mbid = ra.artist_mbid \
                  WHERE ra.mbid = m.mbid ORDER BY ra.weight DESC, a.name LIMIT 1), \
                {album}, \
                (SELECT COUNT(*) FROM listener_play_history h WHERE h.mbid = m.mbid), \
                (SELECT MAX(h.played_at) FROM listener_play_history h WHERE h.mbid = m.mbid), \
                (SELECT ra.artist_mbid FROM __LIB__.recording_artists ra \
                   JOIN __LIB__.artists a ON a.mbid = ra.artist_mbid \
                  WHERE ra.mbid = m.mbid ORDER BY ra.weight DESC, a.name LIMIT 1) \
           FROM (SELECT ?1 AS mbid, ?2 AS passage_id) m"
    )
}

/// The one place the passage/file join is written. Every loader below selects
/// these columns in this order, so `row_to_entry` can stay a single function.
/// Kept as columns and source separately so the Program Director can select
/// these columns *plus its own* and still map the row with [`row_to_entry`].
/// A second hand-written copy of this join would be a second place to get the
/// fade columns wrong.
pub(crate) const COLS: &str = "p.passage_id, f.path, p.start_ms, p.end_ms, f.duration_ms, \
                               p.lead_in_ms, p.lead_out_ms, p.gain_db, \
                               p.fade_in_ms, p.fade_out_ms, p.fade_in_curve, p.fade_out_curve, \
                               (SELECT pr.mbid FROM __LIB__.passage_recordings pr \
                                WHERE pr.passage_id = p.passage_id \
                                ORDER BY pr.weight DESC, pr.mbid LIMIT 1), \
                               __FILES_GAPLESS__, p.passage_uid";
pub(crate) const FROM: &str = "FROM __LIB__.passages p JOIN __LIB__.files f USING (file_id)";

pub(crate) fn row_to_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<QueueEntry> {
    Ok(QueueEntry {
        qid: 0, // stamped by Queue on the way in
        passage_id: row.get(0)?,
        path: PathBuf::from(row.get::<_, String>(1)?),
        start_ms: row.get::<_, i64>(2)? as u64,
        end_ms: row.get::<_, i64>(3)? as u64,
        // The file's own length `[REQ-VIS-235]`. NULL where a file was never
        // probed, which is a gap in knowledge rather than a zero-length file;
        // the interface shows it as unknown rather than as 0:00.
        file_ms: row.get::<_, Option<i64>>(4)?.unwrap_or(0).max(0) as u64,
        // `[SPEC-AGN-062]`: 1 only where the CD import set it; NULL, and a
        // library without the column (read as 0), decode as they always did.
        gapless: row.get::<_, Option<i64>>(13)? == Some(1),
        // NULL lead means "not analysed": treat as no fade rather than
        // inventing one. overlap_ms then yields zero and the handover is
        // gapless, which is the safe default [XFD-OV-010].
        lead_in_ms: row.get::<_, Option<i64>>(5)?.unwrap_or(0).max(0) as u64,
        lead_out_ms: row.get::<_, Option<i64>>(6)?.unwrap_or(0).max(0) as u64,
        gain_db: row.get::<_, Option<f64>>(7)?.unwrap_or(0.0) as f32,
        // `NOT NULL DEFAULT 20`/`'exponential'` in the schema `[SPEC-SUI-226]`
        // -- unlike lead, a fade always has a value, never "not yet
        // analysed", so no `Option`/`unwrap_or` dance is needed for the
        // numbers. The curve name still falls back defensively: a plain
        // `TEXT` column can hold anything a hand edit or an older row put
        // there, and a bad name should read as the default, not panic.
        fade_in_ms: row.get::<_, i64>(8)?.max(0) as u64,
        fade_out_ms: row.get::<_, i64>(9)?.max(0) as u64,
        fade_in_curve: crate::fade::Curve::parse(&row.get::<_, String>(10)?)
            .unwrap_or(crate::fade::Curve::Exponential),
        fade_out_curve: crate::fade::Curve::parse(&row.get::<_, String>(11)?)
            .unwrap_or(crate::fade::Curve::Exponential),
        // A scalar subquery rather than a join: a passage may legally hold a
        // medley of several recordings `[SPEC-SC-*]`, and a join would silently
        // return that passage twice. Highest weight wins, mbid breaks ties.
        mbid: row.get::<_, Option<String>>(12)?,
        naming: Naming::default(),
        // Reconstructed from a stored passage, not a fresh selection -- no
        // real provenance event to report `[REQ-VIS-300]`.
        selected_by: None,
        is_shutdown: false,
        // NULL on a node for a passage the hub has not yet given one
        // `[IMPL-UID-052]`, and that costs a follower its lookup of this
        // passage, not the whole load. A value not in a uid's form reads the
        // same way: no row of the catalogue can be found by it.
        passage_uid: row.get::<_, Option<String>>(14)?.as_deref().and_then(PassageUid::parse),
    })
}

impl Library {
    /// Open read-only.
    ///
    /// This is the handle everything on the *reading* path uses -- selection,
    /// naming, browsing -- and it cannot write, so a bug in any of them cannot
    /// corrupt the library. It is not a claim that the player never writes:
    /// `PlayerStore` keeps the resume row and creates `file_tags`, and the tag
    /// scan takes `open_writable` `[REQ-VIS-180]`. The guard is narrower than
    /// "only Vipunen writes", which is what this comment used to say, and it is
    /// the narrow version that is true.
    pub fn open(path: &std::path::Path) -> Result<Self, DbError> {
        Self::open_split(path, path)
    }

    /// Opens `db_path` (the listener side) read-only and attaches
    /// `library_path` read-only alongside it `[PI-DB-020]`. Every
    /// installation is split `[IMPL-DBSPLIT-025]`, so this is what the
    /// binaries call. `open` above is the single-file form test fixtures use:
    /// one path, which becomes `open_split(path, path)` and attaches nothing.
    pub fn open_split(
        db_path: &std::path::Path,
        library_path: &std::path::Path,
    ) -> Result<Self, DbError> {
        let conn = QualifyingConn::open(db_path, library_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(BUSY_WAIT).map_err(DbError::open)?;
        Ok(Self { conn })
    }

    /// Open for writing, for the **scanner only**.
    ///
    /// The read-only default above is a real guard and stays: the player must
    /// not be able to corrupt the library. `tagscan` is a tool rather than the
    /// player -- the same standing as Vipunen -- and it is the only caller here.
    /// Always a single file (whatever `path` is, split or not -- writing
    /// `file_tags` never needs a second file attached), so this never goes
    /// through `open_split`: `path` plays both roles, and `QualifyingConn`
    /// self-attaches nothing, per `attach_library`'s same-path case.
    ///
    /// Self-sufficient rather than trusting a prior `PlayerStore::open` run
    /// to have created `file_tags` first `[IMPL-DBSPLIT-050]`,
    /// `[§7.6](../../../LempiPi/IMPL002-database-split.md)`: a `library.db`
    /// built by `tools/split_database.py` from a source that already had the
    /// table carries it over regardless, but a library that predates any
    /// `PlayerStore` run at all -- or a future split-native one built
    /// straight from Vipunen -- must not depend on that.
    pub fn open_writable(path: &std::path::Path) -> Result<Self, DbError> {
        let conn = QualifyingConn::open(
            path,
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        conn.busy_timeout(BUSY_WAIT).map_err(DbError::open)?;
        let lib = Self { conn };
        lib.ensure_tag_table()?;
        // Provenance for `audio_md5` `[SPEC-RLK-150]`. Here rather than only in
        // the importer for the reason the tag table is here: a library the
        // importer has never touched must still have somewhere for the value
        // to go, on every appliance, not just ones a bundle happens to reach.
        super::ensure_md5_generator_column(&lib.conn);
        Ok(lib)
    }

    /// The words a passage shows, if the library has any `[SPEC-LYR-040]`.
    ///
    /// **Its own first, then the nearest** `[SPEC-LYR-100]`: words saved for
    /// the passage, for another passage of the same segment of its file, for
    /// its recording, for a work its recording performs. Until 2026-11-12 this
    /// was the recording's imported words alone `[SPEC-LYR-020]`.
    ///
    /// **An absent table is none; any other failure is the caller's to
    /// see** `[SPEC-LYR-170]`. A library that predates a table reads as no
    /// rows of it, in `lyrics.rs`. Until 2026-11-14 every failure read as
    /// none too, so a listener held busy, or a column a query did not find,
    /// looked exactly like a passage with no words, and nothing was logged.
    ///
    /// Asked at every track change, so it reads the saved rows that can bear
    /// on this passage and no others `[SPEC-LYR-178]`.
    pub fn lyrics(&self, passage_id: i64) -> Result<Option<String>, DbError> {
        super::passage_shown_lyrics(&self.conn, self.conn.lib_alias(), passage_id)
    }

    /// Everything the lyric editor shows for a passage `[SPEC-LYR-172]`, or
    /// `None` for no such passage.
    pub fn lyrics_view(&self, passage_id: i64) -> Result<Option<super::LyricsView>, DbError> {
        super::lyrics_view(&self.conn, self.conn.lib_alias(), passage_id)
    }

    pub fn passage(&self, passage_id: i64) -> Result<QueueEntry, DbError> {
        self.conn
            .query_row(&format!("SELECT {COLS} {FROM} WHERE p.passage_id = ?1"), [passage_id], row_to_entry)
            .map_err(DbError::query)
    }

    /// This catalogue's own number for a passage another node named
    /// `[SPEC-UID-010]`, or `None` where it holds no such passage.
    ///
    /// By its uid alone `[IMPL-UID-070]`, through `passages_uid`. Until
    /// 2026-11-16 a passage was named by its file, kind and start, with the end
    /// breaking a tie, and a boundary edit on one node and not yet the other
    /// could make that name find another cut or none; a uid survives the edit.
    pub fn number_of(&self, uid: &PassageUid) -> Result<Option<i64>, DbError> {
        let found = self.conn.query_row(
            "SELECT passage_id FROM __LIB__.passages WHERE passage_uid = ?1",
            [uid.to_string()],
            |r| r.get::<_, i64>(0),
        );
        match found {
            Ok(n) => Ok(Some(n)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(DbError::query(e)),
        }
    }

    /// Each passage's uid by this node's number, for an answer that names
    /// passages to a page `[IMPL-UID-072]`: one read for all of them. A number
    /// with no uid, or with no passage here, is absent.
    pub fn uids_of(&self, ids: impl IntoIterator<Item = i64>) -> Result<HashMap<i64, PassageUid>, DbError> {
        let list: Vec<String> = ids.into_iter().map(|n| n.to_string()).collect();
        if list.is_empty() {
            return Ok(HashMap::new());
        }
        let sql = format!(
            "SELECT passage_id, passage_uid FROM __LIB__.passages WHERE passage_id IN ({}) AND passage_uid IS NOT NULL",
            list.join(",")
        );
        let mut st = self.conn.prepare(&sql).map_err(DbError::query)?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(DbError::query)?;
        let mut out = HashMap::new();
        for row in rows {
            let (n, text) = row.map_err(DbError::query)?;
            if let Some(u) = PassageUid::parse(&text) {
                out.insert(n, u);
            }
        }
        Ok(out)
    }

    /// Radio passages in uniform random order, radio only per `[REQ-PD-120]`
    /// and nothing more: no holds, rejections, occasions or rotation. Not the
    /// session's fallback, which is [`Library::fallback_radio`]; a plain draw
    /// for tests and tools that want one.
    pub fn random_radio(&self, limit: usize) -> Result<Vec<QueueEntry>, DbError> {
        let sql = format!("SELECT {COLS} {FROM} WHERE p.kind = 'radio' ORDER BY RANDOM() LIMIT ?1");
        let mut stmt = self.conn.prepare(&sql).map_err(DbError::query)?;
        let rows = stmt
            .query_map([limit as i64], row_to_entry)
            .map_err(DbError::query)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(DbError::query)
    }

    /// The fill when there is no Director yet `[REQ-PD-100]`, `[SPEC-DIR-230]`:
    /// the first start of a fresh image, or a remembered queue that came back
    /// short. Until 2026-10-08 the session used `random_radio` here, uniform
    /// over every radio passage, which drew held, children's and out-of-season
    /// music at its full share of the library.
    ///
    /// It keeps every rule that is not rotation (the maintainer, 2026-10-08),
    /// judged by the Director's own `weigh` as though nothing had played: no
    /// passage held back `[SPEC-HOLD-010]`, none under the weight floor for
    /// its occasion today `[SPEC-DIR-134]`, none inside a rejection window
    /// `[SPEC-PLAY-050]`, and the length and depth filters `[SPEC-DIR-125]`.
    /// The listener's per-recording dials wait for the Director, which is
    /// seconds behind. In rotation's place the longest unplayed are the
    /// likeliest, drawn by that weight, so two starts do not queue one list.
    ///
    /// **A passage without flavor is the last resort here too**
    /// `[SPEC-DIR-147]`: drawn only once every eligible passage with flavor
    /// has been, so in a full library it is never queued by this fill.
    pub fn fallback_radio(
        &self,
        limit: usize,
        now: i64,
        suppress_h: (u64, u64),
        skip: &[i64],
        rng: &mut crate::director::library::Rng,
    ) -> Result<Vec<QueueEntry>, DbError> {
        use crate::director::frequency::{weigh, Candidate, Policy, Tuning};
        use crate::director::library::{IDLE_FLOOR_S, NEVER_PLAYED_S};
        use crate::director::occasion::{civil_from_unix, ordinal};
        use std::collections::HashMap;
        let q = |e: rusqlite::Error| DbError::query(e);
        if limit == 0 {
            return Ok(Vec::new());
        }

        // Whether the passage's top recording has flavor, as a column of the
        // same read: an index probe per row inside one query, where listing
        // every recording with flavor cost 3 s on the desktop alone
        // (measured 2026-11-01). A catalogue without the table has no
        // flavor, and every passage is in one tier.
        let has_flavor = if self.conn.prepare("SELECT 1 FROM __LIB__.flavor LIMIT 1").is_ok() {
            "EXISTS (SELECT 1 FROM __LIB__.flavor fl WHERE fl.subject_kind = 'recording' \
               AND fl.subject_id = (SELECT pr.mbid FROM __LIB__.passage_recordings pr \
                                     WHERE pr.passage_id = p.passage_id \
                                     ORDER BY pr.weight DESC, pr.mbid LIMIT 1))"
        } else {
            "0"
        };
        // Held passages out, where the catalogue has the column; one that
        // predates it holds nothing `[SPEC-HOLD-055]`.
        let unheld = format!(
            "SELECT {COLS}, {has_flavor} {FROM} WHERE p.kind = 'radio' \
               AND (p.director_hold IS NULL OR p.director_hold = '')"
        );
        // And a file this player found it cannot play as recorded out too
        // `[GDE-INT-135]`, where the listener has the checks.
        let sound = format!(
            "{unheld} AND NOT EXISTS (SELECT 1 FROM file_checks c WHERE c.audio_md5 = f.audio_md5 \
               AND c.outcome IN {})",
            crate::db::UNPLAYABLE_SQL
        );
        let every = format!("SELECT {COLS}, {has_flavor} {FROM} WHERE p.kind = 'radio'");
        let mut stmt = match self.conn.prepare(&sound) {
            Ok(s) => s,
            Err(_) => match self.conn.prepare(&unheld) {
                Ok(s) => s,
                Err(_) => self.conn.prepare(&every).map_err(q)?,
            },
        };
        let rows: Vec<(QueueEntry, bool)> = stmt
            .query_map([], |r| Ok((row_to_entry(r)?, r.get::<_, bool>(15)?)))
            .map_err(q)?
            .collect::<rusqlite::Result<_>>()
            .map_err(q)?;
        drop(stmt);

        // An absent table is a listener with no history yet, not a fault.
        let latest = |sql: &str| -> HashMap<String, i64> {
            self.conn
                .prepare(sql)
                .and_then(|mut s| {
                    s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                        .map(|rows| rows.flatten().collect())
                })
                .unwrap_or_default()
        };
        let by_recording = latest(
            "SELECT mbid, MAX(played_at) FROM listener_play_history \
              WHERE mbid IS NOT NULL GROUP BY mbid",
        );
        // By uid, found here by its number `[IMPL-UID-060]`: grouped first, so
        // each passage is looked up once, by the catalogue's `passages_uid`.
        let by_passage = latest(
            "SELECT CAST(p.passage_id AS TEXT), x.t \
               FROM (SELECT passage_uid, MAX(played_at) AS t FROM listener_play_history \
                      WHERE passage_uid IS NOT NULL GROUP BY passage_uid) x \
               JOIN __LIB__.passages p ON p.passage_uid = x.passage_uid",
        );
        let skipped = latest(
            "SELECT mbid, MAX(rejected_at) FROM listener_rejections \
              WHERE mbid IS NOT NULL AND kind = 'skip' GROUP BY mbid",
        );
        let dequeued = latest(
            "SELECT mbid, MAX(rejected_at) FROM listener_rejections \
              WHERE mbid IS NOT NULL AND kind = 'dequeue' GROUP BY mbid",
        );
        let occasions = crate::director::library::load_occasions(&self.conn)?;
        // The tolerance too `[SPEC-PTL-080]`: the first minutes after a start
        // are this fill's, and a setting that waited for the Director would
        // not be one.
        let profanity = crate::director::library::load_profanity(&self.conn);
        // The listener's day, as the Director reads it `[SPEC-DIR-132]`: the
        // same stored offset its programme carries, 0 where none is stored.
        let offset_min: i64 = self
            .conn
            .query_row("SELECT utc_offset_minutes FROM listener_settings WHERE id = 1", [], |r| r.get(0))
            .unwrap_or(0)
            .clamp(
                -crate::director::programme::UTC_OFFSET_MAX_MIN,
                crate::director::programme::UTC_OFFSET_MAX_MIN,
            );
        let (_, month, day) = civil_from_unix(now + offset_min * 60);
        let today = ordinal(month, day);
        let policy = Policy {
            skip_suppress_s: suppress_h.0 as f64 * 3600.0,
            dequeue_suppress_s: suppress_h.1 as f64 * 3600.0,
            profanity: crate::director::library::load_profanity_tolerance(&self.conn),
            ..Default::default()
        };
        let age = |at: Option<&i64>| at.map(|at| (now - at).max(0) as f64);

        // Two tiers, drawn in order: every passage with flavor first, and one
        // without only once those run out `[SPEC-DIR-147]`.
        let mut drawn: Vec<(f64, QueueEntry)> = Vec::new();
        let mut last_resort: Vec<(f64, QueueEntry)> = Vec::new();
        for (e, measured) in rows {
            if skip.contains(&e.passage_id) {
                continue;
            }
            let mbid = e.mbid.as_deref();
            let w = weigh(
                &Candidate {
                    length_s: e.duration_ms() as f64 / 1000.0,
                    depth_s: e.start_ms as f64 / 1000.0,
                    recording: Tuning::recording_defaults(),
                    artists: &[],
                    passage_age_s: None,
                    recording_age_s: None,
                    work_age_s: None,
                    skip_age_s: mbid.and_then(|m| age(skipped.get(m))),
                    dequeue_age_s: mbid.and_then(|m| age(dequeued.get(m))),
                    related: &[],
                    occasion: occasions.multiplier(mbid, today),
                    profanity: mbid.and_then(|m| profanity.get(m)).copied().unwrap_or(0.0),
                },
                &policy,
            );
            if !w.is_eligible() {
                continue;
            }
            let idle = [
                age(by_passage.get(&e.passage_id.to_string())),
                mbid.and_then(|m| age(by_recording.get(m))),
            ]
            .into_iter()
            .flatten()
            .min_by(f64::total_cmp)
            .unwrap_or(NEVER_PLAYED_S)
            .max(IDLE_FLOOR_S);
            // A weighted draw without replacement: the largest `ln(u) / w`
            // (Efraimidis and Spirakis).
            let key = rng.unit().max(f64::MIN_POSITIVE).ln() / (w.weight * idle);
            if measured {
                drawn.push((key, e));
            } else {
                last_resort.push((key, e));
            }
        }
        drawn.sort_by(|a, b| b.0.total_cmp(&a.0));
        last_resort.sort_by(|a, b| b.0.total_cmp(&a.0));
        Ok(drawn.into_iter().chain(last_resort).take(limit).map(|(_, e)| e).collect())
    }

    /// The file's own tags, if they have been scanned.
    pub fn stored_tags(&self, passage_id: i64) -> Option<crate::tags::Tags> {
        self.conn
            .query_row(
                "SELECT t.title, t.artist, t.album FROM __LIB__.passages p \
                   JOIN __LIB__.file_tags t ON t.file_id = p.file_id \
                  WHERE p.passage_id = ?1",
                [passage_id],
                |r| {
                    Ok(crate::tags::Tags {
                        title: r.get(0)?,
                        artist: r.get(1)?,
                        album: r.get(2)?,
                        track_no: None,
                        disc_no: None,
                    })
                },
            )
            .ok()
    }

    /// The same `DESCRIBE` lookup as `describe()`, for a caller that has
    /// only an mbid and not a full `QueueEntry` -- a runner-up in "It
    /// beat" `[REQ-VIS-285]`, which the Program Director's own bulk pool
    /// load deliberately never resolves a real artist for (the same
    /// "eight thousand rows, not five subqueries each" reasoning
    /// `describe()`'s own doc comment gives), but which is exactly the
    /// handful actually shown on screen once a decision is made. No file-
    /// tag fallback here, unlike `describe()`'s own caller in `session.rs`
    /// -- a runner-up already has a readable, if plain, filename-derived
    /// title from `QueueEntry::title()`; probing the file on disk for
    /// five candidates nobody may ever look at is not worth the cost
    /// `describe()`'s tag fallback already exists to avoid where it can.
    pub fn recording_names(&self, mbid: &str) -> (Option<String>, Option<String>, Option<String>) {
        self.conn
            .query_row(&describe_sql(self.has_file_releases()), rusqlite::params![mbid, Option::<i64>::None], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })
            .unwrap_or((None, None, None))
    }

    /// Names and play count for one passage, from MusicBrainz.
    ///
    /// Silent failure on purpose: a passage whose names cannot be read still
    /// plays, and still shows its filename. Nothing here is worth interrupting
    /// the music for.
    pub fn describe(&self, e: &mut QueueEntry) {
        let Some(mbid) = e.mbid.clone() else { return };
        let got = self.conn.query_row(&describe_sql(self.has_file_releases()), rusqlite::params![mbid, e.passage_id], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        });
        if let Ok((title, artist, album, plays, last, artist_mbid)) = got {
            e.naming.mb_title = title;
            e.naming.mb_artist = artist;
            e.naming.mb_album = album;
            e.naming.plays = plays;
            e.naming.last_played = last;
            e.naming.artist_mbid = artist_mbid;
        }
    }

    /// Where a passage's audio lives, for serving its cover art.
    pub fn passage_path(&self, passage_id: i64) -> Result<std::path::PathBuf, DbError> {
        let p: String = self.conn.query_row(
            "SELECT f.path FROM __LIB__.passages p JOIN __LIB__.files f ON f.file_id = p.file_id WHERE p.passage_id = ?1",
            [passage_id],
            |r| r.get(0),
        )
        .map_err(DbError::query)?;
        Ok(std::path::PathBuf::from(p))
    }

    /// Remember what a file's own tags say `[REQ-VIS-180]`.
    ///
    /// Reading tags means opening and probing the file, which is far too slow
    /// to do for a whole library on demand -- and browsing by album has no
    /// other source at all, the release tables being empty. So the answers are
    /// kept. The table is the player's own, created here rather than by the
    /// ingest tools, because it is the player that needs it.
    pub fn ensure_tag_table(&self) -> Result<(), DbError> {
        self.conn.execute_batch(TAG_TABLE).map_err(DbError::query)?;
        // An index built before track numbers existed has the rows but not the
        // columns. Adding a column succeeds exactly once; on that run the
        // stored tags are dropped so the background scan reads the numbers in
        // `[REQ-VIS-190]`. Cheaper than a version table for one migration, and
        // it cannot half-apply.
        // Vipunen marks the release it chose for a recording `[SPEC-SA-030]`.
        // Created here so a library Vipunen has never touched still browses:
        // the album expression orders by this column, and a missing one is a
        // failed query rather than an empty result.
        let _ = self
            .conn
            .execute("ALTER TABLE release_recordings ADD COLUMN chosen INTEGER DEFAULT 0", []);
        for column in ["track_no", "disc_no"] {
            let added = self
                .conn
                .execute(&format!("ALTER TABLE file_tags ADD COLUMN {column} INTEGER"), [])
                .is_ok();
            if added {
                let _ = self.conn.execute("DELETE FROM __LIB__.file_tags", []);
            }
        }
        Ok(())
    }

    pub fn put_tags(
        &self,
        file_id: i64,
        t: &crate::tags::Tags,
        has_art: bool,
    ) -> Result<(), DbError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.conn
            .execute(
                "INSERT INTO file_tags \
                     (file_id, title, artist, album, track_no, disc_no, has_art, scanned_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
                 ON CONFLICT(file_id) DO UPDATE SET \
                   title = ?2, artist = ?3, album = ?4, track_no = ?5, disc_no = ?6, \
                   has_art = ?7, scanned_at = ?8",
                rusqlite::params![
                    file_id,
                    t.title,
                    t.artist,
                    t.album,
                    t.track_no,
                    t.disc_no,
                    has_art as i64,
                    now
                ],
            )
            .map(|_| ())
            .map_err(DbError::query)
    }

    /// Throw away the tag index, so a rescan reads every file again.
    pub fn forget_tags(&self) -> Result<(), DbError> {
        self.ensure_tag_table()?;
        self.conn
            .execute("DELETE FROM __LIB__.file_tags", [])
            .map(|_| ())
            .map_err(DbError::query)
    }

    /// Files with no tag row yet. What a resumed or incremental scan works on:
    /// re-reading five thousand files to learn nothing new is the difference
    /// between a scan that can run at startup and one that cannot.
    pub fn files_without_tags(&self) -> Result<Vec<(i64, std::path::PathBuf)>, DbError> {
        let mut st = self
            .conn
            .prepare(
                "SELECT f.file_id, f.path FROM __LIB__.files f \
                   LEFT JOIN __LIB__.file_tags t ON t.file_id = f.file_id \
                  WHERE t.file_id IS NULL ORDER BY f.file_id",
            )
            .map_err(DbError::query)?;
        let rows = st
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, std::path::PathBuf::from(r.get::<_, String>(1)?)))
            })
            .map_err(DbError::query)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(DbError::query)
    }

    /// Every file, for the scanner. Path included so it can be read.
    pub fn all_files(&self) -> Result<Vec<(i64, std::path::PathBuf)>, DbError> {
        let mut st = self
            .conn
            .prepare("SELECT file_id, path FROM __LIB__.files ORDER BY file_id")
            .map_err(DbError::query)?;
        let rows = st
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, std::path::PathBuf::from(r.get::<_, String>(1)?)))
            })
            .map_err(DbError::query)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(DbError::query)
    }

    /// Load the Program Director from this same library `[SPEC009]`.
    /// Keeps the connection private -- selection reads the library, it does
    /// not get its own handle on the file.
    pub fn director(&self) -> Result<crate::director::library::Director, DbError> {
        crate::director::library::Director::load(&self.conn)
    }

    /// This player's settings, read through this read-only connection: what
    /// the session hands its Director, for a tool that must write nothing
    /// (`seasonsim`, `[SPEC-XMR-100]`). The same readings [`super::PlayerStore`]
    /// makes.
    pub fn load_settings(&self) -> Option<super::Settings> {
        super::player_store::read_settings(&self.conn)
    }

    /// As [`Library::load_settings`]: the profanity tolerance `[SPEC-PTL-030]`.
    pub fn load_profanity_tolerance(&self) -> crate::director::frequency::ProfanityTolerance {
        crate::director::library::load_profanity_tolerance(&self.conn)
    }

    /// As [`Library::load_settings`]: the Christmas reserve's switch
    /// `[SPEC-XMR-080]`, on unless stored off.
    pub fn load_christmas_reserve(&self) -> bool {
        crate::director::library::load_christmas_reserve(&self.conn)
    }

    /// As [`Library::load_settings`]: the programme slot held by hand.
    pub fn load_manual_slot(&self) -> Option<i64> {
        super::player_store::read_manual_slot(&self.conn)
    }

    pub fn count_radio(&self) -> Result<i64, DbError> {
        self.conn
            .query_row("SELECT COUNT(*) FROM __LIB__.passages WHERE kind = 'radio'", [], |r| r.get(0))
            .map_err(DbError::query)
    }
}

/// Browsing the library, by artist, by album, by track `[REQ-VIS-180]`.
///
/// MuLibPlay's three "Browse by" pages, which are the one part of its interface
/// Lempi had no answer for. They group by the *displayed* name -- MusicBrainz
/// where it has one, the file's tag where it does not -- so what you can browse
/// by is exactly what you can see, rather than a second naming scheme that
/// disagrees with the player.
///
/// One shape underneath all three: every radio passage, the mbid that names it,
/// and the file whose tags stand in. Measured on this library, 463 artists in
/// 53 ms, 660 albums in 29 ms, 8,078 tracks in 80 ms -- on demand, not per tick,
/// so that is comfortably fast enough to leave as a query rather than a cache.
/// What every passage-shaped query selects: the passage, its file, and its
/// current recording link. Written once here because the two constants below
/// differ only in scope, and a hand-copied second projection is exactly the
/// drift this file refuses elsewhere.
macro_rules! named_passages {
    () => {
        "SELECT p.passage_id, p.file_id, \
                (SELECT pr.mbid FROM __LIB__.passage_recordings pr \
                  WHERE pr.passage_id = p.passage_id \
                  ORDER BY pr.weight DESC, pr.mbid LIMIT 1) AS mbid \
           FROM __LIB__.passages p"
    };
}

/// Radio passages: the playable library, and the id-review queue's scope.
const NAMED: &str = concat!(named_passages!(), " WHERE p.kind = 'radio'");

/// Every passage, whatever its kind -- for `review_item_for` alone
/// `[SPEC-SUI-199]`.
///
/// The deep link exists precisely "for a passage the CONTRADICTED-only queue
/// above would never surface itself", and scoping it to `kind = 'radio'` took
/// that back: Vipunen offers a review handoff from *every* passage profile
/// (`console_web/profile.html`), so half the flagged library led to "Passage N
/// does not exist in this library", about passages that plainly do.
///
/// Not hypothetical, and not a corner. Measured 2026-09-11 on the live
/// library: the 22 flagged recordings reach 22 album passages and 20 radio
/// ones, so the majority of every flag a listener sets landed on the dead end.
/// An album cut with no `id_checks` row grades `on-demand`, which is the state
/// that severity was added for.
///
/// The queue itself stays radio-only: that is a curation scope, deliberately
/// chosen, and widening it would bury 604 contradicted radio passages under
/// eight thousand album cuts nobody asked about.
/// Deliberately unused, and kept: the paragraph above is the measurement
/// and the decision, not a leftover. Clippy calls it dead code because the
/// widening it exists for was considered and declined; deleting it would
/// delete the reason anyone knows that.
#[allow(dead_code)]
const NAMED_ANY: &str = named_passages!();

/// The displayed artist, as a SQL expression over `NAMED` joined to `file_tags`.
const ARTIST_EXPR: &str = "COALESCE( \
    (SELECT a.name FROM __LIB__.recording_artists ra JOIN __LIB__.artists a ON a.mbid = ra.artist_mbid \
      WHERE ra.mbid = m.mbid ORDER BY ra.weight DESC, a.name LIMIT 1), ft.artist)";

/// The displayed artist's sort key `[REQ-VIS-182]`: the same winning credit
/// as `ARTIST_EXPR`, by its `sort_name` where it has one -- "Adams, Bryan",
/// "Beatles, The", as MuLibPlay kept them -- else its name, else the tag.
const ARTIST_SORT_EXPR: &str = "COALESCE( \
    (SELECT COALESCE(NULLIF(a.sort_name, ''), a.name) FROM __LIB__.recording_artists ra \
      JOIN __LIB__.artists a ON a.mbid = ra.artist_mbid \
      WHERE ra.mbid = m.mbid ORDER BY ra.weight DESC, a.name LIMIT 1), ft.artist)";

/// The recording's chosen release's title -- one per recording, however
/// many of the library's discs it is on.
const CHOSEN_ALBUM: &str = "(SELECT rel.title FROM __LIB__.release_recordings rr \
    JOIN __LIB__.releases rel ON rel.mbid = rr.release_mbid \
      WHERE rr.mbid = m.mbid ORDER BY rr.chosen DESC, rel.release_date, rel.title LIMIT 1)";

/// The title of the release the file `file` (an SQL expression for its
/// `file_id`) was taken from `[SPEC-SC-125]`, or NULL.
fn file_release_title(file: &str) -> String {
    format!(
        "(SELECT rel.title FROM __LIB__.files ff \
           JOIN __LIB__.file_releases fr ON fr.audio_md5 = ff.audio_md5 \
           JOIN __LIB__.releases rel ON rel.mbid = fr.release_mbid WHERE ff.file_id = {file})"
    )
}

/// The track's place on the release its file was taken from, else on the
/// recording's chosen release `[SPEC-SC-125]` -- `col` is `position` or
/// `disc`. A file whose release does not carry this recording has no number
/// there, rather than another album's.
fn release_place(col: &str, file_releases: bool) -> String {
    let chosen = format!(
        "(SELECT rr.{col} FROM __LIB__.release_recordings rr WHERE rr.mbid = m.mbid AND rr.chosen = 1)"
    );
    if !file_releases {
        return chosen;
    }
    format!(
        "(CASE WHEN EXISTS (SELECT 1 FROM __LIB__.files ff JOIN __LIB__.file_releases fr \
                             ON fr.audio_md5 = ff.audio_md5 WHERE ff.file_id = m.file_id) \
          THEN (SELECT rr.{col} FROM __LIB__.files ff \
                  JOIN __LIB__.file_releases fr ON fr.audio_md5 = ff.audio_md5 \
                  JOIN __LIB__.release_recordings rr ON rr.release_mbid = fr.release_mbid \
                 WHERE ff.file_id = m.file_id AND rr.mbid = m.mbid) \
          ELSE {chosen} END)"
    )
}

const TITLE_EXPR: &str =
    "COALESCE((SELECT r.title FROM __LIB__.recordings r WHERE r.mbid = m.mbid), ft.title)";

const PLAYS_EXPR: &str =
    "(SELECT COUNT(*) FROM listener_play_history h WHERE h.mbid = m.mbid)";

/// The same naming as `TITLE_EXPR`/`ARTIST_EXPR`/`ALBUM_EXPR`, but without the
/// `file_tags` fallback `[REQ-VIS-250]`: history has no passage to join a file
/// through, and a rescan that renumbers passages must not blank out a title
/// six years old. `u` is the unioned history row, not `NAMED`'s `m`.
const HIST_TITLE_EXPR: &str = "(SELECT r.title FROM __LIB__.recordings r WHERE r.mbid = u.mbid)";
const HIST_ARTIST_EXPR: &str = "(SELECT a.name FROM __LIB__.recording_artists ra \
    JOIN __LIB__.artists a ON a.mbid = ra.artist_mbid \
    WHERE ra.mbid = u.mbid ORDER BY ra.weight DESC, a.name LIMIT 1)";
/// The same winning row `HIST_ARTIST_EXPR` names, but its own mbid rather
/// than its name -- so a history row's artist can be clicked through to a
/// preference panel the same way the name is shown `[REQ-VIS-285]`.
const HIST_ARTIST_MBID_EXPR: &str = "(SELECT ra.artist_mbid FROM __LIB__.recording_artists ra \
    JOIN __LIB__.artists a ON a.mbid = ra.artist_mbid \
    WHERE ra.mbid = u.mbid ORDER BY ra.weight DESC, a.name LIMIT 1)";
const HIST_ALBUM_EXPR: &str = "(SELECT rel.title FROM __LIB__.release_recordings rr \
    JOIN __LIB__.releases rel ON rel.mbid = rr.release_mbid \
    WHERE rr.mbid = u.mbid ORDER BY rr.chosen DESC, rel.release_date, rel.title LIMIT 1)";

impl Library {
    /// Whether this catalogue says which release each file came from
    /// `[SPEC-SC-125]`. A speaker's is read-only and a phone's may predate
    /// the table, and a query naming a missing table fails rather than
    /// returning nothing -- so every use is built on this.
    fn has_file_releases(&self) -> bool {
        self.has_table("file_releases") && self.has_table("releases")
    }

    /// The displayed album: the release the passage's file was taken from,
    /// then its recording's chosen release, then the file's tag. `file` is
    /// the SQL expression for the file's id. Before 2026-10-02 the file's own
    /// release was not known, and a hit ripped from four discs was shown four
    /// times under one of them `[SPEC-SC-125]`.
    fn album_expr(&self, file: &str) -> String {
        if self.has_file_releases() {
            format!("COALESCE({}, {CHOSEN_ALBUM}, ft.album)", file_release_title(file))
        } else {
            format!("COALESCE({CHOSEN_ALBUM}, ft.album)")
        }
    }

    /// History's album: the played passage's file's release where the
    /// passage still exists, else the recording's chosen release.
    fn hist_album_expr(&self) -> String {
        if self.has_file_releases() {
            format!(
                "COALESCE({}, {HIST_ALBUM_EXPR})",
                file_release_title("(SELECT p2.file_id FROM __LIB__.passages p2 WHERE p2.passage_uid = u.passage_uid)")
            )
        } else {
            HIST_ALBUM_EXPR.to_string()
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BrowseGroup {
    pub name: String,
    /// The artist a release belongs to; `None` when browsing artists.
    pub artist: Option<String>,
    pub passages: i64,
    pub plays: i64,
    /// What an artist is sorted and lettered by `[REQ-VIS-182]`: its sort
    /// name ("Adams, Bryan"), else its name. Absent for albums.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    /// One of an album's radio passages, whose `/art/<passage>` is the
    /// album's front `[REQ-VIS-184]`: the cover lookup resolves it through
    /// the recording's chosen release, which is what names the album.
    /// Absent for artists.
    #[serde(skip)]
    pub passage: Option<i64>,
    /// That passage as the page names it, by uid `[IMPL-UID-072]`.
    #[serde(rename = "passage", skip_serializing_if = "Option::is_none")]
    pub passage_uid: Option<PassageUid>,
    /// An album's identity, for opening it as itself rather than as every
    /// album of its name `[SPEC-AID-020]`: `r:` and a release MBID, or `n:`
    /// and the name and credit it was grouped by. Absent for artists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Its release's year, where its identity is a release: what tells
    /// Heart's 1986 *Greatest Hits* from their 1998 one `[SPEC-AID-050]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
}

/// One radio passage's album, by identity `[SPEC-AID-010]` -- a row of
/// `Library::album_index`.
#[derive(Debug, Clone)]
struct AlbumOf {
    passage: i64,
    id: String,
    name: String,
    /// The release's own credit, where the catalogue has one.
    credit: Option<String>,
    year: Option<String>,
    /// Which part of a set of releases this passage's release is, in folder
    /// order `[SPEC-AID-025]`; 0 for an album of one.
    place: usize,
    /// The track's displayed artist, which an artist's albums are found by.
    artist: Option<String>,
    plays: i64,
}

/// A recording that could become a seed, as the Programme page's search
/// shows it `[SPEC-PGM-420]`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SeedCandidate {
    pub mbid: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// False for a recording with no flavor, which would shape nothing as a
    /// seed `[SPEC-DIR-142]`; the page says so before it is chosen.
    pub has_flavor: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct BrowseTrack {
    /// This node's number, for its own logic. A page names the passage by
    /// `passage_uid` and is never sent this `[IMPL-UID-072]`.
    #[serde(skip)]
    pub passage_id: i64,
    pub passage_uid: Option<PassageUid>,
    /// The recording it is, for Browse's "seed" action `[SPEC-PGM-420]`;
    /// `None` for an unidentified passage, which cannot be a seed.
    pub mbid: Option<String>,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub plays: i64,
    /// Position on the record, when the file knows it `[REQ-VIS-190]`.
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    /// In an opened album, the album passage a tick queues in place of this
    /// radio one `[SPEC-ALB-010]`. Absent there for a track with none
    /// `[SPEC-ALB-040]`, and absent from every other listing.
    #[serde(skip)]
    pub album_passage: Option<i64>,
    /// That album passage as the page names it, by uid `[IMPL-UID-072]`.
    #[serde(rename = "album_passage", skip_serializing_if = "Option::is_none")]
    pub album_passage_uid: Option<PassageUid>,
    /// Why that album passage is held back, when it is `[SPEC-ALB-050]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_hold: Option<String>,
    /// What *Select all* plays for a held one instead, when the library has
    /// an equal passage on another file `[SPEC-HOLD-070]`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stand_in: Option<StandIn>,
    /// An album passage with no radio passage, listed in its opened album
    /// so a whole-album play keeps it `[SPEC-SIL-070]` -- a run of silent
    /// tracks, *Broken*'s 91 -- and so never a radio row.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub album_only: bool,
}

/// An unheld passage of a held album passage's recording, from another file,
/// and the album it is shown under there `[SPEC-ALB-050]`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct StandIn {
    /// This node's number, for its own logic. A page names the passage by
    /// `passage_uid` and is never sent this `[IMPL-UID-072]`.
    #[serde(skip)]
    pub passage_id: i64,
    pub passage_uid: Option<PassageUid>,
    pub album: Option<String>,
}

/// One passage's own facts, for a person to look at `[REQ-VIS-270]` -- the
/// core span/lead/gain/fade/boundary data and every recording it names, but
/// none of Vipunen's own decision history or MusicBrainz release candidates:
/// this lives in Lempi, reachable on an appliance with no network reason to
/// exist, so it shows only what is already sitting in the local database.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PassageProfile {
    /// This node's number, for its own logic. A page names the passage by
    /// `passage_uid` and is never sent this `[IMPL-UID-072]`.
    #[serde(skip)]
    pub passage_id: i64,
    pub passage_uid: Option<PassageUid>,
    pub path: String,
    pub format: Option<String>,
    pub duration_ms: u64,
    pub audio_md5: String,
    pub kind: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub lead_in_ms: Option<i64>,
    pub lead_out_ms: Option<i64>,
    pub gain_db: Option<f64>,
    pub fade_in_ms: i64,
    pub fade_out_ms: i64,
    pub fade_in_curve: String,
    pub fade_out_curve: String,
    pub boundary_src: String,
    /// The file's own tag, read regardless of whether a recording is known
    /// `[SPEC-SC-*]` -- self-published or unidentified audio still has a name.
    pub tag_title: Option<String>,
    pub tag_artist: Option<String>,
    pub tag_album: Option<String>,
    pub recordings: Vec<ProfileRecording>,
    /// The other `kind` of this same recording-in-file span, if this
    /// passage's own file has one `[GDE-BMK-030]`.
    pub sibling: Option<ProfileSibling>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ProfileRecording {
    pub mbid: String,
    pub weight: f64,
    pub source: String,
    pub title: Option<String>,
    pub artists: Vec<ProfileArtist>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ProfileArtist {
    pub name: String,
    pub weight: f64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ProfileSibling {
    /// This node's number, for its own logic. A page names the passage by
    /// `passage_uid` and is never sent this `[IMPL-UID-072]`.
    #[serde(skip)]
    pub passage_id: i64,
    pub passage_uid: Option<PassageUid>,
    pub kind: String,
}

/// One row of the play-history page `[REQ-VIS-250]`: something that sounded
/// long enough to be counted, or long enough to be judged and declined.
///
/// Named by MusicBrainz alone, unlike [`BrowseTrack`] -- history has no
/// passage to fall back to a file's own tag with, and a play from six years
/// ago must still be nameable after the file that made it has gone.
#[derive(Debug, Clone, serde::Serialize)]
pub struct HistoryEntry {
    /// Unix seconds: when it played, or when it was skipped.
    pub at: i64,
    /// `"play"` if it crossed the threshold `[SPEC-PLAY-030]`, `"skip"` if it
    /// did not. Dequeues never sounded and do not appear here at all.
    pub kind: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// `None` for a row written before this column existed, or for a guest
    /// backend that never reported a span -- absent, not zero
    /// `[GOV-SRC-040]`.
    pub played_pct: Option<f64>,
    /// What a "flag this for review" checkbox on this row would set
    /// `[REQ-VIS-265]` -- `None` when neither a recording nor a live passage
    /// survives to flag: the file has since been relinked away and only the
    /// name persists `[SPEC-SC-095]`. The same `(subject_kind, subject_id)`
    /// shape `listener_flags` itself is keyed by.
    pub flag_kind: Option<&'static str>,
    pub flag_id: Option<String>,
    pub flagged: bool,
    /// The recording's own mbid, kept separate from `flag_id` -- that
    /// field is `passage_id` instead whenever no recording survives, and
    /// treating it as a recording id in that case would be wrong. This
    /// field exists so a row's title can be clicked through to a
    /// preference panel `[REQ-VIS-285]`; `None` when the row has no
    /// recording at all (unidentified audio, flagged by passage).
    pub mbid: Option<String>,
    /// The credited artist's own mbid, same row `HIST_ARTIST_EXPR` names.
    pub artist_mbid: Option<String>,
    /// The row's id in its own table -- `play_id` for a play,
    /// `rejection_id` for a skip. With `kind` it names the row, which is how
    /// the panel finds the one Rewind will play next `[SPEC-REW-070]`.
    pub row_id: i64,
}

/// The order of the Play History panel, newest first `[SPEC-REW-020]`.
///
/// Rows hold whole seconds, so the second alone leaves ties, and Rewind needs
/// the order to be total. **A skip before a play in the same second**: a play
/// row is written at the play threshold, at least six seconds before its
/// passage can leave, so a skip sharing its second came after it. Within one
/// table the later row has the higher id.
const HIST_ORDER: &str = "at DESC, rank ASC, row_id DESC";

/// Which table a history row is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistKind {
    Play,
    Skip,
}

impl HistKind {
    /// Its place among rows of one second, in `HIST_ORDER`.
    fn rank(self) -> i64 {
        match self {
            HistKind::Skip => 0,
            HistKind::Play => 1,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            HistKind::Play => "play",
            HistKind::Skip => "skip",
        }
    }
}

/// A Play History row's place in the panel's order `[SPEC-REW-030]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistKey {
    pub at: i64,
    pub kind: HistKind,
    pub row_id: i64,
}

/// A row as Rewind reads it: where it stands, and what it names. The uid is
/// `None` on a row whose passage was never recorded by uid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistRow {
    pub key: HistKey,
    pub passage_uid: Option<PassageUid>,
}

/// One candidate identity for a passage, as AcoustID reports it.
#[cfg(feature = "vipunen-support")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct Suggestion {
    pub mbid: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub score: f64,
}

/// A passage whose audio does not match the id it carries `[REQ-LIB-165]`.
#[cfg(feature = "vipunen-support")]
#[derive(Debug, Clone, serde::Serialize)]
pub struct ReviewItem {
    /// This node's number, for its own logic. A page names the passage by
    /// `passage_uid` and is never sent this `[IMPL-UID-072]`.
    #[serde(skip)]
    pub passage_id: i64,
    pub passage_uid: Option<PassageUid>,
    pub stored_mbid: String,
    /// When this row's own fingerprint check actually ran -- so the page can
    /// say what kind of check this is and how current it is, rather than
    /// leaving both to be inferred `[SPEC-SUI-198]`. A passage identified by
    /// some other means since (a release-tracklist match, a hand pick) does
    /// not retroactively update this: it is the AcoustID pass's own answer,
    /// timestamped, not a live view of the current id.
    pub checked_at: String,
    /// What the library currently believes, by the ordinary naming rules --
    /// which is what the listener sees, and so what is actually in question.
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// AcoustID's best score for this audio, 0 to 1.
    pub score: Option<f64>,
    /// What it says the audio is instead, best first.
    pub suggested: Vec<Suggestion>,
    /// How wrong this looks, worst first. See `SEVERITIES`.
    pub severity: &'static str,
    /// Rank of `severity`, so the page can sort and group without keeping its
    /// own copy of the order.
    pub rank: u8,
    /// The judgement already recorded, if any. Present so a decision can be
    /// looked at again and withdrawn: a review tool whose every answer is
    /// final is one you have to be careful with rather than one you can think
    /// in `[REQ-LIB-165]`.
    pub decision: Option<String>,
    pub chosen_mbid: Option<String>,
    pub chosen_release_mbid: Option<String>,
    /// Set once `apply_reviews` has written the change into the library. A
    /// decision that has only been recorded can be withdrawn outright; one
    /// that has been applied has to be reverted, which is a different act and
    /// gets a different button.
    pub applied: bool,
    /// A recorded-but-not-necessarily-applied artist correction
    /// `[SPEC-SUI-197]`, independent of `decision` above: the recording can
    /// be exactly right while its credit is not, so this exists whether or
    /// not the recording itself was ever reassigned.
    pub artist_review: Option<String>,
    pub artist_review_applied: bool,
}

/// A release the chosen recording appears on, for naming the album
/// `[REQ-LIB-165]`.
#[cfg(feature = "vipunen-support")]
#[derive(Debug, Clone, serde::Serialize)]
pub struct ReleaseOption {
    pub mbid: String,
    pub title: String,
    pub date: Option<String>,
    pub status: Option<String>,
    pub track_count: Option<i64>,
    /// Already the preferred one for this recording.
    pub chosen: bool,
}

/// How badly a stored id disagrees with the audio `[REQ-LIB-165]`.
///
/// A single "contradicted" flag is one bit, and one bit cannot tell a passage
/// playing under a completely wrong name from a remaster with its own MBID.
/// On this library that difference is 41 cases against 526, so it decides
/// whether the queue is worth opening.
///
/// The grades are the same distinctions `verify_ids.py` drew against the file
/// tags -- title agrees, artist agrees, neither -- applied here to evidence
/// that is actually independent.
#[cfg(feature = "vipunen-support")]
pub const SEVERITIES: [(&str, u8, &str); 7] = [
    ("no-mbid", 0, "no MusicBrainz id at all -- a migration placeholder"),
    ("wrong-song", 1, "neither the title nor the performer matches"),
    ("wrong-artist", 2, "same title, different performer"),
    ("wrong-title", 3, "same performer, different title"),
    ("different-id", 4, "the same recording under another MBID"),
    ("unverified", 5, "AcoustID does not know this audio; not evidence"),
    // Not a finding at all -- opened by hand, `[SPEC-SUI-199]`, on a passage
    // the fingerprint queue never flagged (or never checked). Ranked last:
    // if a passage is ALSO a real finding, that grade should win, not this.
    ("on-demand", 6, "opened by hand, not flagged by any automatic check"),
];

/// Does this even look like a MusicBrainz id?
///
/// The migration left 44 passages carrying `local:track:N`, which is not an
/// MBID and never was -- and two passages share `local:track:827`, so they do
/// not even identify a track uniquely. Everything downstream keys on this
/// string: play history, rotation, naming. A passage carrying one is not a
/// *questionable* identification, it is an absent one.
///
/// Shape-checked rather than prefix-checked, so any other non-conforming id
/// the migration produced is caught too, not just the one spelling of it.
#[cfg(feature = "vipunen-support")]
pub fn is_mbid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Grade one disagreement.
///
/// Absent evidence is never treated as agreement -- a suggestion whose artist
/// disagrees is a real finding. But a field nobody has an opinion about is not
/// a disagreement either: if the library holds no artist for the passage, or
/// no candidate names one, then the artist cannot be *wrong*, and grading it
/// `wrong-artist` would invent a dispute out of two silences. In that case the
/// title decides alone.
#[cfg(feature = "vipunen-support")]
fn grade(
    stored_mbid: &str,
    title: Option<&str>,
    artist: Option<&str>,
    suggested: &[Suggestion],
) -> (&'static str, u8) {
    // Checked before anything else, and regardless of what the audio says: a
    // passage with no real id is broken whether or not AcoustID recognises it,
    // and it cannot be "the same recording under another MBID" when it has
    // none. These lead the queue because they are certain rather than merely
    // likely -- and because a fingerprint match gives them their first real id.
    if !is_mbid(stored_mbid) {
        return ("no-mbid", 0);
    }
    if suggested.is_empty() {
        return ("unverified", 5);
    }
    let title_ok = title.is_some_and(|t| {
        suggested.iter().any(|s| s.title.as_deref().is_some_and(|x| same_title(t, x)))
    });
    let comparable = artist.is_some() && suggested.iter().any(|s| s.artist.is_some());
    if !comparable {
        return if title_ok { ("different-id", 4) } else { ("wrong-song", 1) };
    }
    let artist_ok = artist.is_some_and(|a| {
        suggested.iter().any(|s| s.artist.as_deref().is_some_and(|x| same_title(a, x)))
    });
    match (title_ok, artist_ok) {
        (true, true) => ("different-id", 4),
        (true, false) => ("wrong-artist", 2),
        (false, true) => ("wrong-title", 3),
        (false, false) => ("wrong-song", 1),
    }
}

/// Strip what differs between two spellings of one title without changing
/// which song it is: bracketed qualifiers, punctuation, case, leading article.
///
/// Deliberately blunt. It decides how a row is *labelled and ordered*, never
/// whether anything is changed, so a wrong answer costs a misfiled card.
#[cfg(feature = "vipunen-support")]
fn same_title(a: &str, b: &str) -> bool {
    fn norm(s: &str) -> String {
        let mut out = String::new();
        let mut depth = 0usize;
        for ch in s.chars() {
            match ch {
                '(' | '[' => depth += 1,
                ')' | ']' => depth = depth.saturating_sub(1),
                _ if depth == 0 => out.push(ch.to_ascii_lowercase()),
                _ => {}
            }
        }
        let cleaned: String = out
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { ' ' })
            .collect();
        let t = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        for article in ["the ", "a ", "an "] {
            if let Some(rest) = t.strip_prefix(article) {
                return rest.to_string();
            }
        }
        t
    }
    let (x, y) = (norm(a), norm(b));
    !x.is_empty() && x == y
}

#[cfg(feature = "vipunen-support")]
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ReviewProgress {
    /// False when the fingerprint pass has never been run and merged. "No
    /// findings" and "never looked" must not render the same.
    pub ran: bool,
    pub checked: i64,
    pub confirmed: i64,
    pub contradicted: i64,
    pub decided: i64,
}

/// A recorded-but-not-yet-applied boundary edit `[SPEC021 §2]`.
#[cfg(feature = "vipunen-support")]
#[derive(Debug, Clone, serde::Serialize)]
pub struct BoundaryReview {
    pub start_ms: u64,
    pub end_ms: u64,
    pub lead_in_ms: Option<u64>,
    pub lead_out_ms: Option<u64>,
    pub gain_db: Option<f64>,
    pub fade_in_ms: Option<u64>,
    pub fade_out_ms: Option<u64>,
    pub fade_in_curve: Option<String>,
    pub fade_out_curve: Option<String>,
}

/// What the editor's detection needs to know about a passage beyond its own
/// values `[SPEC-SUI-231]`: which parameter set applies (`kind`), where its
/// span came from, and how far a start or end may move before it reaches a
/// neighbouring passage of the same kind in the same file -- `None` on a
/// side with no neighbour, where the file's own edge is the limit.
#[cfg(feature = "vipunen-support")]
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct PassageContext {
    pub kind: String,
    pub boundary_src: String,
    pub prev_end_ms: Option<u64>,
    pub next_start_ms: Option<u64>,
}

/// A passage the segmentation cascade drew boundaries for, still waiting on
/// a look `[SPEC024 §7]`, `[SPEC-SA-124]`.
#[cfg(feature = "vipunen-support")]
#[derive(Debug, Clone, serde::Serialize)]
pub struct SegmentQueueItem {
    /// This node's number, for its own logic. A page names the passage by
    /// `passage_uid` and is never sent this `[IMPL-UID-072]`.
    #[serde(skip)]
    pub passage_id: i64,
    pub passage_uid: Option<PassageUid>,
    pub path: String,
    /// `radio` or `album` -- the cascade writes both for the same span from
    /// one file `[SPEC024 §1]`, `tools/segment_dao.py`'s own `for kind in
    /// ("radio", "album")`, and each is its own passage to confirm.
    pub kind: String,
    pub start_ms: i64,
    pub end_ms: i64,
    /// Always `computed:segment-cascade@<something>` here -- the queue's own
    /// selection criterion, carried along so a card can show it rather than
    /// the caller re-deriving what it already knows.
    pub boundary_src: String,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// The cascade's own confidence for this span, from `ingest_decisions`
    /// (`stage = 'segment'`) `[SPEC-SA-123]`, `[SPEC080 §4]` -- `None` when
    /// that stage never recorded one for this audio (an older cascade run,
    /// or a library that predates the table).
    pub confidence: Option<f64>,
    /// Which stage resolved it -- `grid:100%`, `rms_fallback`, `merged:2`
    /// -- the same short summary `ingest_decisions.outcome` already carries
    /// `[SPEC-SA-123]`.
    pub outcome: Option<String>,
    /// A decision (accept-as-is or a full correction) has been recorded for
    /// this passage but not yet folded in by
    /// `tools/apply_boundary_reviews.py` -- so the row still qualifies for
    /// this queue by `[SPEC-SA-124]`'s own literal `applied_at` criterion,
    /// but is not sitting untouched either. The same distinction
    /// `ReviewItem::decision`/`applied` draw for identification, collapsed
    /// to one flag here since a segmentation decision carries no verb worth
    /// showing back (there is only ever the one set of values, whichever
    /// route wrote them).
    pub decided: bool,
}

/// How much segmentation-cascade confirmation there is to do, and how much
/// has been done -- the same shape [`ReviewProgress`] gives the
/// identification queue, and for the same reason: an empty list alone
/// cannot say whether the cascade has never run, ran and produced nothing,
/// or produced things that have all since been confirmed.
#[cfg(feature = "vipunen-support")]
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct SegmentProgress {
    /// True once anything in `passages` carries a `computed:segment-cascade`
    /// `boundary_src` -- there is no separate "has this pass ever run" table
    /// the way `id_checks` is for fingerprinting, so the mark the cascade
    /// itself leaves behind is read directly instead.
    pub ran: bool,
    pub segmented: i64,
    pub confirmed: i64,
}

/// What to narrow a browse to. Every field is a whole-value match except `q`,
/// which is a substring -- the difference between "this artist" and "anything
/// that looks like this".
#[derive(Debug, Default, Clone)]
pub struct BrowseFilter {
    pub q: Option<String>,
    pub artist: Option<String>,
    /// An album by its displayed name. Every release of that name at once,
    /// so the page asks by `album_id` or `album_of` instead `[SPEC-AID-010]`.
    pub album: Option<String>,
    /// An album by its identity, as `browse_albums` names it in `id`
    /// `[SPEC-AID-020]`. Outranks `album`.
    pub album_id: Option<String>,
    /// The album this radio passage is shown under: how a track's own album
    /// is opened from a listing that never worked out its identity
    /// `[SPEC-AID-040]`. Outranks `album`.
    pub album_of: Option<i64>,
}

impl BrowseFilter {
    fn like(&self) -> String {
        self.q.as_deref().map(|s| format!("%{s}%")).unwrap_or_default()
    }
}

impl Library {
    /// Shown by name, sorted by sort name `[REQ-VIS-182]`: Bryan Adams under
    /// A, The Cars under C. An artist with no sort name sorts by its name.
    pub fn browse_artists(&self, f: &BrowseFilter) -> Result<Vec<BrowseGroup>, DbError> {
        let sql = format!(
            "SELECT artist, COUNT(*), SUM(plays), NULL, MIN(sort) FROM ( \
               SELECT {ARTIST_EXPR} AS artist, {ARTIST_SORT_EXPR} AS sort, {PLAYS_EXPR} AS plays \
                 FROM ({NAMED}) m LEFT JOIN __LIB__.file_tags ft ON ft.file_id = m.file_id) \
             WHERE artist IS NOT NULL AND artist <> '' \
               AND (?1 = '' OR artist LIKE ?1 OR sort LIKE ?1) \
             GROUP BY artist ORDER BY MIN(sort) COLLATE NOCASE, artist COLLATE NOCASE"
        );
        self.groups(&sql, rusqlite::params![f.like()], false)
    }

    /// Each album by its identity `[SPEC-AID-010]`, shown by its displayed
    /// name, under its release's own credit where the catalogue has one
    /// `[REQ-VIS-183]`, else its first passage's artist. The artist filter
    /// still matches the *track's* artist: John Sebastian's albums include
    /// Woodstock, which is shown as Various Artists.
    ///
    /// Grouped here rather than in SQL, because the identity of an album a
    /// file does not name depends on which albums the files that do name
    /// theirs make up `[SPEC-AID-030]` -- a second pass over the first.
    pub fn browse_albums(&self, f: &BrowseFilter) -> Result<Vec<BrowseGroup>, DbError> {
        let q = f.q.as_deref().map(str::to_lowercase).unwrap_or_default();
        let mut groups: Vec<BrowseGroup> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut theirs: HashSet<String> = HashSet::new();
        // In passage order, so an album's first passage -- its cover, and
        // its credit where its release has none -- is its lowest id.
        let mut index = self.album_index(true)?;
        index.sort_by_key(|a| a.passage);
        for a in index {
            if f.artist.is_some() && a.artist == f.artist {
                theirs.insert(a.id.clone());
            }
            match at.get(&a.id) {
                Some(&i) => {
                    groups[i].passages += 1;
                    groups[i].plays += a.plays;
                }
                None => {
                    at.insert(a.id.clone(), groups.len());
                    groups.push(BrowseGroup {
                        name: a.name,
                        artist: a.credit.or(a.artist),
                        passages: 1,
                        plays: a.plays,
                        sort: None,
                        passage: Some(a.passage),
                        passage_uid: None,
                        id: Some(a.id),
                        year: a.year,
                    });
                }
            }
        }
        groups.retain(|g| {
            let id = g.id.as_deref().unwrap_or_default();
            (q.is_empty() || g.name.to_lowercase().contains(&q))
                && (f.artist.is_none() || theirs.contains(id))
        });
        let key = |g: &BrowseGroup| {
            (g.name.to_lowercase(), g.artist.as_deref().unwrap_or_default().to_lowercase(), g.year.clone())
        };
        groups.sort_by_cached_key(key);
        let uids = self.uids_of(groups.iter().filter_map(|g| g.passage))?;
        for g in &mut groups {
            g.passage_uid = g.passage.and_then(|n| uids.get(&n).copied());
        }
        Ok(groups)
    }

    /// Every radio passage's album, by identity `[SPEC-AID-010]`.
    ///
    /// A file that names the release it was taken from `[SPEC-SC-125]` is on
    /// that release, and releases of one title and credit are one album --
    /// a set whose discs were matched to different editions, Billy Joel's
    /// *Greatest Hits I & II* to an Australian and a US one -- unless they
    /// are two: MusicBrainz says they are in different release groups, as
    /// Heart's two *Greatest Hits* are, or the files hold a recording twice,
    /// as two editions of *Woodstock* owned side by side do `[SPEC-AID-025]`.
    /// The desk library's 18 *Greatest Hits* differ by credit.
    ///
    /// A file that names none is shown under its recording's chosen release,
    /// a guess made one recording at a time -- one folder of *Ziggy Stardust*
    /// is on four releases that way -- so its album is its name and its
    /// release's credit, which the guesses agree on `[SPEC-AID-030]`. Where
    /// a file-named album has that name and credit, it is that album:
    /// otherwise a Beatles track whose file names no release would sit beside
    /// *Rubber Soul* as a second one. Where no credit is known, the name
    /// alone, as before: a track's own artist would split a compilation.
    ///
    /// A title and its credit always come from the one release, never one
    /// from a fallback to another `[REQ-VIS-183]`; a catalogue whose
    /// `releases` predates the column -- a speaker not yet synced, a phone
    /// not yet sent it -- knows no credit at all.
    ///
    /// `listing` asks for what the album listing shows and opening an album
    /// does not need: each track's plays and its artist. Without them the
    /// index is about a third cheaper -- 49 ms against 77 on the desk.
    fn album_index(&self, listing: bool) -> Result<Vec<AlbumOf>, DbError> {
        let col = |t: &str, c: &str| {
            if self.has_column("releases", c) {
                format!("NULLIF({t}.{c}, '')")
            } else {
                "NULL".to_string()
            }
        };
        let chosen = "(SELECT rr.release_mbid FROM __LIB__.release_recordings rr \
            JOIN __LIB__.releases rel ON rel.mbid = rr.release_mbid \
              WHERE rr.mbid = m.mbid ORDER BY rr.chosen DESC, rel.release_date, rel.title LIMIT 1)";
        // The chosen release is looked for only where the file names none:
        // asked in the join's own condition, it was looked for on every
        // passage, and the index cost 187 ms on the desk instead of 77 --
        // 1.78 s for the album listing on lempi02w, against 1.05 by name.
        let (own, own_join, cid) = if self.has_file_releases() {
            (
                format!("frel.mbid AS o1, frel.title AS o2, {} AS o3, frel.release_date AS o4, {} AS o5, f.path AS o6",
                        col("frel", "artist_credit"), col("frel", "release_group")),
                "LEFT JOIN __LIB__.files f ON f.file_id = m.file_id \
                 LEFT JOIN __LIB__.file_releases fr ON fr.audio_md5 = f.audio_md5 \
                 LEFT JOIN __LIB__.releases frel ON frel.mbid = fr.release_mbid",
                format!("CASE WHEN frel.mbid IS NULL THEN {chosen} END"),
            )
        } else {
            ("NULL AS o1, NULL AS o2, NULL AS o3, NULL AS o4, NULL AS o5, NULL AS o6".to_string(), "",
             chosen.to_string())
        };
        let (artist, plays) = if listing { (ARTIST_EXPR, PLAYS_EXPR) } else { ("NULL", "0") };
        let sql = format!(
            "SELECT x.pid, x.o1, x.o2, x.o3, x.o4, x.o5, x.o6, x.mbid, crel.title, {ccredit}, x.tag, x.artist, x.plays \
               FROM (SELECT m.passage_id AS pid, {own}, m.mbid AS mbid, ft.album AS tag, \
                            {artist} AS artist, {plays} AS plays, {cid} AS cid \
                       FROM ({NAMED}) m LEFT JOIN __LIB__.file_tags ft ON ft.file_id = m.file_id {own_join}) x \
               LEFT JOIN __LIB__.releases crel ON crel.mbid = x.cid",
            ccredit = col("crel", "artist_credit")
        );
        /// The release a passage's file was taken from.
        struct Own {
            id: String,
            title: String,
            credit: Option<String>,
            date: Option<String>,
            group: Option<String>,
        }
        struct Row {
            passage: i64,
            release: Option<Own>,
            path: String,
            recording: Option<String>,
            chosen: Option<(String, Option<String>)>,
            tag: Option<String>,
            artist: Option<String>,
            plays: i64,
        }
        let mut st = self.conn.prepare(&sql).map_err(DbError::query)?;
        let rows: Vec<Row> = st
            .query_map([], |r| {
                let release = match (r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?) {
                    (Some(id), Some(title)) if !title.is_empty() => {
                        Some(Own { id, title, credit: r.get(3)?, date: r.get(4)?, group: r.get(5)? })
                    }
                    _ => None,
                };
                let chosen = r.get::<_, Option<String>>(8)?.filter(|t| !t.is_empty())
                    .map(|t| r.get(9).map(|c| (t, c))).transpose()?;
                Ok(Row {
                    passage: r.get(0)?,
                    release,
                    path: r.get::<_, Option<String>>(6)?.unwrap_or_default(),
                    recording: r.get(7)?,
                    chosen,
                    tag: r.get::<_, Option<String>>(10)?.filter(|t| !t.is_empty()),
                    artist: r.get(11)?,
                    plays: r.get(12)?,
                })
            })
            .map_err(DbError::query)?
            .collect::<rusqlite::Result<_>>()
            .map_err(DbError::query)?;

        // Each file-named release: its first file, which orders the parts of
        // a set as its folders do; the recordings its files hold; its size.
        struct Release<'a> {
            title: &'a str,
            credit: Option<&'a str>,
            date: Option<&'a str>,
            group: Option<&'a str>,
            first: &'a str,
            recordings: HashSet<&'a str>,
            passages: usize,
        }
        let mut releases: HashMap<&str, Release> = HashMap::new();
        for r in &rows {
            if let Some(own) = &r.release {
                let rel = releases.entry(own.id.as_str()).or_insert_with(|| Release {
                    title: &own.title, credit: own.credit.as_deref(), date: own.date.as_deref(),
                    group: own.group.as_deref(), first: &r.path, recordings: HashSet::new(), passages: 0,
                });
                rel.first = rel.first.min(r.path.as_str());
                rel.passages += 1;
                if let Some(rec) = &r.recording {
                    rel.recordings.insert(rec);
                }
            }
        }
        // Releases of one title and credit, in folder order, each joining
        // the first album it can: none of a group of its own, none of a
        // recording it holds. The album is known by its first part.
        let mut alike: HashMap<(&str, Option<&str>), Vec<&str>> = HashMap::new();
        for (id, rel) in &releases {
            alike.entry((rel.title, rel.credit)).or_default().push(id);
        }
        // release -> (the album's first part, this part's place in it)
        let mut part: HashMap<&str, (&str, usize)> = HashMap::new();
        // title and credit -> the largest album of them, for the rest to join
        let mut named: HashMap<(&str, Option<&str>), (&str, usize)> = HashMap::new();
        for (key, mut ids) in alike {
            ids.sort_by_key(|id| (releases[id].first, *id));
            let mut albums: Vec<Vec<&str>> = Vec::new();
            for id in ids {
                let rel = &releases[id];
                let fits = |album: &Vec<&str>| album.iter().all(|other| {
                    let o = &releases[other];
                    (rel.group.is_none() || o.group.is_none() || rel.group == o.group)
                        && rel.recordings.is_disjoint(&o.recordings)
                });
                match albums.iter_mut().find(|a| fits(a)) {
                    Some(album) => album.push(id),
                    None => albums.push(vec![id]),
                }
            }
            for album in &albums {
                let size: usize = album.iter().map(|id| releases[id].passages).sum();
                for (place, id) in album.iter().enumerate() {
                    part.insert(id, (album[0], place));
                }
                let slot = named.entry(key).or_insert((album[0], size));
                if size > slot.1 || (size == slot.1 && album[0] < slot.0) {
                    *slot = (album[0], size);
                }
            }
        }
        let year = |d: Option<&str>| d.map(|d| d.chars().take(4).collect::<String>()).filter(|y| !y.is_empty());

        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let (id, name, credit, year, place) = match &r.release {
                Some(own) => {
                    let (first, place) = part[own.id.as_str()];
                    (format!("r:{first}"), own.title.clone(), own.credit.clone(), year(releases[first].date), place)
                }
                None => {
                    let (name, credit) = match (&r.chosen, &r.tag) {
                        (Some((t, c)), _) => (t.clone(), c.clone()),
                        (None, Some(tag)) => (tag.clone(), None),
                        (None, None) => continue,
                    };
                    match named.get(&(name.as_str(), credit.as_deref())) {
                        Some((first, _)) => {
                            let y = year(releases[first].date);
                            (format!("r:{first}"), name, credit, y, 0)
                        }
                        None => (format!("n:{name}\u{1f}{}", credit.as_deref().unwrap_or_default()),
                                 name, credit, None, 0),
                    }
                }
            };
            out.push(AlbumOf { passage: r.passage, id, name, credit, year, place, artist: r.artist.clone(),
                               plays: r.plays });
        }
        Ok(out)
    }

    /// The radio passages of one album, by its identity or by one of its
    /// passages `[SPEC-AID-040]`, each with its part's place in the album;
    /// `None` when the filter names neither.
    fn album_members(&self, f: &BrowseFilter) -> Result<Option<HashMap<i64, usize>>, DbError> {
        if f.album_id.is_none() && f.album_of.is_none() {
            return Ok(None);
        }
        let index = self.album_index(false)?;
        let id = match (&f.album_id, f.album_of) {
            (Some(id), _) => Some(id.clone()),
            (None, Some(p)) => index.iter().find(|a| a.passage == p).map(|a| a.id.clone()),
            (None, None) => None,
        };
        Ok(Some(index.into_iter().filter(|a| Some(&a.id) == id.as_ref()).map(|a| (a.passage, a.place)).collect()))
    }

    fn groups(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
        with_artist: bool,
    ) -> Result<Vec<BrowseGroup>, DbError> {
        let mut st = self.conn.prepare(sql).map_err(DbError::query)?;
        let rows = st
            .query_map(params, |r| {
                Ok(BrowseGroup {
                    name: r.get(0)?,
                    passages: r.get(1)?,
                    plays: r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    artist: if with_artist { r.get(3)? } else { None },
                    // Only the artist listing selects a fifth column.
                    sort: r.get::<_, Option<String>>(4).ok().flatten(),
                    // And only the album listing a sixth.
                    passage: r.get::<_, Option<i64>>(5).ok().flatten(),
                    passage_uid: None,
                    id: None,
                    year: None,
                })
            })
            .map_err(DbError::query)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(DbError::query)
    }

    /// Passages the audio disagrees with, oldest check first `[REQ-LIB-165]`.
    ///
    /// Only `contradicted`: a fingerprint that matched something else with high
    /// confidence. `unmatched` is not evidence of anything -- AcoustID simply
    /// has no entry -- and putting those in front of a person would bury the
    /// real findings under thousands of non-findings.
    ///
    /// Already-decided passages are excluded, so the queue empties as it is
    /// worked through rather than re-presenting settled questions.
    #[cfg(feature = "vipunen-support")]
    pub fn review_queue(&self, limit: usize) -> Result<Vec<ReviewItem>, DbError> {
        // `id_checks` is written by the fingerprint pass, not by the player, so
        // on a library where that has never been run the table is simply absent
        // -- and a query naming a missing table FAILS rather than returning
        // nothing. That exact mistake blanked the browse page twice. Nothing to
        // review is a legitimate state and must not look like a broken page.
        // A locally-ingested id is excluded only when AcoustID also drew a
        // blank. Both halves matter:
        //
        // * `local:ingest` + `unmatched` is self-published music -- nothing
        //   can name it, and asking a person would be an unanswerable question
        //   parked at the top of the queue for ever.
        // * `local:ingest` + `contradicted` is a commercial album ingested
        //   from a folder, where AcoustID *does* know what it is. That is the
        //   most useful row in the queue: a placeholder with the real
        //   recording sitting beside it, ready to accept.
        //
        // The migration's `local:track:N` carries `inherited:mulib`, so it is
        // never excluded on either count -- it really is a broken id.
        //
        // `id_reviews` is checked too: it is created by `PlayerStore::open`,
        // which any running server has done, but this handle does not itself
        // guarantee it.
        if !self.has_table("id_checks") || !self.has_table("id_reviews")
            || !self.has_table("artist_reviews")
        {
            return Ok(Vec::new());
        }
        // Decided passages come back too, carrying their judgement, so that a
        // decision can be found again and withdrawn. They are a separate grade
        // on the page and switched off by default, so working through the
        // queue still shortens it.
        // `artist_reviews` is joined here too, though it corrects a table
        // `id_checks`/`id_reviews` never touch `[SPEC-SUI-197]` -- reachability
        // for this correction rides on whatever else put the passage in front
        // of a person, since nothing about a right recording's wrong credit
        // makes AcoustID disagree with anything. Joined by `m.mbid` -- the
        // passage's CURRENT recording link, which `NAMED` already computes --
        // not by passage, since the table is keyed by recording.
        let album = self.album_expr("m.file_id");
        let sql = format!(
            "SELECT c.passage_id, c.stored_mbid, c.score, c.suggested, \
                    {TITLE_EXPR}, {ARTIST_EXPR}, {album}, \
                    v.decision, v.chosen_mbid, v.chosen_release_mbid, v.applied_at, \
                    a.artist_name, a.applied_at, c.checked_at \
               FROM __LIB__.id_checks c \
               JOIN ({NAMED}) m ON m.passage_id = c.passage_id \
               LEFT JOIN __LIB__.file_tags ft ON ft.file_id = m.file_id \
               LEFT JOIN __LIB__.passages pu ON pu.passage_id = c.passage_id \
               LEFT JOIN id_reviews v ON v.passage_uid = pu.passage_uid \
               LEFT JOIN artist_reviews a ON a.recording_mbid = m.mbid \
              WHERE c.verdict IN ('contradicted', 'unmatched') \
                AND NOT (c.verdict = 'unmatched' \
                         AND EXISTS (SELECT 1 FROM __LIB__.passage_recordings pr \
                                      WHERE pr.passage_id = c.passage_id \
                                        AND pr.source = 'local:ingest')) \
              ORDER BY c.score DESC, c.passage_id LIMIT ?1"
        );
        let mut st = self.conn.prepare(&sql).map_err(DbError::query)?;
        let rows = st
            .query_map([limit as i64], |r| {
                let raw: Option<String> = r.get(3)?;
                // A malformed payload becomes an empty list rather than an
                // error: the row is still worth showing, minus its options.
                let suggested: Vec<Suggestion> = raw
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default();
                let title: Option<String> = r.get(4)?;
                let artist: Option<String> = r.get(5)?;
                let stored_mbid: String = r.get(1)?;
                let (severity, rank) =
                    grade(&stored_mbid, title.as_deref(), artist.as_deref(), &suggested);
                let applied_at: Option<String> = r.get(10)?;
                let artist_review: Option<String> = r.get(11)?;
                let artist_review_applied_at: Option<String> = r.get(12)?;
                let checked_at: String = r.get(13)?;
                Ok(ReviewItem {
                    passage_id: r.get(0)?,
                    passage_uid: None,
                    stored_mbid,
                    checked_at,
                    score: r.get(2)?,
                    suggested,
                    title,
                    artist,
                    album: r.get(6)?,
                    severity,
                    rank,
                    decision: r.get(7)?,
                    chosen_mbid: r.get(8)?,
                    chosen_release_mbid: r.get(9)?,
                    applied: applied_at.is_some(),
                    artist_review,
                    artist_review_applied: artist_review_applied_at.is_some(),
                })
            })
            .map_err(DbError::query)?;
        let mut items: Vec<ReviewItem> = rows
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(DbError::query)?;
        // Worst first. Within a grade the strongest match leads, which is the
        // order the query already produced -- `sort_by_key` is stable, so that
        // ordering survives.
        items.sort_by_key(|i| i.rank);
        let uids = self.uids_of(items.iter().map(|i| i.passage_id))?;
        for i in &mut items {
            i.passage_uid = uids.get(&i.passage_id).copied();
        }
        Ok(items)
    }

    /// One passage's own review card, whether or not the fingerprint pass
    /// ever flagged it `[SPEC-SUI-199]`.
    ///
    /// `review_queue` above is deliberately narrow -- CONTRADICTED findings
    /// only, so a person is never shown the thousands of passages nothing is
    /// wrong with. That narrowness was also, by accident, the only door: a
    /// passage that is simply unchecked, or whose stored id is merely not
    /// the one a person wants, had no way to reach the search-and-reassign
    /// box at all `[SPEC-SUI-196]` even though nothing about that box
    /// actually depends on being a finding. This is the same card, built
    /// for one named passage regardless of `id_checks`.
    ///
    /// The live recording link (`m.mbid`), not `id_checks.stored_mbid` --
    /// that column is the id *at the time the fingerprint check ran*, which
    /// for a never-checked passage does not exist, and for a since-reassigned
    /// one would be stale. `checked_at` absent means never checked, not
    /// "checked and found nothing to say" -- the two are different states, so
    /// severity becomes its own `on-demand` grade rather than either
    /// `unverified` (which claims AcoustID looked and shrugged) or a
    /// fabricated timestamp.
    #[cfg(feature = "vipunen-support")]
    pub fn review_item_for(&self, passage_id: i64) -> Option<ReviewItem> {
        if !self.has_table("id_checks") || !self.has_table("id_reviews")
            || !self.has_table("artist_reviews")
        {
            return None;
        }
        let album = self.album_expr("m.file_id");
        let sql = format!(
            "SELECT m.passage_id, COALESCE(m.mbid, 'local:none'), c.score, c.suggested, \
                    {TITLE_EXPR}, {ARTIST_EXPR}, {album}, \
                    v.decision, v.chosen_mbid, v.chosen_release_mbid, v.applied_at, \
                    a.artist_name, a.applied_at, c.checked_at \
               FROM ({NAMED_ANY}) m \
               LEFT JOIN __LIB__.file_tags ft ON ft.file_id = m.file_id \
               LEFT JOIN __LIB__.id_checks c ON c.passage_id = m.passage_id \
               LEFT JOIN __LIB__.passages pu ON pu.passage_id = m.passage_id \
               LEFT JOIN id_reviews v ON v.passage_uid = pu.passage_uid \
               LEFT JOIN artist_reviews a ON a.recording_mbid = m.mbid \
              WHERE m.passage_id = ?1"
        );
        self.conn
            .query_row(&sql, [passage_id], |r| {
                let raw: Option<String> = r.get(3)?;
                let suggested: Vec<Suggestion> =
                    raw.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                let title: Option<String> = r.get(4)?;
                let artist: Option<String> = r.get(5)?;
                let stored_mbid: String = r.get(1)?;
                let checked_at: Option<String> = r.get(13)?;
                let (severity, rank) = match &checked_at {
                    Some(_) => grade(&stored_mbid, title.as_deref(), artist.as_deref(), &suggested),
                    None => ("on-demand", 6),
                };
                let applied_at: Option<String> = r.get(10)?;
                let artist_review: Option<String> = r.get(11)?;
                let artist_review_applied_at: Option<String> = r.get(12)?;
                Ok(ReviewItem {
                    passage_id: r.get(0)?,
                    passage_uid: None,
                    stored_mbid,
                    checked_at: checked_at.unwrap_or_else(|| "never".to_string()),
                    score: r.get(2)?,
                    suggested,
                    title,
                    artist,
                    album: r.get(6)?,
                    severity,
                    rank,
                    decision: r.get(7)?,
                    chosen_mbid: r.get(8)?,
                    chosen_release_mbid: r.get(9)?,
                    applied: applied_at.is_some(),
                    artist_review,
                    artist_review_applied: artist_review_applied_at.is_some(),
                })
            })
            .ok()
            .map(|mut item| {
                item.passage_uid = self.uids_of([item.passage_id]).ok().and_then(|mut u| u.remove(&item.passage_id));
                item
            })
    }

    /// Releases this recording appears on, for choosing which album to call it
    /// `[REQ-LIB-165]`.
    ///
    /// A recording is on many releases -- the album, the remaster, three
    /// compilations -- and `ALBUM_EXPR` picks by `chosen DESC` then date. That
    /// resolves ties by age, which is a guess. This lets the answer be stated.
    ///
    /// Only releases Vipunen has already fetched can be offered. A recording new
    /// to the library has none, and the album then falls back to the file's own
    /// tag, which is the designed fallback rather than a failure.
    #[cfg(feature = "vipunen-support")]
    pub fn releases_for(&self, recording_mbid: &str) -> Result<Vec<ReleaseOption>, DbError> {
        if !self.has_table("release_recordings") {
            return Ok(Vec::new());
        }
        let mut st = self
            .conn
            .prepare(
                "SELECT rel.mbid, rel.title, rel.release_date, rel.status, \
                        rel.track_count, COALESCE(rr.chosen, 0) \
                   FROM __LIB__.release_recordings rr \
                   JOIN __LIB__.releases rel ON rel.mbid = rr.release_mbid \
                  WHERE rr.mbid = ?1 \
                  ORDER BY rr.chosen DESC, rel.release_date, rel.title",
            )
            .map_err(DbError::query)?;
        let rows = st
            .query_map([recording_mbid], |r| {
                Ok(ReleaseOption {
                    mbid: r.get(0)?,
                    title: r.get(1)?,
                    date: r.get(2)?,
                    status: r.get(3)?,
                    track_count: r.get(4)?,
                    chosen: r.get::<_, i64>(5)? != 0,
                })
            })
            .map_err(DbError::query)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(DbError::query)
    }

    /// The stored cover for a passage's recording `[REQ-VIS-170]`.
    ///
    /// Looked up through the release Vipunen chose when that release has the
    /// art; otherwise through any other release known to carry the same
    /// recording. Vipunen's pick and a hand-curated pick (MuLibPlay's, notably
    /// `[GDE-PHS-010]`) often name different pressings of the same release,
    /// and a recording without art is worse than one shown under a release
    /// that is not quite the chosen edition -- so `covers.rs` already takes
    /// this same fallback for the MPD-facing cover file, and this matches it.
    /// Failing every release, the file's own cover, in `file_art` by its
    /// signature `[SPEC-COV-040]` -- a file no release's cover reaches. This
    /// is the whole of the lookup: Lempi shows covers from the catalogue alone
    /// `[SPEC-COV-010]`.
    ///
    /// Absent table, absent row and a blob too small to be a picture all mean
    /// the same thing to the caller: no art, show nothing.
    pub fn stored_art(&self, passage_id: i64, back: bool) -> Option<crate::tags::Artwork> {
        let col = if back { "back" } else { "front" };
        let big = |d: &Vec<u8>| d.len() >= crate::tags::MIN_ART_BYTES;
        let by_release = || -> Option<Vec<u8>> {
            if !self.has_table("cover_art") {
                return None;
            }
            self.conn
                .query_row(
                    &format!(
                        "SELECT a.{col} FROM __LIB__.cover_art a \
                           JOIN __LIB__.release_recordings rr ON rr.release_mbid = a.release_mbid \
                           JOIN __LIB__.passage_recordings pr ON pr.mbid = rr.mbid \
                          WHERE pr.passage_id = ?1 AND a.{col} IS NOT NULL \
                          ORDER BY rr.chosen DESC LIMIT 1"
                    ),
                    [passage_id],
                    |r| r.get(0),
                )
                .ok()
        };
        let by_file = || -> Option<Vec<u8>> {
            if !self.has_table("file_art") {
                return None;
            }
            self.conn
                .query_row(
                    &format!(
                        "SELECT a.{col} FROM __LIB__.file_art a \
                           JOIN __LIB__.files f ON f.audio_md5 = a.audio_md5 \
                           JOIN __LIB__.passages p ON p.file_id = f.file_id \
                          WHERE p.passage_id = ?1 AND a.{col} IS NOT NULL"
                    ),
                    [passage_id],
                    |r| r.get(0),
                )
                .ok()
        };
        // The cover of the disc the file was taken from comes first
        // `[SPEC-SC-125]`: a hit ripped from a compilation shows the
        // compilation's sleeve, not its album's.
        let by_file_release = || -> Option<Vec<u8>> {
            if !self.has_file_releases() || !self.has_table("cover_art") {
                return None;
            }
            self.conn
                .query_row(
                    &format!(
                        "SELECT a.{col} FROM __LIB__.cover_art a \
                           JOIN __LIB__.file_releases fr ON fr.release_mbid = a.release_mbid \
                           JOIN __LIB__.files f ON f.audio_md5 = fr.audio_md5 \
                           JOIN __LIB__.passages p ON p.file_id = f.file_id \
                          WHERE p.passage_id = ?1 AND a.{col} IS NOT NULL"
                    ),
                    [passage_id],
                    |r| r.get(0),
                )
                .ok()
        };
        let data = by_file_release()
            .filter(big)
            .or_else(|| by_release().filter(big))
            .or_else(|| by_file().filter(big))?;
        // Sniffed rather than stored: the archive serves JPEG and PNG, and a
        // wrong Content-Type would render as a broken image.
        let media_type = if data.starts_with(&[0x89, b'P', b'N', b'G']) {
            "image/png"
        } else {
            "image/jpeg"
        };
        Some(crate::tags::Artwork { media_type: media_type.into(), data })
    }

    /// How much reviewing there is to do, and how much has been done.
    ///
    /// Returned even when `id_checks` has never been created -- the pass may
    /// simply not have been run -- because "no findings" and "never looked"
    /// are different states and the page says which one it is in.
    ///
    /// A table that does not exist yet is a count of nothing; a count that
    /// fails is an error, never a zero -- "0 contradicted" from a query that
    /// could not run reads exactly like a clean library (review O-04, CLAUDE.md
    /// §6). The page already says when it cannot read the queue.
    #[cfg(feature = "vipunen-support")]
    pub fn review_progress(&self) -> Result<ReviewProgress, DbError> {
        let ran = self.has_table("id_checks");
        let n = |sql: &str| -> Result<i64, DbError> { self.count(sql) };
        Ok(ReviewProgress {
            ran,
            checked: if ran { n("SELECT COUNT(*) FROM __LIB__.id_checks")? } else { 0 },
            contradicted: if ran { n("SELECT COUNT(*) FROM __LIB__.id_checks WHERE verdict = 'contradicted'")? } else { 0 },
            confirmed: if ran { n("SELECT COUNT(*) FROM __LIB__.id_checks WHERE verdict = 'confirmed'")? } else { 0 },
            decided: if self.has_table("id_reviews") { n("SELECT COUNT(*) FROM id_reviews")? } else { 0 },
        })
    }

    /// One `COUNT(*)`, its failure an error naming the query.
    #[cfg(feature = "vipunen-support")]
    fn count(&self, sql: &str) -> Result<i64, DbError> {
        self.conn.query_row(sql, [], |r| r.get(0)).map_err(|e| DbError::query(e).during(sql))
    }

    /// A recorded-but-not-yet-applied boundary edit, if there is one
    /// `[SPEC021 §2]`. Reopening the editor after a commit must show the
    /// edit that was made, not the stale automatic values it drafted over --
    /// so `/edit/:id/info` prefers this when it exists.
    ///
    /// `boundary_reviews` is created by `PlayerStore::open`, but this handle
    /// does not itself guarantee that has run -- guarded the same way
    /// `review_queue` guards `id_checks`, since a query naming a table that
    /// does not exist fails outright rather than finding nothing.
    #[cfg(feature = "vipunen-support")]
    pub fn boundary_review(&self, passage_id: i64) -> Option<BoundaryReview> {
        if !self.has_table("boundary_reviews") {
            return None;
        }
        self.conn
            .query_row(
                "SELECT start_ms, end_ms, lead_in_ms, lead_out_ms, gain_db,
                        fade_in_ms, fade_out_ms, fade_in_curve, fade_out_curve
                   FROM boundary_reviews
                  WHERE passage_uid = (SELECT passage_uid FROM __LIB__.passages WHERE passage_id = ?1)",
                [passage_id],
                |r| {
                    Ok(BoundaryReview {
                        start_ms: r.get::<_, i64>(0)? as u64,
                        end_ms: r.get::<_, i64>(1)? as u64,
                        lead_in_ms: r.get::<_, Option<i64>>(2)?.map(|v| v as u64),
                        lead_out_ms: r.get::<_, Option<i64>>(3)?.map(|v| v as u64),
                        gain_db: r.get(4)?,
                        fade_in_ms: r.get::<_, Option<i64>>(5)?.map(|v| v as u64),
                        fade_out_ms: r.get::<_, Option<i64>>(6)?.map(|v| v as u64),
                        fade_in_curve: r.get(7)?,
                        fade_out_curve: r.get(8)?,
                    })
                },
            )
            .ok()
    }

    /// A passage's kind, provenance and same-kind neighbours in its own file
    /// `[SPEC-SUI-231]`. A neighbour is judged by its stored span: the
    /// nearest one starting before this passage bounds its start, the
    /// nearest one starting after it bounds its end.
    #[cfg(feature = "vipunen-support")]
    pub fn passage_context(&self, passage_id: i64) -> Option<PassageContext> {
        self.conn
            .query_row(
                "SELECT p.kind, p.boundary_src,
                        (SELECT MAX(q.end_ms) FROM __LIB__.passages q
                          WHERE q.file_id = p.file_id AND q.kind = p.kind
                            AND q.passage_id != p.passage_id AND q.start_ms < p.start_ms),
                        (SELECT MIN(q.start_ms) FROM __LIB__.passages q
                          WHERE q.file_id = p.file_id AND q.kind = p.kind
                            AND q.passage_id != p.passage_id AND q.start_ms > p.start_ms)
                   FROM __LIB__.passages p WHERE p.passage_id = ?1",
                [passage_id],
                |r| {
                    Ok(PassageContext {
                        kind: r.get(0)?,
                        boundary_src: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        prev_end_ms: r.get::<_, Option<i64>>(2)?.map(|v| v.max(0) as u64),
                        next_start_ms: r.get::<_, Option<i64>>(3)?.map(|v| v.max(0) as u64),
                    })
                },
            )
            .ok()
    }

    /// Passages the segmentation cascade drew boundaries for and nobody has
    /// confirmed yet `[SPEC024 §7]`, `[SPEC-SA-124]`.
    ///
    /// Parallel to `review_queue` above: `boundary_src LIKE
    /// 'computed:segment-cascade%'`, with no `boundary_reviews` row whose
    /// `applied_at` is set -- i.e. never confirmed, whether by "accept
    /// as-is" (`PlayerStore::accept_segment`) or a full correction through
    /// the waveform editor `[SPEC021]`. Both write the same table, so one
    /// `NOT EXISTS` covers either kind of confirmation.
    ///
    /// `boundary_reviews` is created by `PlayerStore::open`, not by this
    /// read-only handle, so its absence is guarded the same way
    /// `boundary_review` above guards it, and `review_queue` guards
    /// `id_checks`: a query naming a missing table fails outright rather
    /// than finding nothing, and "nothing to review" must not look like a
    /// broken page.
    ///
    /// `ingest_decisions` `[SPEC080 §4]` is joined for `confidence`/
    /// `outcome` only when the table exists -- it is core schema on any
    /// library `sql/schema.sql` built, but is never required for the queue
    /// itself to work, so an older library that predates it still gets a
    /// queue, just without that one extra column.
    #[cfg(feature = "vipunen-support")]
    pub fn segment_queue(&self, limit: usize) -> Result<Vec<SegmentQueueItem>, DbError> {
        if !self.has_table("boundary_reviews") {
            return Ok(Vec::new());
        }
        let (confidence_expr, outcome_expr) = if self.has_table("ingest_decisions") {
            (
                "(SELECT d.confidence FROM ingest_decisions d \
                    WHERE d.audio_md5 = f.audio_md5 AND d.stage = 'segment' \
                    ORDER BY d.decided_at DESC, d.decision_id DESC LIMIT 1)",
                "(SELECT d.outcome FROM ingest_decisions d \
                    WHERE d.audio_md5 = f.audio_md5 AND d.stage = 'segment' \
                    ORDER BY d.decided_at DESC, d.decision_id DESC LIMIT 1)",
            )
        } else {
            ("NULL", "NULL")
        };
        // `m`/`ft` are the same naming shape `NAMED`/`ARTIST_EXPR`/
        // `ALBUM_EXPR`/`TITLE_EXPR` already establish, rebuilt locally rather
        // than reused: `NAMED` restricts to `kind = 'radio'`, and the
        // cascade's `album` passages `[SPEC024 §1]` belong in this queue too.
        let album = self.album_expr("p.file_id");
        let sql = format!(
            "SELECT p.passage_id, f.path, p.kind, p.start_ms, p.end_ms, p.boundary_src, \
                    {TITLE_EXPR}, {ARTIST_EXPR}, {album}, \
                    {confidence_expr}, {outcome_expr}, \
                    EXISTS (SELECT 1 FROM boundary_reviews br2 WHERE br2.passage_uid = p.passage_uid) \
               FROM __LIB__.passages p \
               JOIN __LIB__.files f ON f.file_id = p.file_id \
               LEFT JOIN __LIB__.file_tags ft ON ft.file_id = p.file_id \
               LEFT JOIN (SELECT p2.passage_id AS passage_id, \
                                 (SELECT pr.mbid FROM __LIB__.passage_recordings pr \
                                   WHERE pr.passage_id = p2.passage_id \
                                   ORDER BY pr.weight DESC, pr.mbid LIMIT 1) AS mbid \
                            FROM __LIB__.passages p2) m ON m.passage_id = p.passage_id \
              WHERE p.boundary_src LIKE 'computed:segment-cascade%' \
                AND NOT EXISTS (SELECT 1 FROM boundary_reviews br \
                                 WHERE br.passage_uid = p.passage_uid \
                                   AND br.applied_at IS NOT NULL) \
              ORDER BY p.passage_id LIMIT ?1"
        );
        let mut st = self.conn.prepare(&sql).map_err(DbError::query)?;
        let rows = st
            .query_map([limit as i64], |r| {
                Ok(SegmentQueueItem {
                    passage_id: r.get(0)?,
                    passage_uid: None,
                    path: r.get(1)?,
                    kind: r.get(2)?,
                    start_ms: r.get(3)?,
                    end_ms: r.get(4)?,
                    boundary_src: r.get(5)?,
                    title: r.get(6)?,
                    artist: r.get(7)?,
                    album: r.get(8)?,
                    confidence: r.get(9)?,
                    outcome: r.get(10)?,
                    decided: r.get::<_, i64>(11)? != 0,
                })
            })
            .map_err(DbError::query)?;
        let mut items = rows.collect::<rusqlite::Result<Vec<_>>>().map_err(DbError::query)?;
        let uids = self.uids_of(items.iter().map(|i| i.passage_id))?;
        for i in &mut items {
            i.passage_uid = uids.get(&i.passage_id).copied();
        }
        Ok(items)
    }

    /// How much segmentation-cascade confirmation there is to do, and how
    /// much has been done `[SPEC024 §7]`. Read the same defensive way
    /// `review_progress` above is: every count comes back `0` rather than an
    /// error when the table behind it (`boundary_reviews`) does not exist
    /// yet, since "no findings" and "never looked" must still be told apart
    /// by `ran` rather than by which query happened to fail.
    ///
    /// **Both counts are live snapshots of `passages.boundary_src`, not a
    /// running total.** Unlike `id_checks` (never rewritten once written),
    /// `tools/apply_boundary_reviews.py` flips a passage's `boundary_src` to
    /// `'manual'` the moment it folds a confirmed decision in -- so a fully
    /// applied passage stops matching `LIKE 'computed:segment-cascade%'`
    /// altogether and drops out of *both* `segmented` and `confirmed`
    /// together, rather than moving from the first bucket to the second.
    /// `confirmed` is therefore only ever the count sitting in the window
    /// between a decision being recorded here and that tool next applying
    /// it -- correct as "how much is left", not as history, and there is no
    /// column recording a passage's origin once `boundary_src` has moved on
    /// from it `[SPEC-SC-045]`.
    #[cfg(feature = "vipunen-support")]
    pub fn segment_progress(&self) -> Result<SegmentProgress, DbError> {
        let segmented =
            self.count("SELECT COUNT(*) FROM __LIB__.passages WHERE boundary_src LIKE 'computed:segment-cascade%'")?;
        // No `boundary_reviews` yet is nothing confirmed; a count that fails is an
        // error, as for `review_progress`.
        let confirmed = if self.has_table("boundary_reviews") {
            self.count(
                "SELECT COUNT(*) FROM __LIB__.passages p \
                   JOIN boundary_reviews br ON br.passage_uid = p.passage_uid \
                  WHERE p.boundary_src LIKE 'computed:segment-cascade%' \
                    AND br.applied_at IS NOT NULL",
            )?
        } else {
            0
        };
        Ok(SegmentProgress { ran: segmented > 0, segmented, confirmed })
    }

    /// Whether `name` is reachable on this connection, in **any** attached
    /// schema -- not just `main`.
    ///
    /// `sqlite_master` is per-schema, and this asked `main` alone. Post-split
    /// `main` is the *listener* half, so every catalogue table checked here
    /// read as absent: `id_checks`, `release_recordings`, `cover_art`,
    /// `ingest_decisions`. The callers then do whatever they do when a table
    /// is genuinely missing, which is the quiet half of the failure -- no
    /// error, just a feature that stops existing.
    ///
    /// Found live 2026-09-11 on the review page, which rendered "the
    /// fingerprint pass has not been run against this library yet" over a
    /// progress object it had filled in correctly on the same request:
    /// `checked: 8273, contradicted: 604, ran: false`. The counts come from
    /// `__LIB__.`-qualified queries and were right; only this unqualified
    /// existence check was wrong. `/review/passage/12169` 404'd for a passage
    /// that exists.
    ///
    /// The same shape `tools/` hit when the desktop split, fixed there as
    /// `lempi_db.tables()` and never given a Rust equivalent -- `[PI-OWE-010]`'s
    /// pattern, a catalogue question asked with the listener as `main`. This
    /// is that equivalent: ask every schema `PRAGMA database_list` reports,
    /// which is one schema when nothing is attached and costs the same as
    /// before.
    fn has_table(&self, name: &str) -> bool {
        let schemas: Vec<String> = match self.conn.prepare("PRAGMA database_list") {
            Ok(mut stmt) => match stmt.query_map([], |r| r.get::<_, String>(1)) {
                Ok(rows) => rows.filter_map(Result::ok).collect(),
                Err(_) => return false,
            },
            Err(_) => return false,
        };
        schemas.iter().any(|schema| {
            // The schema name comes from SQLite itself and cannot be bound as
            // a parameter, so it is quoted rather than interpolated bare.
            let sql = format!(
                "SELECT COUNT(*) FROM \"{}\".sqlite_master WHERE type='table' AND name=?1",
                schema.replace('"', "\"\"")
            );
            self.conn
                .query_row(&sql, [name], |r| r.get::<_, i64>(0))
                .unwrap_or(0)
                > 0
        })
    }

    /// Whether `table` has `column` in any attached schema -- `has_table`'s
    /// reasoning, one level down.
    fn has_column(&self, table: &str, column: &str) -> bool {
        let schemas: Vec<String> = match self.conn.prepare("PRAGMA database_list") {
            Ok(mut stmt) => match stmt.query_map([], |r| r.get::<_, String>(1)) {
                Ok(rows) => rows.filter_map(Result::ok).collect(),
                Err(_) => return false,
            },
            Err(_) => return false,
        };
        schemas.iter().any(|schema| {
            self.conn
                .query_row(
                    "SELECT COUNT(*) FROM pragma_table_info(?1, ?2) WHERE name = ?3",
                    [table, schema.as_str(), column],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or(0)
                > 0
        })
    }

    /// Recordings that could become a seed `[SPEC-PGM-420]`: identified,
    /// playable as radio, and matching `q` in their title or artist. One row
    /// per recording, however many passages carry it, named the way Browse
    /// names them. `q` shorter than two characters finds nothing rather than
    /// the whole library.
    pub fn seed_candidates(&self, q: &str, limit: usize) -> Result<Vec<SeedCandidate>, DbError> {
        let q = q.trim();
        if q.chars().count() < 2 {
            return Ok(Vec::new());
        }
        let like = format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let album = self.album_expr("m.file_id");
        let sql = format!(
            "SELECT mbid, title, artist, album, \
                    EXISTS (SELECT 1 FROM __LIB__.flavor fl \
                             WHERE fl.subject_kind = 'recording' AND fl.subject_id = mbid) FROM ( \
               SELECT m.mbid AS mbid, {TITLE_EXPR} AS title, {ARTIST_EXPR} AS artist, {album} AS album \
                 FROM ({NAMED}) m LEFT JOIN __LIB__.file_tags ft ON ft.file_id = m.file_id) \
             WHERE mbid IS NOT NULL AND title IS NOT NULL AND title <> '' \
               AND (title LIKE ?1 ESCAPE '\\' OR artist LIKE ?1 ESCAPE '\\') \
             GROUP BY mbid ORDER BY title COLLATE NOCASE, artist COLLATE NOCASE LIMIT {limit}"
        );
        let mut st = self.conn.prepare(&sql).map_err(DbError::query)?;
        let rows = st
            .query_map([like], |r| {
                Ok(SeedCandidate {
                    mbid: r.get(0)?,
                    title: r.get(1)?,
                    artist: r.get(2)?,
                    album: r.get(3)?,
                    has_flavor: r.get(4)?,
                })
            })
            .map_err(DbError::query)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(DbError::query)
    }

    pub fn browse_tracks(&self, f: &BrowseFilter) -> Result<Vec<BrowseTrack>, DbError> {
        // An album opened as itself is its members, by identity
        // `[SPEC-AID-040]`; by name, every album of that name, as before.
        let mut members = self.album_members(f)?;
        // And its album passages that have no radio passage `[SPEC-SIL-070]`,
        // each in the place of a track on its file. By identity only: an
        // album opened by name stays its radio passages, as before.
        let alone = match members.as_mut() {
            Some(ids) if !ids.is_empty() => self.album_only(ids)?,
            _ => HashSet::new(),
        };
        let opened = f.album.is_some() || members.is_some();
        let (scope, by_name) = match &members {
            Some(ids) if ids.is_empty() => return Ok(Vec::new()),
            Some(ids) => {
                // Named one by one, so the kind needs no saying: the radio
                // passages `album_members` found, and the album-only ones.
                let list = ids.keys().map(i64::to_string).collect::<Vec<_>>().join(",");
                (format!("{} WHERE p.passage_id IN ({list})", named_passages!()), String::new())
            }
            None => (NAMED.to_string(), f.album.clone().unwrap_or_default()),
        };
        // An album is a running order, not an index: opened as one, its tracks
        // belong in the order they were put on the record `[REQ-VIS-190]`.
        // Anywhere else alphabetical is what makes a long list findable.
        // Unnumbered tracks sort after the numbered ones rather than ahead of
        // them, which is where a bare NULL would put them.
        let order = if opened {
            // MusicBrainz first, the file's tag second `[REQ-VIS-190]`. Both are
            // track numbers; one is the release's own and the other is whatever
            // the person who ripped the disc typed, so when Vipunen has chosen a
            // release its numbering wins. Unnumbered tracks still sort last.
            "ORDER BY COALESCE(mb_disc, disc_no, 1), \
                      CASE WHEN COALESCE(mb_track, track_no) IS NULL THEN 1 ELSE 0 END, \
                      COALESCE(mb_track, track_no), \
                      title COLLATE NOCASE"
        } else {
            "ORDER BY title COLLATE NOCASE"
        };
        let album = self.album_expr("m.file_id");
        let track = release_place("position", self.has_file_releases());
        let disc = release_place("disc", self.has_file_releases());
        let sql = format!(
            "SELECT passage_id, title, artist, album, plays, \
                    COALESCE(mb_track, track_no), COALESCE(mb_disc, disc_no), mbid FROM ( \
               SELECT m.passage_id, m.mbid AS mbid, {TITLE_EXPR} AS title, {ARTIST_EXPR} AS artist, \
                      {album} AS album, {PLAYS_EXPR} AS plays, \
                      ft.track_no AS track_no, ft.disc_no AS disc_no, \
                      {track} AS mb_track, {disc} AS mb_disc \
                 FROM ({scope}) m LEFT JOIN __LIB__.file_tags ft ON ft.file_id = m.file_id) \
             WHERE title IS NOT NULL AND title <> '' \
               AND (?1 = '' OR title LIKE ?1) \
               AND (?2 = '' OR artist = ?2) \
               AND (?3 = '' OR album = ?3) \
             {order} LIMIT {limit}",
            limit = crate::BROWSE_LIMIT
        );
        let mut st = self.conn.prepare(&sql).map_err(DbError::query)?;
        let rows = st
            .query_map(
                rusqlite::params![f.like(), f.artist.clone().unwrap_or_default(), by_name],
                |r| {
                    Ok(BrowseTrack {
                        passage_id: r.get(0)?,
                        passage_uid: None,
                        title: r.get(1)?,
                        artist: r.get(2)?,
                        album: r.get(3)?,
                        plays: r.get(4)?,
                        track_no: r.get(5)?,
                        disc_no: r.get(6)?,
                        mbid: r.get(7)?,
                        album_passage: None,
                        album_passage_uid: None,
                        album_hold: None,
                        stand_in: None,
                        album_only: false,
                    })
                },
            )
            .map_err(DbError::query)?;
        let mut out = rows
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(DbError::query)?;
        // A set of releases plays part by part, each in its own order: the
        // discs of a set matched to two editions both number from 1, and
        // by number alone they would interleave `[SPEC-AID-025]`. Stable,
        // so each part keeps the order the query gave it.
        if let Some(place) = &members {
            out.sort_by_key(|t| place.get(&t.passage_id).copied().unwrap_or_default());
        }
        for t in out.iter_mut() {
            t.album_only = alone.contains(&t.passage_id);
        }
        if opened {
            self.as_recorded(&mut out)?;
        }
        // Every passage a row names, by uid, for the page `[IMPL-UID-072]`.
        let named = out.iter().flat_map(|t| [Some(t.passage_id), t.album_passage, t.stand_in.as_ref().map(|s| s.passage_id)]);
        let uids = self.uids_of(named.flatten().collect::<Vec<_>>())?;
        for t in out.iter_mut() {
            t.passage_uid = uids.get(&t.passage_id).copied();
            t.album_passage_uid = t.album_passage.and_then(|n| uids.get(&n).copied());
            if let Some(s) = t.stand_in.as_mut() {
                s.passage_uid = uids.get(&s.passage_id).copied();
            }
        }
        Ok(out)
    }

    /// Adds to an opened album's `members` each album passage on one of its
    /// files that no radio passage covers more than half of -- the pairing
    /// rule of `[SPEC-ALB-030]`, from the other side -- in the place of a
    /// member on that file, and returns which they are `[SPEC-SIL-070]`. A
    /// run of silent tracks is one such `[SPEC-SIL-020]`; until it was, they
    /// were left out of the album and of a whole-album play `[SPEC-ALB-900]`.
    /// A hidden intro joined to its track is a radio passage over two album
    /// passages, each of which still has its own radio passage, so none is
    /// added for it.
    fn album_only(&self, members: &mut HashMap<i64, usize>) -> Result<HashSet<i64>, DbError> {
        let list = members.keys().map(i64::to_string).collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT a.passage_id, MIN(m.passage_id) FROM __LIB__.passages m \
               JOIN __LIB__.passages a ON a.file_id = m.file_id AND a.kind = 'album' \
              WHERE m.passage_id IN ({list}) \
                AND NOT EXISTS (SELECT 1 FROM __LIB__.passages r \
                                 WHERE r.file_id = a.file_id AND r.kind = 'radio' \
                                   AND 2 * (MIN(a.end_ms, r.end_ms) - MAX(a.start_ms, r.start_ms)) \
                                       > a.end_ms - a.start_ms) \
              GROUP BY a.passage_id"
        );
        let mut st = self.conn.prepare(&sql).map_err(DbError::query)?;
        let found = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
            .map_err(DbError::query)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(DbError::query)?;
        let mut alone = HashSet::new();
        for (passage, beside) in found {
            let place = members.get(&beside).copied().unwrap_or_default();
            members.insert(passage, place);
            alone.insert(passage);
        }
        Ok(alone)
    }

    /// An opened album's tracks, each with the album passage a tick queues
    /// instead of its radio one `[SPEC-ALB-010]`, and what a whole-album play
    /// does with one that is held `[SPEC-ALB-050]`.
    ///
    /// The twin is the one album passage on the same file that the radio
    /// passage covers more than half of `[SPEC-ALB-030]`. Not an exact span:
    /// that pairs 2,335 of the desk library's 10,402 radio passages, since
    /// the migrated ones are trimmed inside their album cut. Not "names the
    /// same recording", `passage_profile`'s fallback: a hidden intro joined
    /// to its track `[SPEC-RIP-092]` names the track, and would queue it
    /// twice. The join covers two album passages, so it has none. Measured
    /// 2026-10-28: every one of the 10,402 has exactly one.
    ///
    /// Per row rather than in the listing's own query: an album is a dozen
    /// rows, and the 2,000-row listings never come here.
    fn as_recorded(&self, rows: &mut [BrowseTrack]) -> Result<(), DbError> {
        // A catalogue without the column holds nothing `[SPEC-HOLD-055]`.
        let hold = if self.has_column("passages", "director_hold") {
            "NULLIF(a.director_hold, '')"
        } else {
            "NULL"
        };
        let twin = format!(
            "SELECT a.passage_id, a.file_id, {hold}, \
                    (SELECT pr.mbid FROM __LIB__.passage_recordings pr WHERE pr.passage_id = a.passage_id \
                      ORDER BY pr.weight DESC, pr.mbid LIMIT 1) \
               FROM __LIB__.passages r JOIN __LIB__.passages a \
                 ON a.file_id = r.file_id AND a.kind = 'album' \
                AND 2 * (MIN(a.end_ms, r.end_ms) - MAX(a.start_ms, r.start_ms)) > a.end_ms - a.start_ms \
              WHERE r.passage_id = ?1 LIMIT 2"
        );
        // The same recording means its MBID, as the passage's heaviest
        // credit -- not the same title, and not a medley that includes it.
        // An album passage first, since the rest of the play is album
        // passages; then the lowest id, so it is the same one every time.
        let album = self.album_expr("m.file_id");
        let stand_in = format!(
            "SELECT m.passage_id, {album} FROM ( \
               SELECT o.passage_id, o.file_id, o.kind, pr.mbid AS mbid \
                 FROM __LIB__.passage_recordings pr JOIN __LIB__.passages o ON o.passage_id = pr.passage_id \
                WHERE pr.mbid = ?1 AND o.file_id <> ?2 AND NULLIF(o.director_hold, '') IS NULL \
                  AND pr.mbid = (SELECT p2.mbid FROM __LIB__.passage_recordings p2 \
                                  WHERE p2.passage_id = o.passage_id ORDER BY p2.weight DESC, p2.mbid LIMIT 1)) m \
               LEFT JOIN __LIB__.file_tags ft ON ft.file_id = m.file_id \
              ORDER BY m.kind = 'album' DESC, m.passage_id LIMIT 1"
        );
        let mut twin = self.conn.prepare(&twin).map_err(DbError::query)?;
        for row in rows.iter_mut() {
            let found = twin
                .query_map([row.passage_id], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                    ))
                })
                .map_err(DbError::query)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(DbError::query)?;
            let (passage, file, held, mbid) = match found.as_slice() {
                [one] => one.clone(),
                _ => continue, // none, or a join across two `[SPEC-ALB-040]`
            };
            row.album_passage = Some(passage);
            // Only a held one asks: the column exists whenever it is.
            if let (Some(_), Some(mbid)) = (&held, &mbid) {
                row.stand_in = self
                    .conn
                    .query_row(&stand_in, rusqlite::params![mbid, file], |r| {
                        Ok(StandIn { passage_id: r.get(0)?, passage_uid: None, album: r.get(1)? })
                    })
                    .ok();
            }
            row.album_hold = held;
        }
        Ok(())
    }

    /// Everything one passage is, for a person to look at `[REQ-VIS-270]` --
    /// the appliance-side sibling of Vipunen's own profile page, scoped to what
    /// is local, already computed, and needs no network: no decision history,
    /// no MusicBrainz release candidates, nothing this build would have to
    /// reach out for. A read, like `browse_tracks` beside it -- same file,
    /// same cost, no decoder, no allocation that scales with the library.
    pub fn passage_profile(&self, passage_id: i64) -> Result<Option<PassageProfile>, DbError> {
        let row = self.conn.query_row(
            "SELECT p.passage_id, f.path, f.format, f.duration_ms, f.audio_md5, \
                    p.kind, p.start_ms, p.end_ms, p.lead_in_ms, p.lead_out_ms, p.gain_db, \
                    p.fade_in_ms, p.fade_out_ms, p.fade_in_curve, p.fade_out_curve, p.boundary_src, \
                    ft.title, ft.artist, ft.album, p.passage_uid \
               FROM __LIB__.passages p JOIN __LIB__.files f ON f.file_id = p.file_id \
               LEFT JOIN __LIB__.file_tags ft ON ft.file_id = f.file_id \
              WHERE p.passage_id = ?1",
            [passage_id],
            |r| {
                Ok(PassageProfile {
                    passage_id: r.get(0)?,
                    passage_uid: r.get::<_, Option<String>>(19)?.as_deref().and_then(PassageUid::parse),
                    path: r.get(1)?,
                    format: r.get(2)?,
                    duration_ms: r.get::<_, Option<i64>>(3)?.unwrap_or(0).max(0) as u64,
                    audio_md5: r.get(4)?,
                    kind: r.get(5)?,
                    start_ms: r.get(6)?,
                    end_ms: r.get(7)?,
                    lead_in_ms: r.get(8)?,
                    lead_out_ms: r.get(9)?,
                    gain_db: r.get(10)?,
                    fade_in_ms: r.get(11)?,
                    fade_out_ms: r.get(12)?,
                    fade_in_curve: r.get(13)?,
                    fade_out_curve: r.get(14)?,
                    boundary_src: r.get(15)?,
                    tag_title: r.get(16)?,
                    tag_artist: r.get(17)?,
                    tag_album: r.get(18)?,
                    recordings: Vec::new(),
                    sibling: None,
                })
            },
        );
        let mut profile = match row {
            Ok(p) => p,
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(None),
            Err(e) => return Err(DbError::query(e)),
        };

        // Every recording this passage names -- a medley legally has more
        // than one `[SPEC-SC-*]` -- each with its own credited artist(s),
        // heaviest first.
        let mut stmt = self.conn.prepare(
            "SELECT pr.mbid, pr.weight, pr.source, r.title \
               FROM __LIB__.passage_recordings pr LEFT JOIN __LIB__.recordings r ON r.mbid = pr.mbid \
              WHERE pr.passage_id = ?1 ORDER BY pr.weight DESC, pr.mbid",
        ).map_err(DbError::query)?;
        let mut recordings = stmt
            .query_map([passage_id], |r| {
                Ok(ProfileRecording {
                    mbid: r.get(0)?,
                    weight: r.get(1)?,
                    source: r.get(2)?,
                    title: r.get(3)?,
                    artists: Vec::new(),
                })
            })
            .map_err(DbError::query)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(DbError::query)?;
        for rec in &mut recordings {
            let mut astmt = self.conn.prepare(
                "SELECT a.name, ra.weight FROM __LIB__.recording_artists ra \
                   JOIN __LIB__.artists a ON a.mbid = ra.artist_mbid \
                  WHERE ra.mbid = ?1 ORDER BY ra.weight DESC, a.name",
            ).map_err(DbError::query)?;
            rec.artists = astmt
                .query_map([&rec.mbid], |r| {
                    Ok(ProfileArtist { name: r.get(0)?, weight: r.get(1)? })
                })
                .map_err(DbError::query)?
                .collect::<rusqlite::Result<Vec<_>>>()
                .map_err(DbError::query)?;
        }
        profile.recordings = recordings;

        // The other kind of this same recording-in-file span, if there is
        // one `[GDE-BMK-030]` -- exact span match first, true for every
        // passage `tools/ingest_folder.py`/`tools/segment_dao.py --commit`/
        // `tools/backfill_album_cuts.py` ever wrote, all of which give both
        // kinds the identical `start_ms`/`end_ms` `[SPEC-SA-110]`. Falling
        // back to "some other passage on this file naming the same heaviest
        // recording" covers the migrated `inherited:mulib` data instead,
        // whose own radio/album pair legitimately differ in `start_ms` by
        // design -- its radio cut is independently trimmed at the row level.
        let file_id: i64 = self.conn.query_row(
            "SELECT file_id FROM __LIB__.passages WHERE passage_id = ?1", [passage_id], |r| r.get(0))
            .map_err(DbError::query)?;
        let mut sibling: Option<(i64, String)> = self.conn.query_row(
            "SELECT passage_id, kind FROM __LIB__.passages \
              WHERE file_id = ?1 AND kind != ?2 AND start_ms = ?3 AND end_ms = ?4",
            rusqlite::params![file_id, profile.kind, profile.start_ms, profile.end_ms],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).ok();
        if sibling.is_none() {
            if let Some(top) = profile.recordings.first() {
                sibling = self.conn.query_row(
                    "SELECT p2.passage_id, p2.kind FROM __LIB__.passages p2 \
                       JOIN __LIB__.passage_recordings pr2 ON pr2.passage_id = p2.passage_id \
                      WHERE p2.file_id = ?1 AND p2.kind != ?2 AND pr2.mbid = ?3 \
                      LIMIT 1",
                    rusqlite::params![file_id, profile.kind, top.mbid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                ).ok();
            }
        }
        let sibling_uid = match &sibling {
            Some((n, _)) => self.uids_of([*n])?.remove(n),
            None => None,
        };
        profile.sibling = sibling.map(|(passage_id, kind)| ProfileSibling { passage_id, passage_uid: sibling_uid, kind });

        Ok(Some(profile))
    }

    /// A page of what has actually sounded, newest first `[REQ-VIS-250]`.
    ///
    /// Plays and skips, unioned into one timeline: both started sounding, and
    /// what tells them apart -- did it reach the threshold -- is exactly the
    /// question this page answers per row. A dequeue never sounded and has no
    /// place in a *play* history.
    pub fn play_history(&self, limit: i64, offset: i64) -> Result<Vec<HistoryEntry>, DbError> {
        // `subject_kind`/`subject_id` resolve to a recording when the row has
        // an mbid (survives a rescan `[SPEC-DF-035]`, same reason the naming
        // columns are mbid-first), else to the passage -- often exactly the
        // unidentified case someone most wants to flag. A passage is named by
        // its uid, as its flag is keyed `[IMPL-UID-060]`; one this catalogue no
        // longer holds still names nothing here, as the number once did.
        let hist_album = self.hist_album_expr();
        let sql = format!(
            "SELECT at, kind, heard_ms, span_ms, \
                    {HIST_TITLE_EXPR} AS title, {HIST_ARTIST_EXPR} AS artist, \
                    {hist_album} AS album, \
                    CASE WHEN u.mbid IS NOT NULL THEN 'recording' \
                         WHEN u.passage_uid IS NOT NULL THEN 'passage' END AS subject_kind, \
                    COALESCE(u.mbid, u.passage_uid) AS subject_id, \
                    EXISTS (SELECT 1 FROM listener_flags f \
                             WHERE f.subject_kind = CASE WHEN u.mbid IS NOT NULL THEN 'recording' \
                                                          ELSE 'passage' END \
                               AND f.subject_id = COALESCE(u.mbid, u.passage_uid)) AS flagged, \
                    u.mbid, {HIST_ARTIST_MBID_EXPR} AS artist_mbid, u.row_id \
               FROM (SELECT played_at AS at, 'play' AS kind, 1 AS rank, play_id AS row_id, \
                            mbid, passage_uid, heard_ms, span_ms \
                       FROM listener_play_history \
                     UNION ALL \
                     SELECT rejected_at AS at, 'skip' AS kind, 0 AS rank, rejection_id AS row_id, \
                            mbid, passage_uid, heard_ms, span_ms \
                       FROM listener_rejections WHERE kind = 'skip') u \
              ORDER BY {HIST_ORDER} LIMIT ?1 OFFSET ?2"
        );
        let mut st = self.conn.prepare(&sql).map_err(DbError::query)?;
        let rows = st
            .query_map(rusqlite::params![limit, offset], |r| {
                let heard_ms: Option<i64> = r.get(2)?;
                let span_ms: Option<i64> = r.get(3)?;
                let played_pct = match (heard_ms, span_ms) {
                    (Some(h), Some(s)) if s > 0 => {
                        Some((h as f64 / s as f64 * 100.0).clamp(0.0, 100.0))
                    }
                    _ => None,
                };
                let subject_kind: Option<String> = r.get(7)?;
                Ok(HistoryEntry {
                    at: r.get(0)?,
                    kind: r.get(1)?,
                    title: r.get(4)?,
                    artist: r.get(5)?,
                    album: r.get(6)?,
                    played_pct,
                    flag_kind: match subject_kind.as_deref() {
                        Some("recording") => Some("recording"),
                        Some("passage") => Some("passage"),
                        _ => None,
                    },
                    flag_id: r.get(8)?,
                    flagged: r.get(9)?,
                    mbid: r.get(10)?,
                    artist_mbid: r.get(11)?,
                    row_id: r.get(12)?,
                })
            })
            .map_err(DbError::query)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(DbError::query)
    }

    /// History rows older than `after`, newest first, for the Rewind pointer
    /// to walk `[SPEC-REW-020]`. `None` starts at the newest row.
    ///
    /// The same rows, in the same order, as [`play_history`](Self::play_history)
    /// -- the pointer is shown on that panel, and a second idea of the order
    /// would put the marker on a row Rewind does not play. Only what choosing
    /// needs is read: which row, and which passage.
    pub fn rewind_rows(&self, after: Option<&HistKey>, limit: i64) -> Result<Vec<HistRow>, DbError> {
        // **Each table on its own, merged here, never one sorted union.**
        // The union sorted every row of both to hand back 64: measured on
        // lempi02w 2026-12-02, 44,083 rows, **311 ms** a call, on the
        // playback thread, at every change of queue. Apart, the plays walk
        // `listener_play_time` and stop at the limit -- **4.2 ms**, the same
        // rows -- and the skips are a few hundred. Each is strictly after the
        // key in `HIST_ORDER`, its own rank standing in for the union's.
        let (at, rank, id) = after.map_or((i64::MAX, -1, i64::MAX), |k| (k.at, k.kind.rank(), k.row_id));
        let read = |sql: &str, kind: HistKind| -> Result<Vec<HistRow>, DbError> {
            let mut st = self.conn.prepare(sql).map_err(DbError::query)?;
            let rows = st
                .query_map(rusqlite::params![at, rank, id, kind.rank(), limit], |r| {
                    Ok(HistRow {
                        key: HistKey { at: r.get(0)?, kind, row_id: r.get(1)? },
                        passage_uid: r.get::<_, Option<String>>(2)?.as_deref().and_then(PassageUid::parse),
                    })
                })
                .map_err(DbError::query)?;
            rows.collect::<rusqlite::Result<Vec<_>>>().map_err(DbError::query)
        };
        let mut rows = read(
            "SELECT played_at, play_id, passage_uid FROM listener_play_history \
              WHERE played_at < ?1 OR (played_at = ?1 AND (?4 > ?2 OR (?4 = ?2 AND play_id < ?3))) \
              ORDER BY played_at DESC, play_id DESC LIMIT ?5",
            HistKind::Play,
        )?;
        rows.extend(read(
            "SELECT rejected_at, rejection_id, passage_uid FROM listener_rejections \
              WHERE kind = 'skip' \
                AND (rejected_at < ?1 OR (rejected_at = ?1 AND (?4 > ?2 OR (?4 = ?2 AND rejection_id < ?3)))) \
              ORDER BY rejected_at DESC, rejection_id DESC LIMIT ?5",
            HistKind::Skip,
        )?);
        // `HIST_ORDER`: newest first, a skip before a play in one second,
        // the higher id first within a table.
        rows.sort_by(|a, b| {
            b.key.at.cmp(&a.key.at)
                .then(a.key.kind.rank().cmp(&b.key.kind.rank()))
                .then(b.key.row_id.cmp(&a.key.row_id))
        });
        rows.truncate(usize::try_from(limit).unwrap_or(0));
        Ok(rows)
    }

    /// How many rows [`play_history`](Self::play_history) has to page through,
    /// so the page can say "page 3 of 41" rather than guessing when to stop
    /// offering "next".
    pub fn play_history_count(&self) -> Result<i64, DbError> {
        self.conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM listener_play_history) + \
                        (SELECT COUNT(*) FROM listener_rejections WHERE kind = 'skip')",
                [],
                |r| r.get(0),
            )
            .map_err(DbError::query)
    }
}



#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use crate::db::test_support::*;
    use crate::db::PlayerStore; // the one cross-cutting round-trip test below
    use super::super::ART_TABLE;
    #[cfg(feature = "vipunen-support")]
    use super::super::ensure_boundary_review_table;

    /// Confirmed ids never reach a person: 6,591 of them here, and there is
    /// nothing to decide about a passage the audio agrees with. What does
    /// reach the page arrives with the candidates that dispute it.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn settled_ids_stay_out_of_the_queue() {
        let c = reviewable();
        c.execute_batch(
            "INSERT INTO passages VALUES (3,1,'radio',0,1000,NULL,NULL,NULL,'src',20,20,'exponential','exponential');
             INSERT INTO passage_recordings VALUES (3,'aaaaaaaa-0000-0000-0000-000000000005',1.0,'s');
             INSERT INTO id_checks VALUES (3,'aaaaaaaa-0000-0000-0000-000000000005','confirmed',0.99,NULL,'t');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let q = lib.review_queue(50).unwrap();
        assert_eq!(q.len(), 1, "a confirmed id is not a question");
        assert_eq!(q[0].passage_id, 2);
        assert_eq!(q[0].suggested.len(), 1);
        assert_eq!(q[0].suggested[0].mbid, "aaaaaaaa-0000-0000-0000-000000000002");
        assert_eq!(q[0].suggested[0].title.as_deref(), Some("Right Song"));
    }

    /// The case `review_queue` cannot reach at all: a passage nobody has ever
    /// fingerprinted, opened by a direct link rather than found in the queue
    /// `[SPEC-SUI-199]`. `review_item_for` must still build a real card for
    /// it -- the search box does not need a fingerprint opinion to work.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn on_demand_reaches_a_passage_the_queue_never_flagged() {
        let c = reviewable();
        c.execute_batch(
            "INSERT INTO passages VALUES (9,1,'radio',0,1000,NULL,NULL,NULL,'src',20,20,'exponential','exponential');
             INSERT INTO recordings VALUES ('aaaaaaaa-0000-0000-0000-00000000000a','On Demand',NULL,'s');
             INSERT INTO passage_recordings VALUES (9,'aaaaaaaa-0000-0000-0000-00000000000a',1.0,'s');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };

        // Absent entirely from the queue -- no `id_checks` row exists for it.
        let q = lib.review_queue(50).unwrap();
        assert!(q.iter().all(|i| i.passage_id != 9), "not a queue finding");

        let item = lib.review_item_for(9).expect("a card for a named passage");
        assert_eq!(item.passage_id, 9);
        assert_eq!(item.stored_mbid, "aaaaaaaa-0000-0000-0000-00000000000a",
                   "the live recording link, not a stale id_checks snapshot");
        assert_eq!(item.checked_at, "never", "distinct from a real, dated check");
        assert_eq!(item.severity, "on-demand");
        assert!(item.suggested.is_empty(), "AcoustID has no opinion to offer here");

        assert!(lib.review_item_for(999_999).is_none(), "no such passage, no card");
    }

    /// Most contradictions on this library are the same song under a different
    /// recording id -- another pressing, a remaster, a 5.1 mix. That is a much
    /// smaller problem than a passage playing under the wrong name, and the
    /// queue leads with the ones where the names disagree too.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn a_different_pressing_is_told_apart_from_a_wrong_song() {
        assert!(same_title("Why Worry", "Why Worry (5.1 mix)"));
        assert!(same_title("Rock 'n' Roll Suicide", "Rock ’n’ Roll Suicide"));
        assert!(same_title("There Must Be an Angel (Playing With My Heart)",
                           "There Must Be an Angel (long version)"));
        assert!(same_title("The Chain", "Chain"), "a leading article is not a song");
        assert!(!same_title("Take My Breath Away", "S.M.D.U."));
        assert!(!same_title("", "Anything"), "an empty title matches nothing");

        let c = reviewable();
        // A second passage whose audio is a different song entirely. It is the
        // weaker match of the two, so if it still comes first the ordering is
        // by kind and not merely by score.
        c.execute_batch(
            "INSERT INTO passages VALUES (4,1,'radio',0,1000,NULL,NULL,NULL,'src',20,20,'exponential','exponential');
             INSERT INTO passage_recordings VALUES (4,'aaaaaaaa-0000-0000-0000-000000000003',1.0,'s');
             INSERT INTO recordings VALUES ('aaaaaaaa-0000-0000-0000-000000000003','Wrong Song',NULL,'s');
             INSERT INTO id_checks VALUES (4,'aaaaaaaa-0000-0000-0000-000000000003','contradicted',0.91,
                 '[{\"mbid\":\"rec-q\",\"title\":\"Wrong Song (remaster)\",\"score\":0.91}]','t');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let q = lib.review_queue(50).unwrap();
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].passage_id, 2, "the worse grade leads, despite a lower score");
        assert_eq!(q[0].severity, "wrong-song");
        assert_eq!(q[1].severity, "different-id",
                   "a remaster of the same title is not a wrong song");
        assert!(q[0].rank < q[1].rank);
    }

    /// Severity is what makes the queue usable: 41 cases against 526 on this
    /// library, and one bit cannot tell them apart. Absent evidence must never
    /// count as agreement -- a suggestion with no artist cannot confirm one.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn a_disagreement_is_graded_by_how_much_disagrees() {
        let s = |t: Option<&str>, a: Option<&str>| Suggestion {
            mbid: "x".into(),
            title: t.map(str::to_string),
            artist: a.map(str::to_string),
            score: 0.9,
        };
        let real = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
        let g = |t, a, sug: &[Suggestion]| grade(real, t, a, sug).0;

        assert_eq!(g(Some("Why Worry"), Some("Dire Straits"),
                     &[s(Some("Why Worry (5.1 mix)"), Some("Dire Straits"))]),
                   "different-id");
        assert_eq!(g(Some("Alice the Camel"), Some("Baby Reflections"),
                     &[s(Some("Alice the Camel"), Some("Kimmy / Steve"))]),
                   "wrong-artist");
        assert_eq!(g(Some("Take My Breath Away"), Some("Berlin"),
                     &[s(Some("S.M.D.U."), Some("Berlin"))]),
                   "wrong-title");
        assert_eq!(g(Some("Take My Breath Away"), Some("Berlin"),
                     &[s(Some("S.M.D.U."), Some("Brock Landars"))]),
                   "wrong-song");
        assert_eq!(g(Some("Anything"), Some("Anyone"), &[]), "unverified",
                   "no match at all is not evidence of a wrong song");
        // Two silences are not a disagreement. When no candidate states an
        // artist there is nothing to dispute, so the title decides alone --
        // grading this `wrong-artist` would invent a case for someone to
        // adjudicate out of missing data.
        assert_eq!(g(Some("Why Worry"), Some("Dire Straits"),
                     &[s(Some("Why Worry"), None)]),
                   "different-id");
        assert_eq!(g(Some("Why Worry"), None,
                     &[s(Some("Why Worry"), Some("Dire Straits"))]),
                   "different-id", "a passage with no artist has none to be wrong");
        // But a candidate that names a DIFFERENT artist is a real finding, and
        // must not be softened by a second candidate that names none.
        assert_eq!(g(Some("Why Worry"), Some("Dire Straits"),
                     &[s(Some("Why Worry"), Some("Someone Else")), s(Some("Why Worry"), None)]),
                   "wrong-artist");
        // And the grades stay in step with the table the page reads. `grade`
        // itself only ever returns 0..=5 -- `on-demand` at rank 6 is assigned
        // directly by `review_item_for`, never by this function, for a
        // passage the fingerprint queue never flagged at all `[SPEC-SUI-199]`.
        for (name, rank, _) in SEVERITIES {
            assert!(rank < 6 || name == "on-demand", "{name} has no place in the order");
        }
    }

    /// Art is looked up through the **release**, so a folder holding two albums
    /// gives each its own cover -- which is the case `folder.jpg` cannot serve,
    /// and the one the DAO rips in this library actually present.
    #[test]
    fn stored_art_is_found_through_the_chosen_release() {
        let c = reviewable();
        let big = vec![0xFFu8; 512];          // large enough to be a picture
        c.execute_batch(ART_TABLE).unwrap();
        c.execute(
            "INSERT INTO releases (mbid,title,source) VALUES ('rel-1','A Record','mb')", [])
            .unwrap();
        c.execute(
            "INSERT INTO release_recordings (release_mbid,mbid,source,chosen) \
             VALUES ('rel-1','aaaaaaaa-0000-0000-0000-000000000001','mb',1)", [])
            .unwrap();
        // A PNG magic number in front, so the sniffer has something to find.
        let mut png = vec![0x89u8, b'P', b'N', b'G'];
        png.extend(std::iter::repeat_n(0u8, 600));
        c.execute("INSERT INTO cover_art VALUES ('rel-1',?1,?2,'test','t')",
                  rusqlite::params![big.clone(), png])
            .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let front = lib.stored_art(2, false).expect("front cover");
        assert_eq!(front.media_type, "image/jpeg");
        assert_eq!(front.data.len(), 512);
        assert!(lib.stored_art(2, true).is_some(), "the back is stored too");
        assert!(lib.stored_art(999, false).is_none(), "unknown passage, no art");
    }

    /// Vipunen's chosen release and a hand-curated pick (MuLibPlay's) often name
    /// different pressings of the same recording. When the chosen release has
    /// no art, a non-chosen release of the same recording is still offered --
    /// matching the fallback `covers.rs` already takes for the MPD-facing
    /// cover file -- rather than showing nothing over a technicality.
    #[test]
    fn stored_art_falls_back_to_a_non_chosen_release() {
        let c = reviewable();
        let big = vec![0xFFu8; 512];
        c.execute_batch(ART_TABLE).unwrap();
        c.execute(
            "INSERT INTO releases (mbid,title,source) VALUES \
             ('rel-chosen','Vipunen''s Pick','mb'), ('rel-other','MuLibPlay''s Pick','mb')", [])
            .unwrap();
        c.execute(
            "INSERT INTO release_recordings (release_mbid,mbid,source,chosen) VALUES \
             ('rel-chosen','aaaaaaaa-0000-0000-0000-000000000001','mb',1), \
             ('rel-other','aaaaaaaa-0000-0000-0000-000000000001','mb',0)", [])
            .unwrap();
        // Only the non-chosen release carries art.
        c.execute("INSERT INTO cover_art VALUES ('rel-other',?1,NULL,'test','t')",
                  rusqlite::params![big.clone()])
            .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let front = lib.stored_art(2, false).expect("found through the other release");
        assert_eq!(front.data.len(), 512);
    }

    /// A blob too small to be a picture is not a picture. MuLibPlay applied the
    /// same floor: a truncated download would otherwise render as a broken
    /// image, which reads as a fault in the player rather than a gap in data.
    #[test]
    fn a_blob_too_small_to_be_a_picture_is_not_offered() {
        let c = reviewable();
        c.execute_batch(ART_TABLE).unwrap();
        c.execute(
            "INSERT INTO releases (mbid,title,source) VALUES ('rel-1','A Record','mb')", [])
            .unwrap();
        c.execute(
            "INSERT INTO release_recordings (release_mbid,mbid,source,chosen) \
             VALUES ('rel-1','aaaaaaaa-0000-0000-0000-000000000001','mb',1)", [])
            .unwrap();
        c.execute("INSERT INTO cover_art VALUES ('rel-1',?1,NULL,'test','t')",
                  rusqlite::params![vec![0u8; crate::tags::MIN_ART_BYTES - 1]])
            .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        assert!(lib.stored_art(2, false).is_none());
    }

    /// `[SPEC-COV-040]`: a passage no release's cover reaches shows its file's
    /// own, by the file's signature; a release's cover, where there is one,
    /// comes first.
    #[test]
    fn stored_art_falls_back_to_the_files_own_cover() {
        let c = reviewable();
        c.execute_batch(ART_TABLE).unwrap();
        c.execute_batch(
            "CREATE TABLE file_art (audio_md5 TEXT PRIMARY KEY, front BLOB, back BLOB, \
             source TEXT NOT NULL, fetched_at TEXT NOT NULL)",
        )
        .unwrap();
        let md5: String = c
            .query_row("SELECT f.audio_md5 FROM files f JOIN passages p ON p.file_id = f.file_id \
                        WHERE p.passage_id = 2", [], |r| r.get(0))
            .unwrap();
        c.execute("INSERT INTO file_art VALUES (?1,?2,NULL,'found:embedded','t')",
                  rusqlite::params![md5, vec![0xEEu8; 700]])
            .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let front = lib.stored_art(2, false).expect("the file's own cover");
        assert_eq!(front.data, vec![0xEEu8; 700]);
        assert!(lib.stored_art(2, true).is_none(), "it has no back");

        let c = lib.conn.conn;
        c.execute("INSERT INTO releases (mbid,title,source) VALUES ('rel-1','A Record','mb')", []).unwrap();
        c.execute(
            "INSERT INTO release_recordings (release_mbid,mbid,source,chosen) \
             VALUES ('rel-1','aaaaaaaa-0000-0000-0000-000000000001','mb',1)", [])
            .unwrap();
        c.execute("INSERT INTO cover_art VALUES ('rel-1',?1,NULL,'test','t')",
                  rusqlite::params![vec![0xFFu8; 512]])
            .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        assert_eq!(lib.stored_art(2, false).unwrap().data.len(), 512, "the release's cover comes first");
    }

    /// A library with no `cover_art` table at all -- one Vipunen has never
    /// fetched for -- must answer "no art", not fail the request.
    #[test]
    fn a_library_without_the_art_table_simply_has_no_art() {
        let lib = Library { conn: QualifyingConn::wrap_unsplit(fixture()) };
        assert!(lib.stored_art(2, false).is_none());
        assert!(lib.stored_art(2, true).is_none());
    }

    /// `[SPEC-AGN-062]`: a file is decoded gapless only where `files.gapless`
    /// says so. A library without the column -- every speaker's until a
    /// bundle carries it -- still plays, every file as before; and the column
    /// added while the library is open is seen, as a bundle import adds it.
    #[test]
    fn a_file_is_gapless_only_where_the_catalogue_says_so() {
        let lib = Library { conn: QualifyingConn::wrap_unsplit(fixture()) };
        assert!(!lib.passage(1).unwrap().gapless, "no column: decoded as always");
        crate::db::ensure_gapless_column(&lib.conn);
        assert!(!lib.passage(1).unwrap().gapless, "NULL: decoded as always");
        lib.conn.execute("UPDATE files SET gapless = 1 WHERE file_id = 1", []).unwrap();
        assert!(lib.passage(1).unwrap().gapless && lib.passage(2).unwrap().gapless,
                "set: both its passages decode trimmed");
    }

    /// A passage with no real id is not a *questionable* identification, it is
    /// an absent one. The migration left 44 of them carrying `local:track:N`,
    /// two of which share a number, so they do not even identify a track.
    /// Everything downstream keys on this string.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn a_passage_with_no_mbid_leads_the_queue() {
        assert!(is_mbid("68684e6b-37d2-487e-8ee2-d21e28fa1589"));
        assert!(!is_mbid("local:track:827"));
        assert!(!is_mbid(""));
        assert!(!is_mbid("68684e6b37d2487e8ee2d21e28fa1589"), "no dashes is not an MBID");
        assert!(!is_mbid("68684e6b-37d2-487e-8ee2-d21e28fa158g"), "g is not hex");
        assert!(!is_mbid("68684e6b-37d2-487e-8ee2-d21e28fa1589x"), "too long");

        // Graded before the audio is consulted at all: a placeholder is broken
        // whether or not AcoustID recognises the sound, and cannot be "the
        // same recording under another MBID" when it has no id to differ from.
        let c = reviewable();
        c.execute_batch(
            "INSERT INTO passages VALUES (6,1,'radio',0,1000,NULL,NULL,NULL,'src',20,20,'exponential','exponential');
             INSERT INTO recordings VALUES ('local:track:827','Some Track',NULL,'s');
             INSERT INTO passage_recordings VALUES (6,'local:track:827',1.0,'s');
             INSERT INTO id_checks VALUES (6,'local:track:827','unmatched',NULL,NULL,'t');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let q = lib.review_queue(50).unwrap();
        assert_eq!(q[0].passage_id, 6, "a missing id outranks every wrong one");
        assert_eq!(q[0].severity, "no-mbid");
        assert_eq!(q[0].rank, 0);
    }

    /// The deep link reaches a passage of any kind; the queue stays radio.
    ///
    /// Vipunen offers "review in Lempi" from every passage profile, so an album
    /// cut reached that way must render. It used to 404: `review_item_for`
    /// selected from `NAMED`, which scopes to `kind = 'radio'`, and on the
    /// live library that swallowed 22 of the 42 passages reachable from a
    /// flagged recording.
    ///
    /// Both halves are asserted together on purpose. Widening the queue to
    /// match would be the wrong fix -- it would bury the contradicted radio
    /// passages under every album cut in the library -- so the test that
    /// unblocks the deep link also pins the queue's scope against it.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn an_album_passage_is_reviewable_by_deep_link_but_not_queued() {
        let c = reviewable();
        c.execute_batch(
            "INSERT INTO passages VALUES (21,1,'album',0,1000,NULL,NULL,NULL,'ingest:whole-file',20,20,'exponential','exponential');
             INSERT INTO recordings VALUES ('mbid:album:1','Gangs in the Street',NULL,'s');
             INSERT INTO passage_recordings VALUES (21,'mbid:album:1',1.0,'s');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };

        let item = lib
            .review_item_for(21)
            .expect("an album passage reached by deep link must render, not 404");
        assert_eq!(item.passage_id, 21);
        assert_eq!(
            item.severity, "on-demand",
            "never fingerprinted is its own grade, not a fabricated verdict"
        );

        let queued: Vec<i64> = lib.review_queue(50).unwrap().iter().map(|i| i.passage_id).collect();
        assert!(
            !queued.contains(&21),
            "the queue is a radio-only curation scope and must not widen with it"
        );
    }

    /// Music that has no MusicBrainz entry is not a fault to be reviewed.
    /// Self-published audio ingested from a folder carries a local id on
    /// purpose; asking a person about it would put an unanswerable question at
    /// the top of the queue for ever. The migration's placeholders stay,
    /// because those really are broken identifications -- the difference is
    /// the source, not the shape of the id.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn a_deliberately_local_id_is_not_a_review_finding() {
        let c = reviewable();
        c.execute_batch(
            "INSERT INTO passages VALUES (7,1,'radio',0,1000,NULL,NULL,NULL,'ingest:whole-file',20,20,'exponential','exponential');
             INSERT INTO recordings VALUES ('local:audio:abc','My Own Song',NULL,'local:ingest');
             INSERT INTO passage_recordings VALUES (7,'local:audio:abc',1.0,'local:ingest');
             INSERT INTO id_checks VALUES (7,'local:audio:abc','unmatched',NULL,NULL,'t');
             -- and a migration placeholder, which must still be asked about
             INSERT INTO passages VALUES (8,1,'radio',0,1000,NULL,NULL,NULL,'src',20,20,'exponential','exponential');
             INSERT INTO recordings VALUES ('local:track:827','Something',NULL,'s');
             INSERT INTO passage_recordings VALUES (8,'local:track:827',1.0,'inherited:mulib');
             INSERT INTO id_checks VALUES (8,'local:track:827','unmatched',NULL,NULL,'t');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let q = lib.review_queue(50).unwrap();
        let ids: Vec<i64> = q.iter().map(|i| i.passage_id).collect();
        assert!(!ids.contains(&7),
                "self-published + unmatched: nothing can name it, so do not ask");
        assert!(ids.contains(&8), "a migration placeholder must still be queued");

        // But a locally-ingested recording AcoustID *can* name is the most
        // useful row there is: a placeholder with the real recording beside it.
        lib.conn.execute_batch(
            "INSERT INTO passages VALUES (9,1,'radio',0,1000,NULL,NULL,NULL,'ingest:whole-file',20,20,'exponential','exponential');
             INSERT INTO recordings VALUES ('local:audio:def','Some Album Track',NULL,'local:ingest');
             INSERT INTO passage_recordings VALUES (9,'local:audio:def',1.0,'local:ingest');
             INSERT INTO id_checks VALUES (9,'local:audio:def','contradicted',0.98,
                 '[{\"mbid\":\"aaaaaaaa-0000-0000-0000-00000000000c\",\"title\":\"Some Album Track\",\"score\":0.98}]','t');")
            .unwrap();
        let q2 = lib.review_queue(50).unwrap();
        let ids2: Vec<i64> = q2.iter().map(|i| i.passage_id).collect();
        assert!(ids2.contains(&9),
                "a local id AcoustID can name must be offered for review");
        assert_eq!(
            q.iter().find(|i| i.passage_id == 8).unwrap().severity,
            "no-mbid"
        );
    }

    /// `unmatched` reaches the page so it can be asked for deliberately, but
    /// it is graded lowest and the page leaves it off by default. It is 864
    /// passages here, and defaulting it on would bury the 41 that matter.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn unmatched_is_reachable_but_graded_lowest() {
        let c = reviewable();
        c.execute_batch(
            "INSERT INTO passages VALUES (5,1,'radio',0,1000,NULL,NULL,NULL,'src',20,20,'exponential','exponential');
             INSERT INTO passage_recordings VALUES (5,'aaaaaaaa-0000-0000-0000-000000000006',1.0,'s');
             INSERT INTO id_checks VALUES (5,'aaaaaaaa-0000-0000-0000-000000000006','unmatched',NULL,NULL,'t');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let q = lib.review_queue(50).unwrap();
        let u = q.iter().find(|i| i.passage_id == 5).expect("unmatched must be reachable");
        assert_eq!(u.severity, "unverified");
        assert_eq!(u.rank, 5, "and it must sort behind every real finding");
        assert_eq!(q[0].passage_id, 2, "a real contradiction still leads");
    }

    /// A library nothing has ever edited has no `boundary_reviews` table at
    /// all -- the same "missing table means never looked, not nothing found"
    /// distinction `review_queue` already has to make.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn a_passage_never_edited_has_no_boundary_review() {
        let lib = Library { conn: QualifyingConn::wrap_unsplit(fixture()) };
        assert!(lib.boundary_review(2).is_none());
    }

    /// The editor's detection searches only as far as a neighbour of the
    /// same kind `[SPEC-SUI-231]`: the other kind's span over the same audio
    /// is not a neighbour, and a passage alone in its file has none.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn a_passage_knows_its_kind_and_its_same_kind_neighbours() {
        let c = fixture();
        c.execute_batch(
            "INSERT INTO files VALUES (2,'md5b','/m/dao.flac',1,1.0,'flac',900000,'t','t');
             INSERT INTO passages (passage_id,file_id,kind,start_ms,end_ms,boundary_src) VALUES
                 (10,2,'album',0,200000,'segment'),
                 (11,2,'album',201500,400000,'segment'),
                 (12,2,'album',402000,600000,'segment'),
                 (13,2,'radio',201600,399000,'segment');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let mid = lib.passage_context(11).unwrap();
        assert_eq!(mid.kind, "album");
        assert_eq!(mid.boundary_src, "segment");
        assert_eq!((mid.prev_end_ms, mid.next_start_ms), (Some(200000), Some(402000)));
        let radio = lib.passage_context(13).unwrap();
        assert_eq!((radio.prev_end_ms, radio.next_start_ms), (None, None),
                   "the album cuts over the same audio are not the radio cut's neighbours");
        let alone = lib.passage_context(2).unwrap();
        assert_eq!((alone.kind.as_str(), alone.prev_end_ms, alone.next_start_ms), ("radio", None, None));
        assert!(lib.passage_context(999).is_none());
    }

    /// A library the pass has never touched has no `id_checks` table at all,
    /// and a query naming a missing table FAILS rather than returning nothing.
    /// That mistake blanked the browse page twice; nothing to review has to be
    /// distinguishable from a broken page.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn a_library_without_findings_reviews_empty_rather_than_failing() {
        let lib = Library { conn: QualifyingConn::wrap_unsplit(fixture()) };
        assert!(lib.review_queue(50).unwrap().is_empty());
        let p = lib.review_progress().unwrap();
        assert!(!p.ran, "the page must be able to say the pass never ran");
        assert_eq!(p.contradicted, 0);
    }

    /// Review O-04: a count that cannot be taken is an error, not a zero. An
    /// `id_checks` without its `verdict` column -- a table the pass made, that a
    /// count over it cannot read -- used to report "0 contradicted", which reads
    /// exactly like a clean library.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn a_count_that_fails_is_an_error_not_a_zero() {
        let c = fixture();
        c.execute_batch("CREATE TABLE id_checks (passage_id INTEGER PRIMARY KEY);").unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let err = lib.review_progress().expect_err("the count over id_checks cannot run");
        assert!(err.to_string().contains("verdict"), "and the error names why: {err}");
    }

    /// A library nothing has ever segmented has no `boundary_reviews` table
    /// at all -- the same "missing table means never looked, not nothing
    /// found" distinction `review_queue`/`boundary_review` already make
    /// `[SPEC024 §7]`.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn a_library_never_segmented_has_an_empty_segment_queue() {
        let lib = Library { conn: QualifyingConn::wrap_unsplit(fixture()) };
        assert!(lib.segment_queue(50).unwrap().is_empty());
        let p = lib.segment_progress().unwrap();
        assert!(!p.ran, "the page must be able to say the cascade never ran");
        assert_eq!(p.segmented, 0);
        assert_eq!(p.confirmed, 0);
    }

    /// The queue's own selection `[SPEC-SA-124]`: a cascade passage never
    /// confirmed is in; a passage the cascade did not segment, and a cascade
    /// passage already confirmed (an applied `boundary_reviews` row), are
    /// both out. `confidence`/`outcome` are joined in through
    /// `files.audio_md5 -> ingest_decisions` `[SPEC080 §4]`.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn segment_queue_selects_only_unconfirmed_cascade_passages() {
        let c = segmentable();
        c.execute_batch(
            "INSERT INTO passages VALUES
                 (20,1,'radio',5000,65000,NULL,NULL,NULL,
                  'computed:segment-cascade@v1',20,20,'exponential','exponential'),
                 (21,1,'radio',65000,125000,NULL,NULL,NULL,
                  'computed:segment-cascade@v1',20,20,'exponential','exponential'),
                 (22,1,'radio',125000,185000,NULL,NULL,NULL,
                  'src',20,20,'exponential','exponential');
             INSERT INTO boundary_reviews (passage_uid, start_ms, end_ms, decided_at, applied_at)
                 VALUES (printf('%032x', 21), 65000, 125000, 't', 't');
             INSERT INTO ingest_decisions (audio_md5, stage, outcome, confidence, decided_at)
                 VALUES ('md5', 'segment', 'grid:82%', 0.82, 't');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let q = lib.segment_queue(50).unwrap();
        let ids: Vec<i64> = q.iter().map(|i| i.passage_id).collect();
        assert!(ids.contains(&20), "an unconfirmed cascade passage belongs in the queue");
        assert!(!ids.contains(&21), "already confirmed (applied_at set) drops out");
        assert!(!ids.contains(&22), "not a cascade passage at all");

        let item = q.iter().find(|i| i.passage_id == 20).unwrap();
        assert_eq!((item.start_ms, item.end_ms), (5000, 65000));
        assert_eq!(item.kind, "radio");
        assert_eq!(item.confidence, Some(0.82), "joined through files.audio_md5 -> ingest_decisions");
        assert_eq!(item.outcome.as_deref(), Some("grid:82%"));
        assert!(!item.decided, "no boundary_reviews row at all for this one yet");

        let p = lib.segment_progress().unwrap();
        assert!(p.ran);
        assert_eq!(p.segmented, 2, "both cascade passages, confirmed or not");
        assert_eq!(p.confirmed, 1, "only the one with an applied boundary_reviews row");
    }

    /// The literal criterion `[SPEC-SA-124]` gives is `applied_at` set, not
    /// merely a `boundary_reviews` row existing -- a decision recorded but
    /// not yet folded in by `tools/apply_boundary_reviews.py` still wants a
    /// look from the page's point of view.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn a_recorded_but_unapplied_decision_still_shows_in_the_queue() {
        let c = segmentable();
        c.execute_batch(
            "INSERT INTO passages VALUES
                 (23,1,'radio',5000,65000,NULL,NULL,NULL,
                  'computed:segment-cascade@v1',20,20,'exponential','exponential');
             INSERT INTO boundary_reviews (passage_uid, start_ms, end_ms, decided_at)
                 VALUES (printf('%032x', 23), 5000, 65000, 't');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let q = lib.segment_queue(50).unwrap();
        let item = q.iter().find(|i| i.passage_id == 23)
            .expect("recorded but not yet applied is not yet confirmed");
        assert!(item.decided, "but the row must say a decision already exists");
    }

    /// `ingest_decisions` is core schema on a real library, but the queue
    /// itself must not depend on it -- an older library that predates the
    /// table still gets a queue, just without confidence/outcome.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn segment_queue_works_without_ingest_decisions() {
        let c = reviewable(); // no ingest_decisions table, unlike segmentable()
        ensure_boundary_review_table(&c).unwrap();
        c.execute_batch(
            "INSERT INTO passages VALUES
                 (24,1,'radio',5000,65000,NULL,NULL,NULL,
                  'computed:segment-cascade@v1',20,20,'exponential','exponential');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let q = lib.segment_queue(50).unwrap();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].confidence, None);
        assert_eq!(q[0].outcome, None);
    }

    #[test]
    fn reads_a_radio_passage_with_its_fades() {
        let lib = Library { conn: QualifyingConn::wrap_unsplit(fixture()) };
        let e = lib.passage(2).unwrap();
        assert_eq!(e.start_ms, 1200);
        assert_eq!(e.end_ms, 298_000);
        assert_eq!(e.lead_in_ms, 3000);
        assert_eq!(e.lead_out_ms, 4000);
        assert!((e.gain_db - -2.5).abs() < 1e-6);
        assert_eq!(e.path, PathBuf::from("/m/a.mp3"));
    }

    #[test]
    fn null_leads_become_zero_not_a_guess() {
        let lib = Library { conn: QualifyingConn::wrap_unsplit(fixture()) };
        let e = lib.passage(1).unwrap(); // album passage, leads NULL
        assert_eq!(e.lead_in_ms, 0);
        assert_eq!(e.lead_out_ms, 0);
        assert_eq!(e.gain_db, 0.0);
    }

    #[test]
    fn selection_is_radio_only() {
        let lib = Library { conn: QualifyingConn::wrap_unsplit(fixture()) };
        assert_eq!(lib.count_radio().unwrap(), 1);
        let picked = lib.random_radio(10).unwrap();
        assert_eq!(picked.len(), 1, "the album passage must not be selectable");
        assert_eq!(picked[0].passage_id, 2);
    }

    /// A medley passage has several recordings; the query must return ONE row
    /// and pick deterministically, or the passage appears twice in every pool.
    #[test]
    fn a_medley_passage_yields_one_row_and_the_heaviest_recording() {
        let lib = Library { conn: QualifyingConn::wrap_unsplit(fixture()) };
        let e = lib.passage(2).unwrap();
        assert_eq!(e.mbid.as_deref(), Some("aaaaaaaa-0000-0000-0000-000000000001"), "highest weight wins");
        assert_eq!(lib.random_radio(10).unwrap().len(), 1, "one row, not two");
    }

    #[test]
    fn an_unidentified_passage_has_no_mbid() {
        let lib = Library { conn: QualifyingConn::wrap_unsplit(fixture()) };
        assert_eq!(lib.passage(1).unwrap().mbid, None);
    }

    #[test]
    fn a_null_lead_yields_a_gapless_handover() {
        use crate::queue::overlap_ms;
        let lib = Library { conn: QualifyingConn::wrap_unsplit(fixture()) };
        let album = lib.passage(1).unwrap();
        let radio = lib.passage(2).unwrap();
        assert_eq!(overlap_ms(&album, &radio), 0, "unanalysed passage must not crossfade");
    }

    /// Plays and skips read back newest first, named from MusicBrainz, and
    /// carrying the percentage heard -- the one thing `browse_tracks` never
    /// has to compute `[REQ-VIS-250]`.
    #[test]
    fn play_history_names_and_orders_its_rows() {
        let c = historyable();
        c.execute(
            "INSERT INTO listener_play_history (played_at, mbid, heard_ms, span_ms) \
             VALUES (100, 'aaaaaaaa-0000-0000-0000-000000000001', 150000, 180000)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO listener_rejections (rejected_at, kind, mbid, heard_ms, span_ms) \
             VALUES (200, 'skip', 'aaaaaaaa-0000-0000-0000-000000000001', 9000, 180000)",
            [],
        )
        .unwrap();
        // A dequeue never sounded and must not appear in a *play* history.
        c.execute(
            "INSERT INTO listener_rejections (rejected_at, kind, mbid) \
             VALUES (300, 'dequeue', 'aaaaaaaa-0000-0000-0000-000000000001')",
            [],
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };

        assert_eq!(lib.play_history_count().unwrap(), 2, "the dequeue is not counted");

        let rows = lib.play_history(10, 0).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, "skip", "newest first");
        assert_eq!(rows[0].title.as_deref(), Some("A Song"));
        assert_eq!(rows[0].artist.as_deref(), Some("A Band"));
        assert_eq!(rows[0].album.as_deref(), Some("An Album"));
        assert!((rows[0].played_pct.unwrap() - 5.0).abs() < 1e-9);
        assert_eq!(rows[1].kind, "play");
        assert!((rows[1].played_pct.unwrap() - 83.333).abs() < 1e-2);

        // Both rows are the same recording, so both offer the same flag
        // subject `[REQ-VIS-265]` -- one checkbox state per recording, not per play.
        assert_eq!(rows[0].flag_kind, Some("recording"));
        assert_eq!(rows[0].flag_id.as_deref(), Some("aaaaaaaa-0000-0000-0000-000000000001"));
        assert_eq!(rows[1].flag_kind, rows[0].flag_kind);
        assert_eq!(rows[1].flag_id, rows[0].flag_id);
        assert!(!rows[0].flagged, "nothing has been flagged yet");

        // Both rows carry their own recording and artist mbids too, distinct
        // from `flag_id`'s narrower meaning `[REQ-VIS-285]`.
        assert_eq!(rows[0].mbid.as_deref(), Some("aaaaaaaa-0000-0000-0000-000000000001"));
        assert_eq!(rows[0].artist_mbid.as_deref(), Some("bbbbbbbb-0000-0000-0000-000000000001"));
        assert_eq!(rows[1].mbid, rows[0].mbid);
        assert_eq!(rows[1].artist_mbid, rows[0].artist_mbid);

        // Paging: asking past the end returns nothing, not an error.
        assert_eq!(lib.play_history(10, 2).unwrap().len(), 0);
    }

    /// Rewind walks the panel's own rows, in the panel's own order, with ties
    /// broken one way and only one way `[SPEC-REW-020]`.
    ///
    /// Three rows share second 500: a play and two skips. A skip sorts before
    /// a play in the same second, and within a table the higher id first. A
    /// row read from the pointer is never read again, so a run of presses
    /// cannot land twice on one row or skip one between pages.
    #[test]
    fn rewind_walks_the_history_in_the_panels_order() {
        let c = historyable();
        let uid = |n: u32| format!("{n:032x}");
        for (at, n) in [(400, 1), (500, 2)] {
            c.execute(
                "INSERT INTO listener_play_history (played_at, passage_uid) VALUES (?1, ?2)",
                rusqlite::params![at, uid(n)],
            )
            .unwrap();
        }
        for (at, n) in [(500, 3), (500, 4), (600, 5)] {
            c.execute(
                "INSERT INTO listener_rejections (rejected_at, kind, passage_uid) VALUES (?1, 'skip', ?2)",
                rusqlite::params![at, uid(n)],
            )
            .unwrap();
        }
        // Never sounded, so not in the panel, and not reachable by Rewind.
        c.execute(
            "INSERT INTO listener_rejections (rejected_at, kind, passage_uid) VALUES (700, 'dequeue', ?1)",
            [uid(6)],
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };

        let name = |r: &HistRow| r.passage_uid.as_ref().map(|u| u.to_string());
        let all: Vec<_> = lib.rewind_rows(None, 10).unwrap();
        let order: Vec<_> = all.iter().map(name).collect();
        let want: Vec<_> = [5, 4, 3, 2, 1].iter().map(|&n| Some(uid(n))).collect();
        assert_eq!(order, want, "newest first; skips before the play in second 500, higher id first");

        // The panel agrees, row for row.
        let panel: Vec<_> = lib.play_history(10, 0).unwrap().iter().map(|e| (e.kind.clone(), e.row_id)).collect();
        let walked: Vec<_> = all.iter().map(|r| (r.key.kind.as_str().to_string(), r.key.row_id)).collect();
        assert_eq!(panel, walked);

        // One at a time from the pointer, as presses read it, inside the tie.
        let mut seen = Vec::new();
        let mut at = None;
        while let Some(r) = lib.rewind_rows(at.as_ref(), 1).unwrap().into_iter().next() {
            seen.push(name(&r));
            at = Some(r.key);
        }
        assert_eq!(seen, want, "each row once, none skipped");
    }

    /// The same fixture as the test above, physically split into two real
    /// files -- catalog tables in one, listener tables in the other -- and
    /// opened through `open_split` instead of one in-memory connection.
    ///
    /// This is the safety net every `__LIB__.`-qualified reference in this
    /// file depends on: a reference nobody remembered to qualify resolves
    /// to `main` (the listener side, post-split) and fails with "no such
    /// table" the moment a genuinely separate `library.db` is involved --
    /// exactly what an in-memory single-connection test can never catch,
    /// since there `main` already holds everything. Reusing `historyable()`
    /// rather than hand-writing a second fixture means this test cannot
    /// drift from the one it mirrors.
    #[test]
    fn play_history_gives_the_same_answer_split_across_two_real_files() {
        let listener_path =
            std::env::temp_dir().join(format!("lempi-split-listener-{}.db", std::process::id()));
        let library_path =
            std::env::temp_dir().join(format!("lempi-split-library-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&listener_path);
        let _ = std::fs::remove_file(&library_path);

        let source = historyable();
        source
            .execute(
                "INSERT INTO listener_play_history (played_at, mbid, heard_ms, span_ms) \
                 VALUES (100, 'aaaaaaaa-0000-0000-0000-000000000001', 150000, 180000)",
                [],
            )
            .unwrap();
        source
            .execute(
                "INSERT INTO listener_rejections (rejected_at, kind, mbid, heard_ms, span_ms) \
                 VALUES (200, 'skip', 'aaaaaaaa-0000-0000-0000-000000000001', 9000, 180000)",
                [],
            )
            .unwrap();

        // Copy the source connection's own tables out to two real files, by
        // table name rather than by hand-writing DDL a second time -- what
        // matters here is that the split query path sees the exact same
        // data the single-file test already trusts, not schema fidelity
        // (`tools/split_database.py` owns getting that right for real, per
        // IMPL002 §7.1).
        let dest_lib = Connection::open(&library_path).unwrap();
        for table in ["recordings", "artists", "recording_artists", "releases", "release_recordings"] {
            copy_table(&source, &dest_lib, table);
        }
        drop(dest_lib);

        let dest_listener = Connection::open(&listener_path).unwrap();
        for table in ["listener_play_history", "listener_rejections", "listener_flags", "listener_preferences"] {
            copy_table(&source, &dest_listener, table);
        }
        drop(dest_listener);

        let lib = Library::open_split(&listener_path, &library_path).unwrap();
        assert_eq!(lib.play_history_count().unwrap(), 2, "the dequeue is not counted");
        let rows = lib.play_history(10, 0).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, "skip", "newest first");
        assert_eq!(rows[0].title.as_deref(), Some("A Song"), "recordings resolved through lib");
        assert_eq!(rows[0].artist.as_deref(), Some("A Band"), "recording_artists+artists through lib");
        assert_eq!(rows[0].album.as_deref(), Some("An Album"), "release_recordings+releases through lib");
        assert_eq!(rows[1].kind, "play");

        let _ = std::fs::remove_file(&listener_path);
        let _ = std::fs::remove_file(&library_path);
    }

    /// `has_table` must answer for both halves, not just `main`.
    ///
    /// The regression for the review page reporting "the fingerprint pass has
    /// not been run" while counting 8,273 checked passages on the same
    /// request. `main` post-split is the listener half, so a bare
    /// `sqlite_master` said every catalogue table was missing and the guards
    /// in `review_queue`, `review_passage`, `review_progress`,
    /// `release_recordings` and `cover_art` all tripped.
    ///
    /// Deliberately asserts a table from *each* half plus one that exists in
    /// neither: an implementation that simply looked in the attached half
    /// instead of `main` would pass a one-sided test just as happily as the
    /// broken one did.
    #[test]
    fn has_table_sees_both_halves_of_a_split_pair() {
        let listener_path = std::env::temp_dir()
            .join(format!("lempi-hastable-listener-{}.db", std::process::id()));
        let library_path = std::env::temp_dir()
            .join(format!("lempi-hastable-library-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&listener_path);
        let _ = std::fs::remove_file(&library_path);

        let source = historyable();
        let dest_lib = Connection::open(&library_path).unwrap();
        for table in ["recordings", "artists", "recording_artists", "releases", "release_recordings"] {
            copy_table(&source, &dest_lib, table);
        }
        drop(dest_lib);
        let dest_listener = Connection::open(&listener_path).unwrap();
        for table in ["listener_play_history", "listener_rejections", "listener_flags", "listener_preferences"] {
            copy_table(&source, &dest_listener, table);
        }
        drop(dest_listener);

        let lib = Library::open_split(&listener_path, &library_path).unwrap();
        assert!(
            lib.has_table("recordings"),
            "a catalogue table lives in the attached half and must still be found"
        );
        assert!(
            lib.has_table("release_recordings"),
            "the catalogue table `release_recordings` guards its own query"
        );
        assert!(
            lib.has_table("listener_play_history"),
            "a listener table is in `main` and must not have been broken by the fix"
        );
        assert!(
            !lib.has_table("a_table_in_neither_half"),
            "a genuinely absent table must still read as absent"
        );

        // And unsplit, where one schema holds everything, the answer is the same.
        let whole = Library::open_split(&library_path, &library_path).unwrap();
        assert!(whole.has_table("recordings"), "unsplit must be unaffected");
        assert!(!whole.has_table("a_table_in_neither_half"));

        let _ = std::fs::remove_file(&listener_path);
        let _ = std::fs::remove_file(&library_path);
    }

    /// Copies one table's schema and rows from `src` into `dest`, both real
    /// files -- test-only plumbing for the split-mode fixture above, not a
    /// stand-in for `tools/split_database.py`'s own DDL-preserving copy.
    fn copy_table(src: &Connection, dest: &Connection, table: &str) {
        let ddl: String = src
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name=?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        dest.execute(&ddl, []).unwrap();
        let cols: Vec<String> = {
            let stmt = src.prepare(&format!("SELECT * FROM {table} LIMIT 0")).unwrap();
            stmt.column_names().iter().map(|s| s.to_string()).collect()
        };
        let mut stmt = src.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let placeholders = cols.iter().enumerate().map(|(i, _)| format!("?{}", i + 1)).collect::<Vec<_>>().join(",");
        let insert_sql = format!("INSERT INTO {table} VALUES ({placeholders})");
        let mut rows = stmt.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let values: Vec<rusqlite::types::Value> =
                (0..cols.len()).map(|i| row.get_unwrap(i)).collect();
            dest.execute(&insert_sql, rusqlite::params_from_iter(values)).unwrap();
        }
    }

    /// Flagging a recording, or a passage that has none yet, and reading the
    /// state back through `play_history` -- the same round trip the page
    /// itself relies on `[REQ-VIS-265]`. A real file, `PlayerStore` writing
    /// and `Library` reading, the same split the page itself uses.
    #[test]
    fn play_history_reflects_a_flag_by_recording_or_by_passage() {
        let tmp = std::env::temp_dir().join(format!("lempi-flag-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        {
            let c = historyable();
            c.execute(
                "INSERT INTO listener_play_history (played_at, mbid, heard_ms, span_ms) \
                 VALUES (100, 'aaaaaaaa-0000-0000-0000-000000000001', 150000, 180000)",
                [],
            )
            .unwrap();
            // A play with no mbid at all -- unidentified, and the case this
            // feature is often most wanted for -- falls back to the passage.
            passages(&c, &[42]);
            c.execute(
                "INSERT INTO listener_play_history (played_at, passage_uid, heard_ms, span_ms) \
                 VALUES (150, printf('%032x', 42), 150000, 180000)",
                [],
            )
            .unwrap();
            c.execute("VACUUM INTO ?1", [tmp.to_string_lossy()]).unwrap();
        }
        let store = PlayerStore::open(&tmp).unwrap();
        let lib = Library::open(&tmp).unwrap();

        store.set_flag("recording", "aaaaaaaa-0000-0000-0000-000000000001", true).unwrap();
        // A passage is flagged by its uid [IMPL-UID-060], and never by its number.
        assert!(store.set_flag("passage", "42", true).is_err(), "a number is refused for a passage");
        store.set_flag("passage", &uid(42), true).unwrap();
        let rows = lib.play_history(10, 0).unwrap();
        let by_rec = rows.iter().find(|r| r.flag_kind == Some("recording")).unwrap();
        let by_pas = rows.iter().find(|r| r.flag_kind == Some("passage")).unwrap();
        assert!(by_rec.flagged, "the recording flag must be readable back");
        assert_eq!(by_pas.flag_id.as_deref(), Some(uid(42).as_str()));
        assert!(by_pas.flagged, "the passage-keyed flag must be readable back");

        store.set_flag("recording", "aaaaaaaa-0000-0000-0000-000000000001", false).unwrap();
        let rows = lib.play_history(10, 0).unwrap();
        let by_rec = rows.iter().find(|r| r.flag_kind == Some("recording")).unwrap();
        assert!(!by_rec.flagged, "unchecking must actually clear it");
        let by_pas = rows.iter().find(|r| r.flag_kind == Some("passage")).unwrap();
        assert!(by_pas.flagged, "clearing one flag must not touch the other");

        let _ = std::fs::remove_file(&tmp);
    }

    /// A row written before `heard_ms`/`span_ms` existed reads as "unknown",
    /// never as "0%" `[GOV-SRC-040]`.
    #[test]
    fn a_played_percentage_absent_before_the_migration_reads_as_unknown() {
        let c = historyable();
        c.execute(
            "INSERT INTO listener_play_history (played_at, mbid) \
             VALUES (100, 'aaaaaaaa-0000-0000-0000-000000000001')",
            [],
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };
        let rows = lib.play_history(10, 0).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].played_pct, None);
    }

    /// `passage_profile()` [REQ-VIS-270]: core span/lead/gain/fade facts, a
    /// medley's own recordings heaviest-first with their credited artists,
    /// and the file's own tag as a fallback name.
    #[test]
    fn passage_profile_carries_span_recordings_and_tags() {
        let c = reviewable();
        c.execute_batch(
            "INSERT INTO file_tags (file_id, title, artist, album, has_art, scanned_at) \
                 VALUES (1, 'Fallback Title', 'Fallback Artist', 'Fallback Album', 0, 0);
             INSERT INTO artists VALUES
                 ('bbbbbbbb-0000-0000-0000-000000000001', 'A Band', NULL, 's');
             INSERT INTO recording_artists VALUES
                 ('aaaaaaaa-0000-0000-0000-000000000001', 'bbbbbbbb-0000-0000-0000-000000000001',
                  1.0, 's');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };

        let p = lib.passage_profile(2).unwrap().expect("passage 2 exists");
        assert_eq!(p.passage_id, 2);
        assert_eq!(p.kind, "radio");
        assert_eq!((p.start_ms, p.end_ms), (1200, 298000));
        assert_eq!((p.lead_in_ms, p.lead_out_ms), (Some(3000), Some(4000)));
        assert_eq!(p.gain_db, Some(-2.5));
        assert_eq!((p.fade_in_ms, p.fade_out_ms), (20, 20));
        assert_eq!(p.tag_title.as_deref(), Some("Fallback Title"));

        // The medley's heavier recording first `[SPEC-SC-*]`.
        assert_eq!(p.recordings.len(), 2);
        assert_eq!(p.recordings[0].mbid, "aaaaaaaa-0000-0000-0000-000000000001");
        assert_eq!(p.recordings[0].title.as_deref(), Some("Wrong Song"));
        assert_eq!(p.recordings[0].artists.len(), 1);
        assert_eq!(p.recordings[0].artists[0].name, "A Band");
        assert_eq!(p.recordings[1].mbid, "aaaaaaaa-0000-0000-0000-00000000000f");
        assert!(p.recordings[1].title.is_none(), "an unregistered recording has no title row");

        assert!(lib.passage_profile(999).unwrap().is_none(), "a nonexistent passage is None, not an error");
    }

    /// A passage's `album`/`radio` sibling, resolved two ways `[GDE-BMK-030]`:
    /// exact span match (every newer ingest path `[SPEC-SA-110]`), falling
    /// back to "shares this passage's own heaviest recording" for the
    /// migrated `inherited:mulib` data, whose pair legitimately differs in
    /// `start_ms` by design.
    #[test]
    fn passage_profile_finds_its_sibling_by_span_then_by_recording() {
        let c = reviewable();
        c.execute_batch(
            // File 1's passage 1 ('album', 0-300000) shares no span with
            // passage 2 ('radio', 1200-298000) -- exactly the inherited:mulib
            // shape -- but the same recording links them.
            "INSERT INTO passage_recordings VALUES
                 (1, 'aaaaaaaa-0000-0000-0000-000000000001', 1.0, 's');
             -- A second file, whose two passages DO share an exact span --
             -- every passage this library's own newer ingest paths write.
             INSERT INTO files VALUES (2,'md5b','/m/b.mp3',1,1.0,'mp3',200000,'t','t');
             INSERT INTO passages VALUES (10,2,'radio',0,200000,0,0,0.0,'ingest:whole-file',
                                          20,20,'exponential','exponential');
             INSERT INTO passages VALUES (11,2,'album',0,200000,0,0,0.0,'ingest:whole-file',
                                          20,20,'exponential','exponential');",
        )
        .unwrap();
        let lib = Library { conn: QualifyingConn::wrap_unsplit(c) };

        let by_recording = lib.passage_profile(2).unwrap().unwrap();
        let sib = by_recording.sibling.expect("passage 2 must find passage 1 via their shared recording");
        assert_eq!((sib.passage_id, sib.kind.as_str()), (1, "album"));

        let by_span = lib.passage_profile(10).unwrap().unwrap();
        let sib2 = by_span.sibling.expect("passage 10 must find passage 11 by exact span");
        assert_eq!((sib2.passage_id, sib2.kind.as_str()), (11, "album"));
    }

    /// **The canonical schema must be one the player can queue from.**
    /// `sql/schema.sql` lacked the four fade columns until 2026-09-26, while
    /// `tools/add_fade_columns.py` added them to every library that existed --
    /// so the only libraries missing them were new ones, and nothing built a
    /// library from that file and asked it for a passage. The Android spike
    /// did, and its refill failed on every tick.
    #[test]
    fn a_library_built_from_the_canonical_schema_can_fill_a_queue() {
        let dir = std::env::temp_dir().join(format!("lempi-schema-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fresh.db");
        let _ = std::fs::remove_file(&path);
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(include_str!("../../../../sql/schema.sql")).unwrap();
            c.execute_batch(
                "INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen)
                   VALUES (1,'m','/x.mp3',1,1.0,'mp3',180000,'t','t');
                 INSERT INTO passages (passage_id,file_id,kind,start_ms,end_ms,boundary_src)
                   VALUES (1,1,'radio',0,180000,'x');",
            )
            .unwrap();
        }
        let lib = Library::open(&path).unwrap();
        let got = lib.random_radio(1).expect("the plain draw must run against the canonical schema");
        assert_eq!(got.len(), 1);
        // The session's fallback reads holds, rejections, history and
        // occasions: every one of them must be where the schema puts it.
        let mut rng = crate::director::library::Rng::from_clock();
        let got = lib
            .fallback_radio(1, 1_800_000_000, (156, 18), &[], &mut rng)
            .expect("the refill query must run against the canonical schema");
        assert_eq!(got.len(), 1, "and find the one passage nothing holds out");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `[SPEC-SC-125]` One recording on two discs, a file ripped from each:
    /// each file is shown under its own disc, at its own track number, with
    /// its own cover -- not both under the recording's chosen release.
    #[test]
    fn a_file_is_shown_under_the_release_it_was_taken_from() {
        let dir = std::env::temp_dir().join(format!("lempi-filerel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lib.db");
        let _ = std::fs::remove_file(&path);
        let front = |tag: u8| -> Vec<u8> { [&[0xFF, 0xD8, 0xFF][..], &[tag; 400][..]].concat() };
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(include_str!("../../../../sql/schema.sql")).unwrap();
            c.execute_batch(
                "INSERT INTO recordings (mbid,title,source) VALUES ('girls','Girls Just Want to Have Fun','mb');
                 INSERT INTO releases (mbid,title,source) VALUES ('unusual','She''s So Unusual','mb'),
                                                                 ('twelve','Twelve Deadly Cyns','mb');
                 INSERT INTO release_recordings (release_mbid,mbid,position,source,chosen) VALUES
                     ('unusual','girls',2,'mb',1), ('twelve','girls',1,'mb',0);",
            )
            .unwrap();
            for (n, rel) in [(1, "unusual"), (2, "twelve")] {
                c.execute("INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen) \
                           VALUES (?1,?2,'/x.mp3',1,1.0,'mp3',1000,'t','t')", rusqlite::params![n, format!("m{n}")]).unwrap();
                c.execute("INSERT INTO passages (passage_id,file_id,kind,start_ms,end_ms,boundary_src) \
                           VALUES (?1,?1,'radio',0,1000,'x')", [n]).unwrap();
                c.execute("INSERT INTO passage_recordings (passage_id,mbid,weight,source) VALUES (?1,'girls',1.0,'mb')", [n])
                    .unwrap();
                c.execute("INSERT INTO file_releases (audio_md5,release_mbid,source) VALUES (?1,?2,'cd:import')",
                          rusqlite::params![format!("m{n}"), rel]).unwrap();
                c.execute("INSERT INTO cover_art (release_mbid,front,source,fetched_at) VALUES (?1,?2,'t','t')",
                          rusqlite::params![rel, front(n as u8)]).unwrap();
            }
        }
        let lib = Library::open(&path).unwrap();
        let albums: Vec<(String, i64)> =
            lib.browse_albums(&BrowseFilter::default()).unwrap().into_iter().map(|g| (g.name, g.passages)).collect();
        assert_eq!(albums, vec![("She's So Unusual".into(), 1), ("Twelve Deadly Cyns".into(), 1)]);
        let twelve = lib
            .browse_tracks(&BrowseFilter { album: Some("Twelve Deadly Cyns".into()), ..Default::default() })
            .unwrap();
        assert_eq!((twelve.len(), twelve[0].passage_id, twelve[0].track_no), (1, 2, Some(1)),
                   "its own file, at its own place on that disc");
        // A Browse row names its recording, for the seed action; a search
        // finds the recording once, however many passages carry it, by title
        // or by artist, and finds nothing for one letter or for a wildcard
        // typed as text `[SPEC-PGM-420]`.
        assert_eq!(twelve[0].mbid.as_deref(), Some("girls"));
        let found = lib.seed_candidates("just want", 10).unwrap();
        assert_eq!(found.iter().map(|c| c.mbid.as_str()).collect::<Vec<_>>(), ["girls"]);
        assert_eq!(found[0].title, "Girls Just Want to Have Fun");
        assert!(lib.seed_candidates("g", 10).unwrap().is_empty(), "one character finds nothing");
        assert!(lib.seed_candidates("%%", 10).unwrap().is_empty(), "% is text, not a wildcard");
        assert_eq!(lib.stored_art(2, false).unwrap().data, front(2), "that disc's own cover");
        let mut e = lib.passage(2).unwrap();
        lib.describe(&mut e);
        assert_eq!(e.naming.mb_album.as_deref(), Some("Twelve Deadly Cyns"), "and now playing says so");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `[SPEC-ALB-030]` An opened album names each track's album passage:
    /// one trimmed inside it, as the migrated library is; one of the same
    /// span, as a disc image is; and none for a hidden intro joined to its
    /// track `[SPEC-RIP-092]`, which would otherwise play that track twice.
    /// `[SPEC-ALB-050]` A held one carries its reason, and a stand-in from
    /// another file only where one exists -- an album passage before a radio
    /// one. No other listing carries any of it.
    #[test]
    fn an_opened_album_names_its_album_passages() {
        let dir = std::env::temp_dir().join(format!("lempi-asrecorded-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lib.db");
        let _ = std::fs::remove_file(&path);
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(include_str!("../../../../sql/schema.sql")).unwrap();
            c.execute_batch(
                "INSERT INTO recordings (mbid,title,source) VALUES
                     ('one','One','mb'), ('two','Two','mb'), ('intro','Intro','mb'), ('three','Three','mb');
                 INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen)
                   VALUES (1,'m1','/1.mp3',1,1.0,'mp3',200000,'t','t'), (2,'m2','/2.flac',1,1.0,'flac',300000,'t','t'),
                          (3,'m3','/3.mp3',1,1.0,'mp3',190000,'t','t');
                 INSERT INTO file_tags (file_id,album,track_no,scanned_at) VALUES (1,'Rec',1,0), (2,'Rec',2,0),
                                                                                  (3,'Best Of',1,0);
                 INSERT INTO passages (passage_id,file_id,kind,start_ms,end_ms,boundary_src,director_hold) VALUES
                     (1,1,'radio',300,199000,'inherited:mulib',NULL), (2,1,'album',0,200000,'inherited:mulib',NULL),
                     (3,2,'album',0,100000,'cd',NULL),      (4,2,'radio',0,100000,'cd',NULL),
                     (5,2,'album',100000,110000,'cd',NULL), (6,2,'radio',100000,110000,'cd',NULL),
                     (7,2,'album',110000,300000,'cd','damaged rip'), (8,2,'radio',110000,300000,'cd','damaged rip'),
                     (9,2,'radio',100000,300000,'cd','damaged rip'),
                     (10,3,'radio',500,189000,'x',NULL), (11,3,'album',0,190000,'x',NULL);
                 INSERT INTO passage_recordings (passage_id,mbid,weight,source) VALUES
                     (1,'one',1,'mb'), (2,'one',1,'mb'), (3,'two',1,'mb'), (4,'two',1,'mb'),
                     (5,'intro',1,'mb'), (6,'intro',1,'mb'), (7,'three',1,'mb'), (8,'three',1,'mb'),
                     (9,'three',0.95,'mb'), (9,'intro',0.05,'mb'), (10,'three',1,'mb'), (11,'three',1,'mb');",
            )
            .unwrap();
        }
        let lib = Library::open(&path).unwrap();
        let rec = lib.browse_tracks(&BrowseFilter { album: Some("Rec".into()), ..Default::default() }).unwrap();
        let twin = |radio: i64| rec.iter().find(|t| t.passage_id == radio).unwrap();
        assert_eq!(twin(1).album_passage, Some(2), "trimmed inside it, as the migrated library is");
        assert_eq!(twin(4).album_passage, Some(3), "the same span, as a disc image is");
        assert_eq!(twin(6).album_passage, Some(5), "a hidden intro is a track of its own");
        assert_eq!(twin(9).album_passage, None, "a join covers two, and has none");
        assert!(twin(4).album_hold.is_none() && twin(4).stand_in.is_none());

        let held = twin(8);
        assert_eq!((held.album_passage, held.album_hold.as_deref()), (Some(7), Some("damaged rip")));
        let s = held.stand_in.as_ref().expect("Best Of carries the same recording, unheld");
        assert_eq!((s.passage_id, s.album.as_deref()), (11, Some("Best Of")), "its album passage, not its radio one");

        // The page is given each of them by uid, and none by number
        // `[IMPL-UID-072]`: the row, its album passage and its stand-in.
        drop(lib);
        rusqlite::Connection::open(&path).unwrap()
            .execute("UPDATE passages SET passage_uid = printf('%032x', passage_id)", []).unwrap();
        let lib = Library::open(&path).unwrap();
        let rec = lib.browse_tracks(&BrowseFilter { album: Some("Rec".into()), ..Default::default() }).unwrap();
        let held = rec.iter().find(|t| t.passage_id == 8).unwrap();
        let uid = |n: i64| PassageUid::parse(&format!("{n:032x}"));
        assert_eq!((held.passage_uid, held.album_passage_uid), (uid(8), uid(7)));
        assert_eq!(held.stand_in.as_ref().unwrap().passage_uid, uid(11));
        let sent = serde_json::to_value(held).unwrap();
        assert_eq!((sent["passage_uid"].as_str(), sent["album_passage"].as_str(), sent["stand_in"]["passage_uid"].as_str()),
                   (Some(&*format!("{:032x}", 8)), Some(&*format!("{:032x}", 7)), Some(&*format!("{:032x}", 11))));
        assert!(!sent.to_string().contains("passage_id"), "a number reached the page: {sent}");
        let albums = lib.browse_albums(&BrowseFilter::default()).unwrap();
        assert!(albums.iter().all(|g| g.passage_uid.is_some() && g.passage_uid == g.passage.and_then(uid)),
                "an album's cover is asked for by its passage's uid");

        // Hold Best Of's copies too, and there is nothing to stand in.
        drop(lib);
        rusqlite::Connection::open(&path).unwrap()
            .execute("UPDATE passages SET director_hold = 'mine' WHERE file_id = 3", []).unwrap();
        let lib = Library::open(&path).unwrap();
        let rec = lib.browse_tracks(&BrowseFilter { album: Some("Rec".into()), ..Default::default() }).unwrap();
        assert!(rec.iter().find(|t| t.passage_id == 8).unwrap().stand_in.is_none(), "a held copy is no stand-in");

        let all = lib.browse_tracks(&BrowseFilter::default()).unwrap();
        assert!(all.iter().all(|t| t.album_passage.is_none() && t.album_hold.is_none()),
                "only an opened album carries them");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `[SPEC-SIL-070]` A run of silent tracks is one album passage with no
    /// radio passage `[SPEC-SIL-020]`. Opened by its identity, the album lists
    /// it in its place -- after the track before, before the track after -- as
    /// its own album passage, so *Select all* plays the silence at its length.
    /// No other listing has it: rotation never plays it.
    #[test]
    fn an_opened_album_lists_its_silence() {
        let dir = std::env::temp_dir().join(format!("lempi-silence-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lib.db");
        let _ = std::fs::remove_file(&path);
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(include_str!("../../../../sql/schema.sql")).unwrap();
            c.execute_batch(
                "INSERT INTO releases (mbid,title,source) VALUES ('br','Broken','mb');
                 INSERT INTO recordings (mbid,title,source) VALUES
                     ('pin','Pinion','mb'), ('sil','[silence]','mb'), ('phy','Physical','mb');
                 INSERT INTO release_recordings (release_mbid,mbid,position,source,chosen) VALUES
                     ('br','pin',1,'cd:import',1), ('br','sil',2,'cd:import',1), ('br','phy',6,'cd:import',1);
                 INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen)
                   VALUES (1,'m1','/Broken.mp3',1,1.0,'mp3',120000,'t','t');
                 INSERT INTO file_releases (audio_md5,release_mbid,source) VALUES ('m1','br','cd:import');
                 INSERT INTO passages (passage_id,file_id,kind,start_ms,end_ms,boundary_src) VALUES
                     (1,1,'radio',0,60000,'cd'), (2,1,'album',0,60000,'cd'),
                     (3,1,'album',60000,64000,'cd'),
                     (4,1,'radio',64000,120000,'cd'), (5,1,'album',64000,120000,'cd');
                 INSERT INTO passage_recordings (passage_id,mbid,weight,source) VALUES
                     (1,'pin',1,'mb'), (2,'pin',1,'mb'), (3,'sil',1,'mb'), (4,'phy',1,'mb'), (5,'phy',1,'mb');",
            )
            .unwrap();
        }
        let lib = Library::open(&path).unwrap();
        for f in [BrowseFilter { album_id: Some("r:br".into()), ..Default::default() },
                  BrowseFilter { album_of: Some(4), ..Default::default() }] {
            let rows = lib.browse_tracks(&f).unwrap();
            let got: Vec<_> = rows.iter().map(|t| (t.passage_id, t.album_passage, t.album_only)).collect();
            assert_eq!(got, [(1, Some(2), false), (3, Some(3), true), (4, Some(5), false)],
                       "the silence in its place, its own album passage: {f:?}");
            let json = serde_json::to_value(&rows).unwrap();
            assert_eq!((json[0].get("album_only"), json[1]["album_only"].as_bool()), (None, Some(true)),
                       "said only where it is so");
        }
        let all = lib.browse_tracks(&BrowseFilter::default()).unwrap();
        let mut ids: Vec<_> = all.iter().map(|t| t.passage_id).collect();
        ids.sort();
        assert_eq!(ids, [1, 4], "never a radio row");
        let by_name = lib.browse_tracks(&BrowseFilter { album: Some("Broken".into()), ..Default::default() }).unwrap();
        assert!(by_name.iter().all(|t| t.passage_id != 3), "an album opened by name is its radio passages, as before");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `[REQ-VIS-183]` An album is shown under its release's own credit --
    /// Woodstock as Various Artists, not as whoever sings its first track --
    /// is still found under each of its tracks' artists, and falls back to its
    /// first track's artist where the release has no credit, or the catalogue
    /// no column for one.
    #[test]
    fn an_album_is_shown_under_its_release_credit() {
        let dir = std::env::temp_dir().join(format!("lempi-albumcredit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lib.db");
        let _ = std::fs::remove_file(&path);
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(include_str!("../../../../sql/schema.sql")).unwrap();
            c.execute_batch(
                "INSERT INTO artists (mbid,name,source) VALUES ('js','John Sebastian','mb'), ('ch','Country Joe','mb');
                 INSERT INTO releases (mbid,title,source,artist_credit) VALUES ('w','Woodstock','mb','Various Artists'),
                                                                               ('s','Solo','mb',NULL);",
            )
            .unwrap();
            for (n, rec, artist, rel) in [(1, "r1", "js", "w"), (2, "r2", "ch", "w"), (3, "r3", "ch", "s")] {
                c.execute("INSERT INTO recordings (mbid,title,source) VALUES (?1,?1,'mb')", [rec]).unwrap();
                c.execute("INSERT INTO recording_artists (mbid,artist_mbid,weight,source) VALUES (?1,?2,1.0,'mb')",
                          [rec, artist]).unwrap();
                c.execute("INSERT INTO release_recordings (release_mbid,mbid,position,source,chosen) VALUES (?1,?2,?3,'mb',1)",
                          rusqlite::params![rel, rec, n]).unwrap();
                c.execute("INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen) \
                           VALUES (?1,?2,'/x.mp3',1,1.0,'mp3',1000,'t','t')", rusqlite::params![n, format!("m{n}")]).unwrap();
                c.execute("INSERT INTO passages (passage_id,file_id,kind,start_ms,end_ms,boundary_src) \
                           VALUES (?1,?1,'radio',0,1000,'x')", [n]).unwrap();
                c.execute("INSERT INTO passage_recordings (passage_id,mbid,weight,source) VALUES (?1,?2,1.0,'mb')",
                          rusqlite::params![n, rec]).unwrap();
            }
        }
        let albums = |lib: &Library, artist: Option<&str>| -> Vec<(String, Option<String>)> {
            lib.browse_albums(&BrowseFilter { artist: artist.map(Into::into), ..Default::default() })
                .unwrap()
                .into_iter()
                .map(|g| (g.name, g.artist))
                .collect()
        };
        let lib = Library::open(&path).unwrap();
        assert_eq!(albums(&lib, None), vec![("Solo".into(), Some("Country Joe".into())),
                                            ("Woodstock".into(), Some("Various Artists".into()))]);
        assert_eq!(albums(&lib, Some("John Sebastian")), vec![("Woodstock".into(), Some("Various Artists".into()))],
                   "found under a track's artist, shown under the release's");
        drop(lib);
        rusqlite::Connection::open(&path).unwrap().execute_batch("ALTER TABLE releases DROP COLUMN artist_credit").unwrap();
        let lib = Library::open(&path).unwrap();
        assert_eq!(albums(&lib, None)[1], ("Woodstock".into(), Some("John Sebastian".into())),
                   "a catalogue without the column browses as before");
        drop(lib);
        rusqlite::Connection::open(&path).unwrap().execute_batch("DROP TABLE file_releases").unwrap();
        let lib = Library::open(&path).unwrap();
        assert_eq!(albums(&lib, None).len(), 2, "and one without file_releases, as a phone's may be [SPEC-AID-010]");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `[SPEC-AID-010]` Albums are told apart by identity: three *Greatest
    /// Hits*, two of them Heart's and told apart by year `[SPEC-AID-050]`.
    /// `[SPEC-AID-025]` A set whose discs name two editions of one release
    /// group is one album, played part by part in folder order; two editions
    /// owned side by side, holding a recording twice, are two.
    /// `[SPEC-AID-030]` A file that names no release is grouped by name and
    /// credit -- one *Ziggy* on two guessed editions is one album -- and
    /// joins a file-named release of that name and credit, so *Rubber Soul*
    /// is not shown twice. `[SPEC-AID-040]` Each opens as itself, by its id
    /// or by one of its passages.
    #[test]
    fn albums_are_told_apart_by_identity() {
        let dir = std::env::temp_dir().join(format!("lempi-albumid-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lib.db");
        let _ = std::fs::remove_file(&path);
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(include_str!("../../../../sql/schema.sql")).unwrap();
            c.execute_batch(
                "INSERT INTO artists (mbid,name,source) VALUES ('zz','ZZ Top','mb'), ('heart','Heart','mb'),
                                                             ('fab','The Beatles','mb'), ('db','David Bowie','mb'),
                                                             ('bj','Billy Joel','mb'), ('cj','Country Joe','mb');
                 INSERT INTO releases (mbid,title,source,artist_credit,release_date,release_group) VALUES
                     ('gh-zz','Greatest Hits','mb','ZZ Top','1992','rg-zz'),
                     ('gh-h98','Greatest Hits','mb','Heart','1998-11-10','rg-h98'),
                     ('gh-h86','Greatest Hits','mb','Heart','1986','rg-h86'),
                     ('rs','Rubber Soul','mb','The Beatles','1965-12-03','rg-rs'),
                     ('rs-mono','Rubber Soul','mb','The Beatles','2009','rg-rs'),
                     ('z72','Ziggy','mb','David Bowie','1972',NULL), ('z90','Ziggy','mb','David Bowie','1990',NULL),
                     ('bj-us','GH I & II','mb','Billy Joel','1985','rg-bj'), ('bj-au','GH I & II','mb','Billy Joel','1985','rg-bj'),
                     ('w99','Woodstock','mb','Various Artists','1999',NULL), ('w09','Woodstock','mb','Various Artists','2009',NULL);",
            )
            .unwrap();
            // passage, artist, its file's own release (or none), its recording's chosen one,
            // its folder, and its recording -- its own unless named
            for (n, artist, own, chosen, folder, rec) in [
                (1, "zz", Some("gh-zz"), "gh-zz", "a", None), (2, "heart", Some("gh-h98"), "gh-h98", "a", None),
                (3, "heart", Some("gh-h86"), "gh-h86", "a", None), (4, "heart", Some("gh-h86"), "gh-h86", "a", None),
                (5, "fab", Some("rs"), "rs", "a", None), (6, "fab", None, "rs-mono", "a", None),
                (7, "db", None, "z72", "a", None), (8, "db", None, "z90", "a", None),
                // Volume I's folder sorts first; by number alone 10 would come between.
                (9, "bj", Some("bj-au"), "bj-au", "BJ_1973-1977", None), (10, "bj", Some("bj-us"), "bj-us", "BJ_Vol2", None),
                (11, "bj", Some("bj-au"), "bj-au", "BJ_1973-1977", None),
                (12, "cj", Some("w99"), "w99", "W1999", None), (13, "cj", Some("w09"), "w09", "W2009", Some("rec12")),
            ] {
                let rec = rec.map(String::from).unwrap_or_else(|| format!("rec{n}"));
                c.execute("INSERT OR IGNORE INTO recordings (mbid,title,source) VALUES (?1,?1,'mb')", [&rec]).unwrap();
                c.execute("INSERT OR IGNORE INTO recording_artists (mbid,artist_mbid,weight,source) VALUES (?1,?2,1.0,'mb')",
                          rusqlite::params![rec, artist]).unwrap();
                c.execute("INSERT INTO release_recordings (release_mbid,mbid,position,source,chosen) VALUES (?1,?2,?3,'mb',1)",
                          rusqlite::params![chosen, rec, n]).unwrap();
                c.execute("INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen) \
                           VALUES (?1,?2,?3,1,1.0,'mp3',1000,'t','t')",
                          rusqlite::params![n, format!("m{n}"), format!("/{folder}/{n:02}.mp3")]).unwrap();
                c.execute("INSERT INTO passages (passage_id,file_id,kind,start_ms,end_ms,boundary_src) \
                           VALUES (?1,?1,'radio',0,1000,'x')", [n]).unwrap();
                c.execute("INSERT INTO passage_recordings (passage_id,mbid,weight,source) VALUES (?1,?2,1.0,'mb')",
                          rusqlite::params![n, rec]).unwrap();
                if let Some(own) = own {
                    c.execute("INSERT INTO file_releases (audio_md5,release_mbid,source) VALUES (?1,?2,'cd:import')",
                              rusqlite::params![format!("m{n}"), own]).unwrap();
                }
            }
        }
        let lib = Library::open(&path).unwrap();
        let albums = |artist: Option<&str>| -> Vec<(String, String, Option<String>, i64, String)> {
            lib.browse_albums(&BrowseFilter { artist: artist.map(Into::into), ..Default::default() })
                .unwrap()
                .into_iter()
                .map(|g| (g.name, g.artist.unwrap_or_default(), g.year, g.passages, g.id.unwrap_or_default()))
                .collect()
        };
        let y = |s: &str| Some(s.to_string());
        assert_eq!(albums(None), vec![
            ("GH I & II".into(), "Billy Joel".into(), y("1985"), 3, "r:bj-au".into()),
            ("Greatest Hits".into(), "Heart".into(), y("1986"), 2, "r:gh-h86".into()),
            ("Greatest Hits".into(), "Heart".into(), y("1998"), 1, "r:gh-h98".into()),
            ("Greatest Hits".into(), "ZZ Top".into(), y("1992"), 1, "r:gh-zz".into()),
            ("Rubber Soul".into(), "The Beatles".into(), y("1965"), 2, "r:rs".into()),
            ("Woodstock".into(), "Various Artists".into(), y("1999"), 1, "r:w99".into()),
            ("Woodstock".into(), "Various Artists".into(), y("2009"), 1, "r:w09".into()),
            ("Ziggy".into(), "David Bowie".into(), None, 2, "n:Ziggy\u{1f}David Bowie".into()),
        ]);
        let in_order = |id: &str| -> Vec<i64> {
            lib.browse_tracks(&BrowseFilter { album_id: Some(id.into()), ..Default::default() })
                .unwrap().into_iter().map(|t| t.passage_id).collect()
        };
        assert_eq!(in_order("r:bj-au"), [9, 11, 10], "part by part, in folder order -- not 9, 10, 11 by number");
        assert_eq!(albums(Some("Heart")).iter().map(|a| a.4.as_str()).collect::<Vec<_>>(), ["r:gh-h86", "r:gh-h98"],
                   "an artist's albums are theirs alone");

        let opened = |f: BrowseFilter| -> Vec<i64> {
            let mut ids: Vec<i64> = lib.browse_tracks(&f).unwrap().into_iter().map(|t| t.passage_id).collect();
            ids.sort();
            ids
        };
        let by_id = |id: &str| opened(BrowseFilter { album_id: Some(id.into()), ..Default::default() });
        assert_eq!(by_id("r:gh-h86"), [3, 4], "one Greatest Hits, not all three");
        assert_eq!(by_id("n:Ziggy\u{1f}David Bowie"), [7, 8]);
        assert!(by_id("r:nothing").is_empty(), "an id that names nothing opens nothing, not everything");
        assert_eq!(opened(BrowseFilter { album_of: Some(6), ..Default::default() }), [5, 6],
                   "a track's own album, through the passage, is the whole of it");
        assert_eq!(opened(BrowseFilter { album: Some("Greatest Hits".into()), ..Default::default() }), [1, 2, 3, 4],
                   "by name, every album of that name, as before");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `[REQ-VIS-184]` Each album names one of its passages, for its front;
    /// an artist names none.
    #[test]
    fn an_album_names_a_passage_for_its_cover() {
        let dir = std::env::temp_dir().join(format!("lempi-albumart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lib.db");
        let _ = std::fs::remove_file(&path);
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            // The canonical schema alone: it carries `release_recordings.chosen`,
            // which Browse by Album orders by, since 2026-10-02.
            c.execute_batch(include_str!("../../../../sql/schema.sql")).unwrap();
            for (n, album) in [(1, "Detour"), (2, "Detour"), (3, "At Last")] {
                c.execute("INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen) \
                           VALUES (?1,?2,'/x.mp3',1,1.0,'mp3',1000,'t','t')", rusqlite::params![n, format!("m{n}")]).unwrap();
                c.execute("INSERT INTO passages (passage_id,file_id,kind,start_ms,end_ms,boundary_src) \
                           VALUES (?1,?1,'radio',0,1000,'x')", [n]).unwrap();
                c.execute("INSERT INTO file_tags (file_id,title,artist,album,scanned_at) VALUES (?1,'t','Cyndi Lauper',?2,0)",
                          rusqlite::params![n, album]).unwrap();
            }
        }
        let lib = Library::open(&path).unwrap();
        let albums: Vec<(String, Option<i64>)> = lib
            .browse_albums(&BrowseFilter { artist: Some("Cyndi Lauper".into()), ..Default::default() })
            .unwrap()
            .into_iter()
            .map(|g| (g.name, g.passage))
            .collect();
        assert_eq!(albums, vec![("At Last".into(), Some(3)), ("Detour".into(), Some(1))]);
        assert!(lib.browse_artists(&BrowseFilter::default()).unwrap().iter().all(|g| g.passage.is_none()));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `[REQ-VIS-182]` Shown by name, sorted by sort name, a missing sort name
    /// sorting by the name -- and the key sent along for the letter bar.
    #[test]
    fn artists_sort_by_sort_name_and_show_by_name() {
        let dir = std::env::temp_dir().join(format!("lempi-sortname-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lib.db");
        let _ = std::fs::remove_file(&path);
        {
            let c = rusqlite::Connection::open(&path).unwrap();
            c.execute_batch(include_str!("../../../../sql/schema.sql")).unwrap();
            for (n, (name, sort)) in [("Cyndi Lauper", None), ("The Cars", Some("Cars, The")),
                                       ("Bryan Adams", Some("Adams, Bryan"))].iter().enumerate() {
                let n = n as i64 + 1;
                c.execute("INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen) \
                           VALUES (?1,?2,'/x.mp3',1,1.0,'mp3',1000,'t','t')", rusqlite::params![n, format!("m{n}")]).unwrap();
                c.execute("INSERT INTO passages (passage_id,file_id,kind,start_ms,end_ms,boundary_src) \
                           VALUES (?1,?1,'radio',0,1000,'x')", [n]).unwrap();
                c.execute("INSERT INTO recordings (mbid,title,source) VALUES (?1,'t','mb')", [format!("r{n}")]).unwrap();
                c.execute("INSERT INTO passage_recordings (passage_id,mbid,weight,source) VALUES (?1,?2,1.0,'mb')",
                          rusqlite::params![n, format!("r{n}")]).unwrap();
                c.execute("INSERT INTO artists (mbid,name,sort_name,source) VALUES (?1,?2,?3,'mb')",
                          rusqlite::params![format!("a{n}"), name, sort]).unwrap();
                c.execute("INSERT INTO recording_artists (mbid,artist_mbid,weight,source) VALUES (?1,?2,1.0,'mb')",
                          rusqlite::params![format!("r{n}"), format!("a{n}")]).unwrap();
            }
        }
        let lib = Library::open(&path).unwrap();
        let got: Vec<(String, Option<String>)> = lib
            .browse_artists(&BrowseFilter::default())
            .unwrap()
            .into_iter()
            .map(|g| (g.name, g.sort))
            .collect();
        assert_eq!(got, vec![("Bryan Adams".into(), Some("Adams, Bryan".into())),
                             ("The Cars".into(), Some("Cars, The".into())),
                             ("Cyndi Lauper".into(), Some("Cyndi Lauper".into()))]);
        let found = lib.browse_artists(&BrowseFilter { q: Some("Adams".into()), ..Default::default() }).unwrap();
        assert_eq!(found.len(), 1, "a search by either finds it");
        std::fs::remove_dir_all(&dir).ok();
    }
}
