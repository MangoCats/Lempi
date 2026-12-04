//! Files the hub no longer sends to phones, taken off this one `[SPEC-PHF-060]`.
//!
//! The hub keeps, per file, whether it goes to phones `[SPEC-PHF-010]`, and
//! hands a phone the list of those that do not. Two steps here, with the
//! phone's own deletion between them:
//!
//! * [`held`] -- which of those files this catalogue holds, and where, for the
//!   app to say how many and how much before a person says yes. Read-only.
//! * [`forget_gone`] -- once the app has deleted them, their rows. **Only a file
//!   that is gone from its folder is forgotten**: one the phone would not let
//!   the app delete is still there and still playable, so its rows stay. The
//!   folder is the guard, as in `found::retire_deleted`: a card taken out makes
//!   every file on it look deleted, and those must survive until it is back.
//!
//! What is removed is the file's own rows -- its passages, their credits and
//! checks, its tags, release and art. Its recordings and releases stay, since
//! other files may share them, and its plays stay in the listener as history.
#![deny(clippy::print_stdout, clippy::print_stderr)]

use std::collections::BTreeSet;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};

/// A file the hub no longer sends, held here.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub audio_md5: String,
    pub path: String,
    pub size_bytes: u64,
    pub title: Option<String>,
    pub artist: Option<String>,
}

/// What [`forget_gone`] did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Forgotten {
    /// Gone from storage, and now from the catalogue: what the hub is told.
    pub forgotten: Vec<String>,
    /// Still where the catalogue says: left catalogued, and playable.
    pub still_there: Vec<String>,
    /// Gone, but so is its folder: left catalogued until it can be told apart
    /// from a card taken out.
    pub folder_gone: Vec<String>,
}

fn wanted(md5s: &[String]) -> BTreeSet<String> {
    md5s.iter().map(|m| m.trim().to_ascii_lowercase()).filter(|m| !m.is_empty()).collect()
}

/// The files in `md5s` that this catalogue holds, by path.
pub fn held(db: &Connection, md5s: &[String]) -> Result<Vec<Held>, String> {
    let mut q = db
        .prepare(
            "SELECT f.path, f.size_bytes, \
                    (SELECT r.title FROM passages p JOIN passage_recordings pr ON pr.passage_id = p.passage_id \
                     JOIN recordings r ON r.mbid = pr.mbid WHERE p.file_id = f.file_id ORDER BY p.start_ms LIMIT 1), \
                    t.title, t.artist \
             FROM files f LEFT JOIN file_tags t ON t.file_id = f.file_id WHERE f.audio_md5 = ?1",
        )
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for md5 in wanted(md5s) {
        let row = q
            .query_row(params![md5], |r| {
                Ok(Held {
                    audio_md5: md5.clone(),
                    path: r.get(0)?,
                    size_bytes: r.get::<_, i64>(1)?.max(0) as u64,
                    title: r.get::<_, Option<String>>(2)?.or(r.get(3)?),
                    artist: r.get(4)?,
                })
            })
            .optional()
            .map_err(|e| e.to_string())?;
        out.extend(row);
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// Forget each file in `md5s` that is gone from its folder `[SPEC-PHF-060]`.
pub fn forget_gone(db: &mut Connection, md5s: &[String]) -> Result<Forgotten, String> {
    let mut out = Forgotten::default();
    let tx = db.transaction().map_err(|e| e.to_string())?;
    for md5 in wanted(md5s) {
        let row: Option<(i64, String)> = tx
            .query_row("SELECT file_id, path FROM files WHERE audio_md5 = ?1", params![md5], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()
            .map_err(|e| e.to_string())?;
        let Some((id, path)) = row else { continue };
        let p = Path::new(&path);
        if p.exists() {
            out.still_there.push(md5);
            continue;
        }
        if !p.parent().is_some_and(|d| d.is_dir()) {
            out.folder_gone.push(md5);
            continue;
        }
        // Tables an older catalogue may lack are let pass; the file's own
        // three are not.
        for sql in [
            "DELETE FROM passage_recordings WHERE passage_id IN (SELECT passage_id FROM passages WHERE file_id = ?1)",
            "DELETE FROM id_checks WHERE passage_id IN (SELECT passage_id FROM passages WHERE file_id = ?1)",
            "DELETE FROM file_tags WHERE file_id = ?1",
        ] {
            let _ = tx.execute(sql, params![id]);
        }
        for sql in ["DELETE FROM file_releases WHERE audio_md5 = ?1", "DELETE FROM file_art WHERE audio_md5 = ?1"] {
            let _ = tx.execute(sql, params![md5]);
        }
        tx.execute("DELETE FROM passages WHERE file_id = ?1", params![id]).map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM files WHERE file_id = ?1", params![id]).map_err(|e| e.to_string())?;
        tracing::info!("phone files: forgot {path}, removed as the hub no longer sends it [SPEC-PHF-060]");
        out.forgotten.push(md5);
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalogue(dir: &Path) -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(include_str!("../../sql/schema.sql")).unwrap();
        for (i, (md5, name)) in [("a".repeat(32), "a.mp3"), ("b".repeat(32), "b.mp3"), ("c".repeat(32), "c.mp3")]
            .iter()
            .enumerate()
        {
            let id = i as i64 + 1;
            let path = dir.join(name);
            std::fs::write(&path, b"audio").unwrap();
            c.execute(
                "INSERT INTO files (file_id, audio_md5, path, size_bytes, mtime, format, duration_ms, first_seen, last_seen) \
                 VALUES (?1, ?2, ?3, 5, 0, 'mp3', 1000, 't', 't')",
                params![id, md5, path.to_string_lossy()],
            )
            .unwrap();
            c.execute(
                "INSERT INTO passages (passage_id, file_id, kind, start_ms, end_ms, boundary_src) \
                 VALUES (?1, ?1, 'radio', 0, 1000, 'x')",
                params![id],
            )
            .unwrap();
            c.execute("INSERT INTO recordings (mbid, title, source) VALUES (?1, ?2, 'x')", params![format!("r{id}"), name])
                .unwrap();
            c.execute(
                "INSERT INTO passage_recordings (passage_id, mbid, weight, source) VALUES (?1, ?2, 1.0, 'x')",
                params![id, format!("r{id}")],
            )
            .unwrap();
            c.execute(
                "INSERT INTO file_releases (audio_md5, release_mbid, source) VALUES (?1, 'rel', 'x')",
                params![md5],
            )
            .unwrap();
        }
        c
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("lempi-phone-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_files_held_are_found_by_their_md5_and_the_rest_ignored() {
        let d = scratch("held");
        let c = catalogue(&d);
        let h = held(&c, &["B".repeat(32), "a".repeat(32), "e".repeat(32), String::new()]).unwrap();
        assert_eq!(h.iter().map(|x| x.audio_md5.clone()).collect::<Vec<_>>(), ["a".repeat(32), "b".repeat(32)]);
        assert_eq!(h[0].title.as_deref(), Some("a.mp3"), "named by its recording");
        assert_eq!(h[1].size_bytes, 5);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_a_file_gone_from_its_folder_is_forgotten() {
        let d = scratch("forget");
        let mut c = catalogue(&d);
        std::fs::remove_file(d.join("a.mp3")).unwrap();
        let out = forget_gone(&mut c, &["a".repeat(32), "b".repeat(32), "e".repeat(32)]).unwrap();
        assert_eq!(out.forgotten, ["a".repeat(32)]);
        assert_eq!(out.still_there, ["b".repeat(32)], "a file the phone kept stays catalogued");
        let count = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT count(*) FROM files"), 2);
        assert_eq!(count("SELECT count(*) FROM passages WHERE file_id = 1"), 0);
        assert_eq!(count("SELECT count(*) FROM passage_recordings WHERE passage_id = 1"), 0);
        assert_eq!(count(&format!("SELECT count(*) FROM file_releases WHERE audio_md5 = '{}'", "a".repeat(32))), 0);
        assert_eq!(count("SELECT count(*) FROM recordings"), 3, "recordings stay: other files may share them");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_whose_folder_is_gone_is_kept_as_a_card_taken_out_would_be() {
        let d = scratch("card");
        let mut c = catalogue(&d);
        let _ = std::fs::remove_dir_all(&d);
        let out = forget_gone(&mut c, &["c".repeat(32)]).unwrap();
        assert!(out.forgotten.is_empty());
        assert_eq!(out.folder_gone, ["c".repeat(32)]);
        assert_eq!(c.query_row("SELECT count(*) FROM files", [], |r| r.get::<_, i64>(0)).unwrap(), 3);
    }
}
