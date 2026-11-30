//! Similar-song values `[SPEC-SSD-010]`, kept current at each Director build.
//!
//! A recording the listener left a value unset on is weighed on the mean of
//! that value over the five recordings nearest it by flavor that have all
//! three set (`NearestRule::SIMILAR`), rather than on the constants. The values
//! are stored in `listener_derived_tunings`, apart from the listener's own, and
//! the Director reads them at load.
//!
//! **Nothing is derived until the listener asks** `[SPEC-SSD-020]`: a recompute
//! by hand, which needs [`SIMILAR_MIN_HAND_RATED`] recordings rated by hand.
//! After one, each build derives the recordings that arrived since, while
//! there are still that many; a recording that arrives while there are fewer
//! is pinned to the defaults until the next recompute `[SPEC-SSD-040]`.
//!
//! This runs on the rebuild thread, after the Director is built and before it
//! is handed over, so a build never plays on values it has not yet stored.

use std::path::Path;
use std::time::Instant;

use crate::db::PlayerStore;
use crate::director::library::{Director, NearestRule, SIMILAR_K, SIMILAR_MIN_HAND_RATED};

/// Whether a recompute by hand may run now, and why not when it may not:
/// what the Settings button shows `[SPEC-SSD-060]`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Status {
    pub hand_rated: usize,
    pub needed: usize,
    pub available: bool,
    /// When the last recompute ran, or `None` if none has.
    pub recomputed_at: Option<String>,
    /// How many recordings hold similar-song values now.
    pub derived: usize,
    /// How many are pinned to the defaults until the next recompute.
    pub pinned: usize,
    /// A sentence for the page: why the button is disabled, or what it does.
    pub explain: String,
}

/// What [`status`] reads, from the listener half.
pub fn status(store: &PlayerStore) -> Status {
    let hand_rated = store.hand_rated_recordings();
    let available = hand_rated >= SIMILAR_MIN_HAND_RATED;
    let (derived, pinned) = store.similar_counts(&NearestRule::SIMILAR.tag(SIMILAR_K));
    let recomputed_at = store.similar_recomputed_at();
    let explain = if available {
        format!(
            "Gives every song you have not rated by hand the average of the five most similar \
             songs you have rated ({hand_rated} rated). Songs you rated keep your values."
        )
    } else {
        format!(
            "Available once {SIMILAR_MIN_HAND_RATED} songs have preferences set by hand; \
             {hand_rated} so far. Until then, unrated songs use the defaults."
        )
    };
    Status { hand_rated, needed: SIMILAR_MIN_HAND_RATED, available, recomputed_at, derived, pinned, explain }
}

/// After a build: recompute everything when `recompute` asks and the listener
/// has rated enough; otherwise, once a recompute has run, give the recordings
/// new since then their values -- or, below the threshold, pin them to the
/// defaults. Every outcome is logged, a refusal included `[CLAUDE.md §5]`.
pub fn after_build(dir: &mut Director, db: &Path, library: &Path, recompute: bool) {
    let rated = dir.hand_rated_recordings();
    let enough = rated >= SIMILAR_MIN_HAND_RATED;
    let rule = NearestRule::SIMILAR;
    let tag = rule.tag(SIMILAR_K);
    let began = Instant::now();
    let store = match PlayerStore::open_split(db, library) {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("similar-song values: cannot open the listener to store them, so none change: {e:?} [SPEC-SSD-030]");
            return;
        }
    };

    if recompute {
        if !enough {
            tracing::warn!(
                "similar-song values: recompute refused, {rated} recording(s) rated by hand and {SIMILAR_MIN_HAND_RATED} are needed [SPEC-SSD-020]"
            );
            return;
        }
        let found = dir.nearest_tuned(SIMILAR_K, rule);
        match store.save_similar_tunings(&found.derived, &tag, true) {
            Ok(n) => tracing::info!(
                "similar-song values: recomputed {n} recording(s) from the nearest of {} rated by hand, in {} ms; \
                 {} without flavor keep the defaults [SPEC-SSD-020]",
                found.sources,
                began.elapsed().as_millis(),
                found.no_flavor
            ),
            Err(e) => tracing::warn!(
                "similar-song values: recomputed and could not store them ({e:?}); this build uses them, the next will not [SPEC-SSD-030]"
            ),
        }
        dir.set_derived_tunings(found.derived.into_iter().map(|n| (n.mbid, n.tuning)).collect());
        return;
    }

    // Before the first recompute nothing is derived on its own: the defaults
    // stand, as they did, until the listener asks.
    if store.similar_recomputed_at().is_none() {
        return;
    }
    if enough {
        let found = dir.nearest_tuned_missing(SIMILAR_K, rule);
        if found.derived.is_empty() {
            return;
        }
        match store.save_similar_tunings(&found.derived, &tag, false) {
            Ok(n) => tracing::info!(
                "similar-song values: {n} new recording(s) given values in {} ms [SPEC-SSD-040]",
                began.elapsed().as_millis()
            ),
            Err(e) => tracing::warn!("similar-song values: could not store {} new ({e:?}) [SPEC-SSD-030]", found.derived.len()),
        }
        dir.add_derived_tunings(found.derived.into_iter().map(|n| (n.mbid, n.tuning)));
    } else {
        let new = dir.unassigned();
        if new.is_empty() {
            return;
        }
        match store.pin_to_defaults(&new) {
            Ok(n) => tracing::info!(
                "similar-song values: {n} new recording(s) keep the defaults until the next recompute, \
                 {rated} rated by hand of {SIMILAR_MIN_HAND_RATED} needed [SPEC-SSD-040]"
            ),
            Err(e) => tracing::warn!("similar-song values: could not pin {} new to the defaults ({e:?}) [SPEC-SSD-040]", new.len()),
        }
        dir.add_assigned(new);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Library;

    /// `n` radio passages `1..=n`, each its own recording `r{i}` and artist
    /// `a{i}`, spread along one characteristic so neighbours are by number.
    fn library(name: &str, n: i64) -> std::path::PathBuf {
        let tmp = std::env::temp_dir().join(format!("lempi-similar-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let c = rusqlite::Connection::open(&tmp).unwrap();
        c.execute_batch(
            "CREATE TABLE files (file_id INTEGER PRIMARY KEY, path TEXT NOT NULL,
                                 duration_ms INTEGER, audio_md5 TEXT);
             CREATE TABLE passages (passage_id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL,
                 kind TEXT NOT NULL, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL,
                 lead_in_ms INTEGER, lead_out_ms INTEGER, gain_db REAL);
             CREATE TABLE passage_recordings (passage_id INTEGER, mbid TEXT, weight REAL DEFAULT 1.0);
             CREATE TABLE recording_artists (mbid TEXT, artist_mbid TEXT);
             CREATE TABLE recording_relations (mbid TEXT, related_mbid TEXT, strength REAL);
             CREATE TABLE works (mbid TEXT PRIMARY KEY, title TEXT);
             CREATE TABLE recording_works (mbid TEXT, work_mbid TEXT);
             CREATE TABLE listener_settings (id INTEGER PRIMARY KEY,
                 artist_time_scale REAL, recording_time_scale REAL, updated_at TEXT);
             CREATE TABLE listener_occasions (characteristic TEXT, class TEXT, interp TEXT);
             CREATE TABLE listener_occasion_points (characteristic TEXT, class TEXT,
                 month INTEGER, day INTEGER, multiplier REAL);
             CREATE TABLE flavor (subject_kind TEXT, subject_id TEXT, characteristic TEXT,
                 class TEXT, value REAL, source TEXT, accuracy REAL);
             INSERT INTO files (file_id, path, duration_ms) VALUES (1, '/m/a.mp3', 600000);
             ALTER TABLE passages ADD COLUMN fade_in_ms INTEGER NOT NULL DEFAULT 20;
             ALTER TABLE passages ADD COLUMN fade_out_ms INTEGER NOT NULL DEFAULT 20;
             ALTER TABLE passages ADD COLUMN fade_in_curve TEXT NOT NULL DEFAULT 'exponential';
             ALTER TABLE passages ADD COLUMN fade_out_curve TEXT NOT NULL DEFAULT 'exponential';",
        )
        .unwrap();
        crate::test_catalogue::give_uids(&c);
        drop(c);
        // The listener's own tables, as the player makes them.
        drop(PlayerStore::open(&tmp).unwrap());
        for i in 1..=n {
            add(&tmp, i);
        }
        tmp
    }

    /// Import passage `i`: its recording, artist and flavor.
    fn add(db: &Path, i: i64) {
        let c = rusqlite::Connection::open(db).unwrap();
        let r = format!("r{i}");
        c.execute("INSERT INTO passages (passage_id, file_id, kind, start_ms, end_ms, lead_in_ms, lead_out_ms, gain_db)
                   VALUES (?1, 1, 'radio', 0, 180000, 0, 0, 0.0)", [i]).unwrap();
        c.execute("INSERT INTO passage_recordings VALUES (?1, ?2, 1.0)", rusqlite::params![i, r]).unwrap();
        c.execute("INSERT INTO recording_artists VALUES (?1, ?2)", rusqlite::params![r, format!("a{i}")]).unwrap();
        let v = i as f64 / 100.0;
        for (class, val) in [("hi", v), ("lo", 1.0 - v)] {
            c.execute("INSERT INTO flavor VALUES ('recording', ?1, 'x', ?2, ?3, 'test', NULL)",
                      rusqlite::params![r, class, val]).unwrap();
        }
    }

    fn rate(db: &Path, range: std::ops::RangeInclusive<i64>) {
        let store = PlayerStore::open(db).unwrap();
        for i in range {
            store.set_preference("recording", &format!("r{i}"), Some(2.0), Some(3.0), Some(0.5)).unwrap();
        }
    }

    fn build(db: &Path, recompute: bool) -> Director {
        let mut d = Library::open_split(db, db).unwrap().director().unwrap();
        after_build(&mut d, db, db, recompute);
        d
    }

    fn rows(db: &Path) -> (usize, usize) {
        PlayerStore::open(db).unwrap().similar_counts(&NearestRule::SIMILAR.tag(SIMILAR_K))
    }

    /// The whole policy, in the order a library lives it `[SPEC-SSD-020]`,
    /// `[SPEC-SSD-040]`.
    #[test]
    fn nothing_is_derived_until_a_recompute_and_fifty_rated() {
        let db = library("policy", 58);
        rate(&db, 1..=10);

        let d = build(&db, false);
        assert_eq!((d.derived_count(), rows(&db)), (0, (0, 0)), "nothing before a recompute");
        let d = build(&db, true);
        assert_eq!(d.derived_count(), 0, "refused: 10 rated of 50");
        assert!(PlayerStore::open(&db).unwrap().similar_recomputed_at().is_none());
        assert!(!status(&PlayerStore::open(&db).unwrap()).available);

        rate(&db, 11..=50);
        assert!(build(&db, false).derived_count() == 0, "50 rated, still nothing until asked");
        assert!(status(&PlayerStore::open(&db).unwrap()).available);
        let d = build(&db, true);
        assert_eq!(d.derived_count(), 8, "r51..r58");
        assert_eq!(rows(&db), (8, 0));
        assert!(PlayerStore::open(&db).unwrap().similar_recomputed_at().is_some());
        let (rated, _, t) = d.hand_tuning(58).unwrap();
        assert!(!rated, "derived is never hand rated");
        assert_eq!(Some(t), d.derived_tuning("r58"));

        // An import after the recompute gets its values at the next build.
        add(&db, 59);
        let d = build(&db, false);
        assert_eq!((d.derived_count(), rows(&db)), (9, (9, 0)));
        // A later build reads them, and derives nothing again.
        let d = Library::open_split(&db, &db).unwrap().director().unwrap();
        assert_eq!(d.derived_count(), 9);

        // Below fifty, an import is pinned to the defaults until a recompute.
        rusqlite::Connection::open(&db).unwrap()
            .execute("DELETE FROM listener_preferences WHERE subject_id IN ('r1','r2')", []).unwrap();
        add(&db, 60);
        let d = build(&db, false);
        assert_eq!(rows(&db), (9, 3), "r60, and r1 and r2 now unrated");
        assert_eq!(d.hand_tuning(60).unwrap().2, crate::director::frequency::Tuning::recording_defaults());
        rate(&db, 1..=2);
        let d = build(&db, false);
        assert_eq!(d.derived_tuning("r60"), None, "pinned stays pinned with fifty again");
        let d = build(&db, true);
        assert_eq!((d.derived_count(), rows(&db)), (10, (10, 0)), "until the next recompute");
        let _ = std::fs::remove_file(&db);
    }
}
