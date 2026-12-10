//! Receive a derived-data bundle from Vipunen `[SPEC014]`, `[SPEC-SUI-130]`.
//!
//! Lempi's half of one feature whose other half is Vipunen's exporter. They are
//! in different languages under different licences — this is MIT and stays MIT,
//! since MIT may be incorporated into an AGPL work and not the reverse
//! `[GDE-ARC-018]` — and they meet only at the payload schema, which is
//! therefore the only thing keeping them in agreement.
//!
//! **This is what makes `[REQ-PORT-100]` true rather than intended:** a Lempi
//! with no Vipunen, receiving flavor and segmentation it could never compute,
//! because the extractor is x86-only `[SPEC-SA-018]`.
//!
//! Two independent axes, and conflating them would be the mistake
//! `[SPEC-PL-075]` names:
//!
//! * **Acceptance** is per bundle and all-or-nothing. An incompatible payload
//!   leaves the library byte-identical.
//! * **Arrival** is per encoding and partial by nature. Audio that has not
//!   turned up is a transfer gap, not a schema disagreement, and audio that
//!   hashes wrong is `corrupt` rather than `unknown` `[SPEC-RLK-055]`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

/// Retains the payload as it arrived `[SPEC-SUI-165]`.
///
/// Fields this version cannot interpret are **not discarded**: the bundle
/// crossed a link measured in hours, and a later Lempi that understands them
/// must not have to ask for them again. Measured at 1.27 KB per track
/// compressed `[SPEC-PL-090]`, so retaining the whole library's payload costs
/// about 10 MB against a gigabyte-scale database.
const DDL: &str = "
CREATE TABLE IF NOT EXISTS imported_payloads (
    import_id       INTEGER PRIMARY KEY,
    payload_version INTEGER NOT NULL,
    generator       TEXT,
    encodings       INTEGER NOT NULL,
    body            TEXT NOT NULL,
    imported_at     TEXT NOT NULL
);
-- The words a bundle carries `[SPEC-LYR-025]`. The same shape
-- `tools/import_lyrics.py` creates on Vipunen's side, and created here for
-- the same reason: a receiver that has never been sent any has no table.
CREATE TABLE IF NOT EXISTS lyrics (
    mbid       TEXT PRIMARY KEY,
    text       TEXT NOT NULL,
    source     TEXT NOT NULL,
    fetched_at TEXT NOT NULL
);
-- Who a recording is by `[SPEC-PL-054]`, in `sql/schema.sql`'s shape. Every
-- speaker's library has them, from a star sync; a phone's may not.
CREATE TABLE IF NOT EXISTS artists (
    mbid       TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    sort_name  TEXT,
    source     TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS recording_artists (
    mbid         TEXT NOT NULL REFERENCES recordings(mbid) ON DELETE CASCADE,
    artist_mbid  TEXT NOT NULL REFERENCES artists(mbid),
    weight       REAL NOT NULL DEFAULT 1.0,
    source       TEXT NOT NULL,
    PRIMARY KEY (mbid, artist_mbid)
) WITHOUT ROWID;
-- The release each file was taken from `[SPEC-SC-125]`, as sql/schema.sql has it.
CREATE TABLE IF NOT EXISTS file_releases (
    audio_md5     TEXT PRIMARY KEY,
    release_mbid  TEXT NOT NULL,
    source        TEXT NOT NULL,
    decided_at    TEXT
)";

/// What became of one encoding `[SPEC-PL-075]`.
#[derive(Debug, PartialEq)]
pub enum Landed {
    /// Rows created, path bound, audio verified against the payload's hash.
    Imported,
    /// Already held, by `audio_md5`. A resend is ordinary `[SPEC-SUI-180]`.
    Already,
    /// The payload describes it; the audio is not here yet.
    AwaitingAudio { at: String },
    /// Audio is here and hashes to something else. A failed transfer, never a
    /// discovery `[SPEC-RLK-055]`.
    Corrupt { expected: String, found: String },
    /// Audio is here and nothing on this host can check it: the payload
    /// carries no byte hash and the host passed no hasher to recompute
    /// `audio_md5`.
    /// Not written -- unverified is not trusted `[REQ-AND-230]` -- and not
    /// called corrupt, since nothing was found to disagree.
    Unverifiable { why: String },
}

/// Recomputes `audio_md5` from a file: the host's -- every host's, a phone's
/// included, since 2026-09-27 `[REQ-AND-270]` -- or absent where a caller
/// passes none.
type Md5Hasher = crate::relink::Hasher;

/// The SHA-256 of a file's bytes, lower-case hex `[SPEC-PL-087]`.
///
/// Of the bytes, not the audio: unlike `audio_md5` it changes when a tag is
/// rewritten, which is right for its one job -- proving the file that arrived
/// is the file that was sent -- and wrong for identity, which stays
/// `audio_md5`'s.
pub fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::Digest;
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Debug, Default)]
pub struct Report {
    /// Non-empty means the whole bundle was refused and nothing was written.
    pub refused: Vec<String>,
    pub outcomes: Vec<(String, Landed)>,
    /// Flavor values left alone because the receiver's own outrank the
    /// payload's `[SPEC-DF-070]`.
    pub kept_local: usize,
    pub rows_written: usize,
    /// Files held under a retired key, re-keyed to its successor
    /// `[SPEC-PL-097]`.
    pub rekeyed: usize,
    /// Passages already here whose hold the payload changed `[SPEC-HOLD-080]`
    /// -- on a dry run, the ones it would.
    pub holds_set: usize,
    /// Holds the payload carried for a passage this library has no passage of
    /// that exact span for: left alone, not guessed at.
    pub holds_unmatched: usize,
    /// Artist credits added to recordings `[SPEC-PL-054]`.
    pub credits: usize,
    /// Sort names filled on artists already here that had none `[REQ-VIS-182]`.
    pub sort_names: usize,
    /// Files whose release -- the disc or album they were taken from -- was
    /// recorded or changed `[SPEC-SC-125]`.
    pub file_releases: usize,
    /// Passages already here whose recordings the payload changed `[SPEC-PL-108]`
    /// -- on a dry run, the ones it would.
    pub passage_credits_set: usize,
    /// Held files, by `audio_md5`, with a passage the payload credits and this
    /// library has no passage of that exact span for: a boundary moved where
    /// the bundle was made. Left alone, not guessed at, and named so that what
    /// sent the bundle need not take the file as delivered `[SPEC-PL-109]`.
    pub passage_credits_unmatched: Vec<String>,
    /// Files, by `audio_md5`, with a passage without a uid once this import is
    /// done: written so by a bundle made from a catalogue before Stage A, or held
    /// so and not filled by this one `[IMPL-UID-061]`. Named, not only counted.
    pub passages_without_uid: Vec<String>,
    /// Passages already here, without a uid, given the one the payload sends
    /// for them `[IMPL-UID-061]` -- on a dry run, the ones it would be.
    pub uids_filled: usize,
    /// Passages already here, found by their uid, whose timing the payload
    /// changed `[SPEC-PL-111]` -- on a dry run, the ones it would.
    pub timings_set: usize,
    /// Held files, by `audio_md5`, with a passage whose uid the payload sends
    /// but whose timing could not be taken: another passage here at that span,
    /// or the uid here on another file or kind. Left alone, and named.
    pub timings_blocked: Vec<String>,
}

impl Report {
    pub fn count(&self, f: impl Fn(&Landed) -> bool) -> usize {
        self.outcomes.iter().filter(|(_, o)| f(o)).count()
    }
}

// ---------------------------------------------------------------- accept ---

fn req(o: &Value, k: &str) -> bool {
    !matches!(o.get(k), None | Some(Value::Null))
}

/// Everything that makes this payload unacceptable. Empty means import it.
///
/// **Not a version comparison** `[SPEC-PL-065]`. A *newer* payload that dropped
/// a required field is incompatible and an older one may be perfectly usable,
/// so `payload_version` is recorded and never consulted for acceptance. The
/// required set is read off SPEC008's `NOT NULL` constraints `[SPEC-PL-060]`,
/// which is what makes it normative rather than a description.
pub fn unacceptable(doc: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let empty = Vec::new();
    let encodings = doc.get("encodings").and_then(|v| v.as_array()).unwrap_or(&empty);
    let recordings = doc.get("recordings").and_then(|v| v.as_array()).unwrap_or(&empty);
    if encodings.is_empty() {
        out.push("payload carries no encodings".into());
    }

    let mut seen_md5: HashMap<&str, &Value> = HashMap::new();
    for e in encodings {
        let md5 = e.get("audio_md5").and_then(|v| v.as_str()).unwrap_or("<none>");
        for k in ["audio_md5", "bundle_path", "format", "duration_ms"] {
            if !req(e, k) {
                out.push(format!("{md5}: missing encoding.{k}"));
            }
        }
        // Present is not the same as usable. `req` only asks whether the key
        // exists, so a string or a float passed acceptance and then landed as
        // **zero** — and a zero duration is not a small error, it is a length
        // against which every play/skip judgement is meaningless
        // `[SPEC-MPD-092]`. Reject it here rather than default it later.
        if req(e, "duration_ms") && num(e, "duration_ms").is_none_or(|d| d <= 0) {
            out.push(format!("{md5}: encoding.duration_ms is not a positive integer"));
        }
        // Optional -- a sender older than `[SPEC-PL-087]` omits it -- but a
        // value that is there and unusable would pass every file as corrupt
        // at the far end of the transfer, so it is refused here instead.
        if req(e, "sha256") && !e["sha256"].as_str().is_some_and(is_sha256_hex) {
            out.push(format!("{md5}: encoding.sha256 is not 64 lower-case hex digits"));
        }
        // A payload disagreeing with ITSELF. `[SPEC-DF-070]` ranks a payload
        // against the receiver, by provenance then recency; nothing ranks it
        // against itself, so two entries for one key have equal claim and
        // choosing either would be a guess recorded as a fact.
        if let Some(prev) = seen_md5.insert(md5, e) {
            if prev != e {
                out.push(format!("encoding {md5}: two entries, and they differ"));
            }
        }
        let passages = e.get("passages").and_then(|v| v.as_array()).unwrap_or(&empty);
        if passages.is_empty() {
            out.push(format!("{md5}: no passages"));
        }
        for p in passages {
            for k in ["kind", "start_ms", "end_ms", "boundary_src"] {
                if !req(p, k) {
                    out.push(format!("{md5}: missing passage.{k}"));
                }
            }
            // A row SQLite would refuse is not a value to reconcile, and
            // finding that out at INSERT time means finding it out half way.
            let (s, x) = (num(p, "start_ms"), num(p, "end_ms"));
            if let (Some(s), Some(x)) = (s, x) {
                if x <= s {
                    out.push(format!("{md5}: passage end_ms {x} <= start_ms {s}"));
                }
            }
            for c in p.get("recordings").and_then(|v| v.as_array()).unwrap_or(&empty) {
                for k in ["mbid", "weight", "source"] {
                    if !req(c, k) {
                        out.push(format!("{md5}: missing credit.{k}"));
                    }
                }
            }
        }
    }

    let mut seen_mbid: HashMap<&str, &Value> = HashMap::new();
    for r in recordings {
        let mbid = r.get("mbid").and_then(|v| v.as_str()).unwrap_or("<none>");
        for k in ["mbid", "title", "source"] {
            if !req(r, k) {
                out.push(format!("{mbid}: missing recording.{k}"));
            }
        }
        if let Some(prev) = seen_mbid.insert(mbid, r) {
            if prev != r {
                out.push(format!("recording {mbid}: two entries, and they differ"));
            }
        }
        let mut seen_flavor: Vec<(String, String)> = Vec::new();
        for f in r.get("flavor").and_then(|v| v.as_array()).unwrap_or(&empty) {
            for k in ["characteristic", "class", "value", "source"] {
                if !req(f, k) {
                    out.push(format!("{mbid}: missing flavor.{k}"));
                }
            }
            let key = (str_of(f, "characteristic"), str_of(f, "class"));
            if seen_flavor.contains(&key) {
                out.push(format!("{mbid}: flavor {}/{} appears twice", key.0, key.1));
            }
            seen_flavor.push(key);
            if let Some(v) = f.get("value").and_then(|v| v.as_f64()) {
                if !(0.0..=1.0).contains(&v) {
                    out.push(format!("{mbid}: flavor value {v} outside 0..1"));
                }
            }
        }
        // Optional as a whole; present means a whole row `[SPEC-LYR-025]`.
        if let Some(w) = r.get("lyrics").filter(|w| !w.is_null()) {
            for k in ["text", "source", "fetched_at"] {
                if !req(w, k) {
                    out.push(format!("{mbid}: missing lyrics.{k}"));
                }
            }
        }
    }
    out
}

fn num(o: &Value, k: &str) -> Option<i64> {
    o.get(k).and_then(|v| v.as_i64())
}
fn str_of(o: &Value, k: &str) -> String {
    o.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string()
}

/// A fade field with the schema's own fallback `[SPEC-SC-046]`, for a sender
/// too old to have carried `fade_in_ms`/`fade_out_ms` at all. Unlike `num`,
/// this never yields `None`: `passages.fade_in_ms`/`fade_out_ms` are `NOT
/// NULL DEFAULT 20`, so there is no absent state to preserve, only a value a
/// bare INSERT omitting the column would have produced anyway.
fn fade_ms(o: &Value, k: &str) -> i64 {
    num(o, k).unwrap_or(20)
}

/// `fade_in_curve`/`fade_out_curve` with the same fallback, `'exponential'`.
fn fade_curve<'a>(o: &'a Value, k: &str) -> &'a str {
    o.get(k).and_then(|v| v.as_str()).unwrap_or("exponential")
}

// ---------------------------------------------------------------- import ---

/// `[SPEC-PL-097]`, `[SPEC-RLK-155]`: the retired keys a payload carries,
/// applied here before anything else looks a key up. A file this library
/// holds under an old key is the same file under the new one, so the value is
/// rewritten in every table keyed by it, in one transaction, and the pair
/// recorded in this library's own `audio_md5_aliases`. A key is rewritten only
/// where the old one is held and the new one is not: both held would be two
/// rows for one file, which is a person's to look at, and is left alone and
/// logged. Idempotent -- a second payload carrying the same pairs finds nothing
/// left to do. Returns how many files were re-keyed.
fn apply_aliases(db: &mut Connection, doc: &Value) -> Result<usize, String> {
    let Some(list) = doc.get("aliases").and_then(|v| v.as_array()) else {
        return Ok(0);
    };
    let pairs: Vec<(String, String, String)> = list
        .iter()
        .filter_map(|a| {
            let (old, new) = (a.get("old")?.as_str()?, a.get("new")?.as_str()?);
            let g = a.get("generator").and_then(|v| v.as_str()).unwrap_or("");
            (!old.is_empty() && !new.is_empty() && old != new).then(|| (old.into(), new.into(), g.into()))
        })
        .collect();
    if pairs.is_empty() {
        return Ok(0);
    }
    let tx = db.transaction().map_err(|e| e.to_string())?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS audio_md5_aliases (old_md5 TEXT PRIMARY KEY, new_md5 TEXT NOT NULL, \
         generator TEXT NOT NULL, rekeyed_at TEXT NOT NULL)",
    )
    .map_err(|e| e.to_string())?;
    let tables: Vec<String> = {
        let mut q = tx
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name <> 'audio_md5_aliases'")
            .map_err(|e| e.to_string())?;
        let names: Vec<String> =
            q.query_map([], |r| r.get(0)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
        names
            .into_iter()
            .filter(|t| {
                tx.prepare(&format!("SELECT audio_md5 FROM \"{t}\" LIMIT 0")).is_ok()
            })
            .collect()
    };
    let held = |k: &str| -> Result<bool, String> {
        tx.query_row("SELECT 1 FROM files WHERE audio_md5 = ?1", params![k], |_| Ok(()))
            .optional()
            .map(|r| r.is_some())
            .map_err(|e| e.to_string())
    };
    let now = now_iso();
    let mut n = 0;
    for (old, new, generator) in &pairs {
        if !held(old)? {
            continue;
        }
        if held(new)? {
            tracing::warn!("aliases: both {old} and its successor {new} are held; left as they are");
            continue;
        }
        for t in &tables {
            // `files` is checked above and cannot collide. A cache keyed by
            // (audio_md5, ...) could already hold a row under the new key;
            // that row wins, and the old one goes.
            tx.execute(&format!("UPDATE OR IGNORE \"{t}\" SET audio_md5 = ?1 WHERE audio_md5 = ?2"), params![new, old])
                .map_err(|e| format!("re-keying {t}: {e}"))?;
            tx.execute(&format!("DELETE FROM \"{t}\" WHERE audio_md5 = ?1"), params![old])
                .map_err(|e| format!("re-keying {t}: {e}"))?;
        }
        tx.execute(
            "INSERT OR REPLACE INTO audio_md5_aliases VALUES (?1, ?2, ?3, ?4)",
            params![old, new, generator, now],
        )
        .map_err(|e| e.to_string())?;
        n += 1;
    }
    tx.commit().map_err(|e| e.to_string())?;
    if n > 0 {
        tracing::info!("aliases: {n} file(s) re-keyed to their successors");
    }
    Ok(n)
}

/// Import a bundle. `audio_root` is where arriving audio lives — the bundle's
/// own `audio/` directory, or the library root it has already been placed in.
///
/// **The import binds what it creates** `[SPEC-PL-085]`. Relink never creates a
/// row `[SPEC-RLK-090]`, so it cannot bind an arriving one; this hashes each
/// file it is given, verifies it against the payload, stats it for the
/// machine-scope columns `[SPEC-DF-030]` and writes the path itself. No
/// separate relink pass is needed for a bundle.
///
/// Verified two ways where it can be `[SPEC-PL-087]`: the bytes against the
/// payload's `sha256` when it carries one, and `audio_md5` recomputed by
/// `md5_hasher` when the host passes one `[REQ-AND-270]`. Without a hasher
/// the byte hash is the check `[REQ-AND-230]`, and a file with neither is
/// reported, never written.
pub fn import(
    db: &mut Connection,
    doc: &Value,
    body: &str,
    audio_root: &Path,
    apply: bool,
    md5_hasher: Option<Md5Hasher>,
) -> Result<Report, String> {
    import_bound(db, doc, body, audio_root, apply, md5_hasher, &HashMap::new(), &Default::default())
}

/// [`import`], with some encodings bound where they already are rather
/// than under `audio_root`: `bind` maps an `audio_md5` to its file. A phone
/// uses it for a file it found in its own storage, which a bundle then names
/// `[REQ-AND-260]`.
// Eight: each is one thing the caller decides, and a struct would only
// rename them.
#[allow(clippy::too_many_arguments)]
fn import_bound(
    db: &mut Connection,
    doc: &Value,
    body: &str,
    audio_root: &Path,
    apply: bool,
    md5_hasher: Option<Md5Hasher>,
    bind: &HashMap<String, PathBuf>,
    trusted: &HashMap<String, String>,
) -> Result<Report, String> {
    let mut rep = Report { refused: unacceptable(doc), ..Default::default() };
    if !rep.refused.is_empty() {
        // Whole, and it names the unmet requirement `[SPEC-PL-070]`. A partial
        // import leaves a library that is neither the old one nor the new one,
        // with nothing recording which parts are which.
        return Ok(rep);
    }
    // Only when writing. An earlier draft ran this before the `apply` check, so
    // a run that reported "nothing was written" had created a table -- report-
    // by-default meaning "almost nothing", which is the kind of quiet exception
    // that makes a dry run untrustworthy `[SPEC-RLK-100]`.
    if apply {
        db.execute_batch(DDL).map_err(|e| e.to_string())?;
        // Separate from `DDL` rather than folded into it: `execute_batch` is
        // all-or-nothing, and `ADD COLUMN` fails on every run after the first,
        // which would take the whole batch down with it `[SPEC-RLK-150]`.
        crate::db::ensure_md5_generator_column(db);
        crate::db::ensure_sha256_column(db);
        crate::db::ensure_director_hold_column(db);
        crate::db::ensure_gapless_column(db);
        rep.rekeyed = apply_aliases(db, doc)?;
    }
    // Asked, not assumed: a dry run adds no column, so on a library made
    // before holds every one the payload carries reads as a change.
    let hold_col = db
        .prepare("SELECT 1 FROM pragma_table_info('passages') WHERE name = 'director_hold'")
        .and_then(|mut s| s.exists([]))
        .unwrap_or(false);

    let empty = Vec::new();
    let recordings: HashMap<String, &Value> = doc
        .get("recordings")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty)
        .iter()
        .map(|r| (str_of(r, "mbid"), r))
        .collect();

    let tx = db.transaction().map_err(|e| e.to_string())?;
    let now = now_iso();
    // Every row this run writes was verified by the same hasher a moment
    // earlier, so its name is the true one for all of them `[SPEC-RLK-150]`.
    // Where nothing here recomputed `audio_md5`, the value is the sender's and
    // its hasher unknown: `NULL`, not a guess.
    let generator = md5_hasher.map(|h| h.generator);

    for e in doc.get("encodings").and_then(|v| v.as_array()).unwrap_or(&empty) {
        let md5 = str_of(e, "audio_md5");
        let rel = str_of(e, "bundle_path");

        // Idempotent by identity, not by flag `[SPEC-PL-080]`. Checked
        // explicitly: `INSERT OR IGNORE` turns a NOT NULL violation into
        // nothing happening, which is how `apply_reviews` came to be unable to
        // apply anything `[REQ-LIB-165]`.
        let held: Option<i64> = tx
            .query_row("SELECT file_id FROM files WHERE audio_md5 = ?1", params![md5], |r| r.get(0))
            .ok();
        if held.is_some() {
            // `[SPEC-MESH-080]` The file needs no write, but a later bundle's
            // recording-scope data (flavor, most often) may still be an
            // improvement over what this library already has for the same
            // mbid -- provenance-checked by `upsert_recording` exactly as it
            // is on a fresh import, never a blind overwrite. Passages and
            // `passage_recordings` are not rewritten here: the file already has
            // them. What does reach a passage here is matched by its exact span
            // below -- its hold, its recordings, and a uid it lacks -- and is
            // never guessed at.
            if apply {
                for p in e.get("passages").and_then(|v| v.as_array()).unwrap_or(&empty) {
                    for c in p.get("recordings").and_then(|v| v.as_array()).unwrap_or(&empty) {
                        let mbid = str_of(c, "mbid");
                        if let Some(r) = recordings.get(&mbid) {
                            upsert_recording(&tx, r, &mut rep)?;
                        }
                    }
                }
            }
            // `[SPEC-PL-111]`: first, the timing of a passage here found by its
            // uid, where the hub has moved it -- so the steps below, which still
            // find a passage by its exact span, find it where the hub has it.
            // Until 2026-11-25 nothing carried a boundary edit to a held file.
            if crate::db::has_uids(&tx).map_err(|e| e.to_string())? {
                for p in e.get("passages").and_then(|v| v.as_array()).unwrap_or(&empty) {
                    set_timing(&tx, held.unwrap_or_default(), &md5, p, apply, &mut rep)?;
                }
            }
            // A hold is a decision about the passage, so unlike the passage
            // itself it does reach one already here `[SPEC-HOLD-080]`: matched
            // by its exact span, which is the passage's identity across
            // installations `[SPEC-DF-030]`.
            for p in e.get("passages").and_then(|v| v.as_array()).unwrap_or(&empty) {
                let Some(hold) = p.get("hold").and_then(|v| v.as_str()) else { continue };
                set_hold(&tx, held.unwrap_or_default(), p, hold, hold_col, apply, &mut rep)?;
            }
            // So is which recording a passage is `[SPEC-PL-108]`: a re-identified
            // track -- a second disc catalogued as its first disc's songs, found
            // 2026-10-14 -- reaches a passage already here by the same span.
            // Until then the importer wrote a held file's recordings and left its
            // passages naming the old ones, and an update that sent the
            // correction was recorded as delivered without it.
            for p in e.get("passages").and_then(|v| v.as_array()).unwrap_or(&empty) {
                set_credits(&tx, held.unwrap_or_default(), &md5, p, apply, &mut rep)?;
            }
            // `[IMPL-UID-061]`, `[SPEC-PL-110]`: and the uid of a passage an old
            // bundle brought without one, which nothing else gives it. A file that still has
            // one without stays named, a dry run counting what it would fill.
            if crate::db::has_uids(&tx).map_err(|e| e.to_string())? {
                let mut filled = 0;
                for p in e.get("passages").and_then(|v| v.as_array()).unwrap_or(&empty) {
                    filled += fill_uid(&tx, held.unwrap_or_default(), p, apply)?;
                }
                rep.uids_filled += filled;
                let without: usize = tx
                    .query_row("SELECT COUNT(*) FROM passages WHERE file_id = ?1 AND passage_uid IS NULL",
                               [held.unwrap_or_default()], |r| r.get::<_, i64>(0))
                    .map_err(|e| e.to_string())? as usize;
                if without > if apply { 0 } else { filled } && rep.passages_without_uid.last() != Some(&md5) {
                    rep.passages_without_uid.push(md5.clone());
                }
            }
            if apply {
                set_file_release(&tx, &md5, e, &mut rep)?;
                set_gapless(&tx, &md5, e)?;
            }
            rep.outcomes.push((md5, Landed::Already));
            continue;
        }

        let path: PathBuf = bind
            .get(&md5)
            .cloned()
            .unwrap_or_else(|| audio_root.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)));
        if !path.is_file() {
            rep.outcomes.push((md5, Landed::AwaitingAudio { at: path.display().to_string() }));
            continue;
        }
        // Verify before trusting `[SPEC-DF-070]`. The bytes first, where the
        // payload carries their hash: cheap, and the only check a phone has
        // `[SPEC-PL-087]`.
        let sha256 = e.get("sha256").and_then(|v| v.as_str());
        // `trusted`: a file a phone's own scan already identified, unchanged
        // since `[REQ-AND-260]` -- by these very bytes, or by this audio in
        // bytes of its own (a re-tagged copy). Its value is the file's own
        // byte hash, which is what is recorded for it.
        let own = trusted.get(&md5).map(String::as_str);
        if let Some(want) = sha256.filter(|_| own.is_none()) {
            let found = match sha256_file(&path) {
                Ok(h) if h == want => None,
                Ok(h) => Some(format!("sha256 {h}")),
                Err(err) => Some(err),
            };
            if let Some(found) = found {
                let expected = format!("sha256 {want}");
                rep.outcomes.push((md5, Landed::Corrupt { expected, found }));
                continue;
            }
        }
        // Then `audio_md5`, with the hasher relink already uses -- one
        // implementation `[GDE-FBD-040]`, and the one the library is keyed
        // by `[SPEC-RLK-150]`. Still asked where the bytes
        // matched: it is the identity the row is keyed on, and a sender whose
        // `audio_md5` disagrees with its own file is worth catching here.
        // Not asked of a trusted file: its identity is already established,
        // and on a phone asking would be a read of the whole SD card.
        match md5_hasher.filter(|_| own.is_none()) {
            Some(hasher) => {
                let found = match (hasher.hash)(&path) {
                    Ok(h) => h,
                    Err(e) => {
                        rep.outcomes.push((md5.clone(), Landed::Corrupt { expected: md5, found: e }));
                        continue;
                    }
                };
                if found != md5 {
                    rep.outcomes.push((md5.clone(), Landed::Corrupt { expected: md5, found }));
                    continue;
                }
            }
            None if own.is_some() => {}
            // The bytes are the ones the sender hashed, so its `audio_md5`
            // is carried as sent.
            None if sha256.is_some() => {}
            None => {
                let why = "no sha256 in the payload, and no hasher here to recompute audio_md5".into();
                rep.outcomes.push((md5, Landed::Unverifiable { why }));
                continue;
            }
        }

        if !apply {
            rep.outcomes.push((md5, Landed::Imported));
            continue;
        }

        let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        tx.execute(
            "INSERT INTO files (audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen,md5_generator,sha256)\
             VALUES (?1,?2,?3,?4,?5,?6,?7,?7,?8,?9)",
            params![md5, path.to_string_lossy(), meta.len() as i64, mtime,
                    str_of(e, "format"),
                    num(e, "duration_ms")
                        .filter(|d| *d > 0)
                        .ok_or_else(|| format!("{md5}: encoding.duration_ms is not a positive integer"))?,
                    now,
                    // `NULL` where the host passed no hasher. The import got
                    // this far, so the hash was computed -- but by what is
                    // then genuinely unknown, and a guess in a provenance
                    // column is worse than a gap.
                    generator,
                    // The byte hash just verified against this file, kept so
                    // a phone can recognise the file again by it
                    // `[REQ-AND-260]` -- the file's own where it was trusted,
                    // since a re-tagged copy's bytes are not the sender's.
                    // NULL where the payload carried none.
                    own.or(sha256)],
        )
        .map_err(|e| e.to_string())?;
        let file_id = tx.last_insert_rowid();
        rep.rows_written += 1;
        set_file_release(&tx, &md5, e, &mut rep)?;
        set_gapless(&tx, &md5, e)?;

        if let Some(t) = e.get("tags").filter(|v| !v.is_null()) {
            // Tags travel although they are re-derivable: for audio with no
            // MusicBrainz entry the file's own tag is the only place the
            // artist name exists `[SPEC-PL-050]`.
            tx.execute(
                "INSERT INTO file_tags (file_id,title,artist,album,track_no,disc_no,has_art,scanned_at)\
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                params![file_id, t.get("title").and_then(|v| v.as_str()),
                        t.get("artist").and_then(|v| v.as_str()),
                        t.get("album").and_then(|v| v.as_str()),
                        num(t, "track_no"), num(t, "disc_no"),
                        num(t, "has_art").unwrap_or(0), now],
            )
            .map_err(|e| e.to_string())?;
            rep.rows_written += 1;
        }

        for p in e.get("passages").and_then(|v| v.as_array()).unwrap_or(&empty) {
            tx.execute(
                "INSERT INTO passages \
                     (file_id,kind,start_ms,end_ms,lead_in_ms,lead_out_ms,gain_db,boundary_src,\
                      fade_in_ms,fade_out_ms,fade_in_curve,fade_out_curve,director_hold)\
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
                // NULL stays NULL for lead/gain: it means "not analysed",
                // which is not zero, and the player acts on lead-out timing
                // `[SPEC-PL-030]`. Fade `[SPEC-SC-046]` has no such state --
                // `passages.fade_in_ms` etc. are `NOT NULL DEFAULT`, so a
                // sender too old to have carried them `[SPEC-PL-060]` gets
                // exactly the value a bare INSERT omitting the columns would
                // have produced, not a constraint violation.
                params![file_id, str_of(p, "kind"), num(p, "start_ms"), num(p, "end_ms"),
                        num(p, "lead_in_ms"), num(p, "lead_out_ms"),
                        p.get("gain_db").and_then(|v| v.as_f64()),
                        str_of(p, "boundary_src"),
                        fade_ms(p, "fade_in_ms"), fade_ms(p, "fade_out_ms"),
                        fade_curve(p, "fade_in_curve"), fade_curve(p, "fade_out_curve"),
                        // Absent is undecided, NULL; "" is a release a person
                        // made, and travels as one `[SPEC-HOLD-080]`.
                        p.get("hold").and_then(|v| v.as_str())],
            )
            .map_err(|e| e.to_string())?;
            let passage_id = tx.last_insert_rowid();
            rep.rows_written += 1;
            // The hub's own identity for it, as sent, never one made here for a
            // passage the hub already has `[IMPL-UID-052]`. A uid without its
            // birth key cannot be checked, and is refused.
            let b = p.get("birth");
            let birth = match (p.get("passage_uid").and_then(|v| v.as_str()), b) {
                (Some(uid), Some(b)) => crate::db::Birth::Sent {
                    uid,
                    audio_md5: b.get("audio_md5").and_then(|v| v.as_str()).unwrap_or(""),
                    kind: b.get("kind").and_then(|v| v.as_str()).unwrap_or(""),
                    start_ms: b.get("start_ms").and_then(|v| v.as_i64()).unwrap_or(-1),
                    end_ms: b.get("end_ms").and_then(|v| v.as_i64()).unwrap_or(-1),
                    salt: b.get("salt").and_then(|v| v.as_u64()).unwrap_or(0) as u32,
                },
                (Some(uid), None) => return Err(format!("passage uid {uid} came without its birth key: refused")),
                (None, _) => {
                    // [IMPL-UID-061]: no current hub sends a passage without its uid, so
                    // this is a bundle from before Stage A. Said, since nothing later
                    // fills it: a file's passages arrive together, so one entry each.
                    if crate::db::has_uids(&tx).unwrap_or(false) && rep.passages_without_uid.last() != Some(&md5) {
                        rep.passages_without_uid.push(md5.clone());
                    }
                    crate::db::Birth::Unknown
                }
            };
            crate::db::stamp_birth(&tx, passage_id, &birth)?;

            for c in p.get("recordings").and_then(|v| v.as_array()).unwrap_or(&empty) {
                let mbid = str_of(c, "mbid");
                if let Some(r) = recordings.get(&mbid) {
                    upsert_recording(&tx, r, &mut rep)?;
                }
                tx.execute(
                    "INSERT INTO passage_recordings (passage_id,mbid,weight,source) VALUES (?1,?2,?3,?4)",
                    params![passage_id, mbid,
                            c.get("weight").and_then(|v| v.as_f64()).unwrap_or(1.0),
                            str_of(c, "source")],
                )
                .map_err(|e| e.to_string())?;
                rep.rows_written += 1;
            }
        }
        rep.outcomes.push((md5, Landed::Imported));
    }

    if apply {
        // Only when something actually landed `[SPEC-MESH-080]`: a full
        // resend where every encoding comes back `Already` and no recording
        // needed updating would otherwise still append an identical audit
        // row every time, growing `imported_payloads` from a record of what
        // arrived into a record of how often it was resent.
        if rep.rows_written > 0 {
            tx.execute(
                "INSERT INTO imported_payloads (payload_version,generator,encodings,body,imported_at)\
                 VALUES (?1,?2,?3,?4,?5)",
                params![num(doc, "payload_version").unwrap_or(0), str_of(doc, "generator"),
                        doc.get("encodings").and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0) as i64,
                        body, now],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    if rep.uids_filled > 0 {
        tracing::info!("bundle: {} passage(s) here {} the uid they lacked [IMPL-UID-061]",
                       rep.uids_filled, if apply { "given" } else { "would be given" });
    }
    if rep.timings_set > 0 || !rep.timings_blocked.is_empty() {
        tracing::info!("bundle: {} passage(s) here, found by uid, {} the hub's timing; {} file(s) left as they \
                        were, another passage here at its span or its uid on another file [SPEC-PL-111]{}{}",
                       rep.timings_set, if apply { "given" } else { "would be given" }, rep.timings_blocked.len(),
                       if rep.timings_blocked.is_empty() { "" } else { ": " }, rep.timings_blocked.join(", "));
    }
    if !rep.passages_without_uid.is_empty() {
        tracing::warn!(
            "bundle: {} file(s) {} passages without a uid -- from a bundle made before passage uids [IMPL-UID-061]. \
             Their plays count toward no passage's rotation, and star sync sends this catalogue no patch until \
             each has one; a current bundle of the file, sent again, gives it where its span still matches: {}",
            rep.passages_without_uid.len(),
            if apply { "hold" } else { "would hold" },
            rep.passages_without_uid.join(", ")
        );
    }
    Ok(rep)
}

/// How the file is decoded `[SPEC-AGN-062]`: `"gapless": true` in the
/// payload, sent only for a file the CD import marked, is written to
/// `files.gapless`, so a speaker trims what the hub trims and every passage
/// on the file lands where the hub's does. Absent leaves the receiver's
/// value alone -- a sender from before the setting says nothing about it.
fn set_gapless(tx: &rusqlite::Transaction, md5: &str, e: &Value) -> Result<(), String> {
    if e.get("gapless").and_then(Value::as_bool) != Some(true) {
        return Ok(());
    }
    tx.execute("UPDATE files SET gapless = 1 WHERE audio_md5 = ?1 AND gapless IS NOT 1", [md5])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// The release a file was taken from `[SPEC-SC-125]`, as the payload names it
/// (`"release": {"mbid", "source"}`). The sender's wins, as for a hold: it is
/// the household's, decided on Vipunen. Written only when it changes.
fn set_file_release(tx: &rusqlite::Transaction, md5: &str, e: &Value, rep: &mut Report) -> Result<(), String> {
    let Some(r) = e.get("release").filter(|v| v.is_object()) else { return Ok(()) };
    let release = str_of(r, "mbid");
    if release.is_empty() {
        return Ok(());
    }
    let n = tx
        .execute(
            "INSERT INTO file_releases (audio_md5, release_mbid, source, decided_at) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(audio_md5) DO UPDATE SET release_mbid = excluded.release_mbid, \
               source = excluded.source, decided_at = excluded.decided_at \
             WHERE file_releases.release_mbid IS NOT excluded.release_mbid \
                OR file_releases.source IS NOT excluded.source",
            params![md5, release, str_of(r, "source"), r.get("decided_at").and_then(|v| v.as_str())],
        )
        .map_err(|e| format!("file release of {md5}: {e}"))?;
    rep.rows_written += n;
    rep.file_releases += n;
    Ok(())
}

/// One arriving hold on a passage this library already has `[SPEC-HOLD-080]`.
///
/// The payload's decided value replaces this library's: a hold is the
/// household's decision about a passage -- a damaged rip is damaged on every
/// speaker -- and it is made on Vipunen, which sends it. A passage with no span
/// matching exactly is counted, never guessed at; a dry run only counts.
/// `[IMPL-UID-061]`: the hub's uid, to a passage of a held file that has none --
/// one an old bundle brought, which nothing else ever fills. 1 where it was
/// given (or, on a dry run, would be), else 0.
///
/// The passage here has no uid to be found by, so it is found by its file,
/// kind and span: the span the hub holds now, or failing that the span it was
/// born at, each only where exactly one passage of this file and kind without
/// a uid has it. Any other case is left as it is, and the file stays named. The
/// uid is checked against its birth key as a new passage's is, and refused by
/// name if it is not that key's. One this catalogue already holds is never
/// given to a second passage.
fn fill_uid(tx: &rusqlite::Transaction, file_id: i64, p: &Value, apply: bool) -> Result<usize, String> {
    let (Some(uid), Some(b)) = (p.get("passage_uid").and_then(|v| v.as_str()), p.get("birth")) else { return Ok(0) };
    let held_already: bool = tx
        .query_row("SELECT 1 FROM passages WHERE passage_uid = ?1", [uid], |_| Ok(()))
        .optional()
        .map_err(|e| e.to_string())?
        .is_some();
    if held_already {
        return Ok(0);
    }
    let audio_md5 = b.get("audio_md5").and_then(|v| v.as_str()).unwrap_or("");
    let birth_kind = b.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    let start_ms = b.get("start_ms").and_then(|v| v.as_i64()).unwrap_or(-1);
    let end_ms = b.get("end_ms").and_then(|v| v.as_i64()).unwrap_or(-1);
    let salt = b.get("salt").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    // Checked here, not only by `stamp_birth`, so a dry run refuses it too.
    if crate::db::passage_uid(audio_md5, birth_kind, start_ms, end_ms, salt).as_deref() != Some(uid) {
        return Err(format!("passage uid {uid} is not its birth key's ({audio_md5}, {birth_kind}, {start_ms}, {end_ms}, \
                            salt {salt}): refused, never stored"));
    }
    let birth = crate::db::Birth::Sent { uid, audio_md5, kind: birth_kind, start_ms, end_ms, salt };
    let kind = str_of(p, "kind");
    for span in [(num(p, "start_ms"), num(p, "end_ms")), (Some(start_ms), Some(end_ms))] {
        let (Some(s), Some(e)) = span else { continue };
        let found: Vec<i64> = tx
            .prepare_cached("SELECT passage_id FROM passages WHERE file_id = ?1 AND kind = ?2 AND start_ms = ?3 \
                             AND end_ms = ?4 AND passage_uid IS NULL")
            .and_then(|mut q| q.query_map(params![file_id, kind, s, e], |r| r.get(0))?.collect())
            .map_err(|e| e.to_string())?;
        if let [one] = found[..] {
            if apply {
                crate::db::stamp_birth(tx, one, &birth)?;
            }
            return Ok(1);
        }
    }
    Ok(0)
}

/// The timing columns a payload passage carries, in the order [`set_timing`]
/// reads and writes them. Start and end are its span; the rest are measured
/// on that span, so they travel with it.
const TIMING: [&str; 10] = ["start_ms", "end_ms", "lead_in_ms", "lead_out_ms", "gain_db", "boundary_src",
                            "fade_in_ms", "fade_out_ms", "fade_in_curve", "fade_out_curve"];

/// `[SPEC-PL-111]`: a payload passage's timing, to the passage here that holds
/// its uid. A passage keeps its uid through every boundary edit `[SPEC-UID-030]`,
/// so the uid finds it where the span the edit moved cannot, and the hub's
/// timing replaces this library's: a boundary is decided on Vipunen, which sends
/// it, as a hold and a passage's recordings are. Only a column the payload
/// carries is taken -- a sender that says nothing of fades changes none.
///
/// Left as it is, its file named: a passage here at the payload's span already,
/// which the unique span would refuse and which is not to be guessed away; and
/// a uid here on another file or kind, which is no boundary edit. A dry run
/// counts what it would set.
fn set_timing(tx: &rusqlite::Transaction, file_id: i64, md5: &str, p: &Value, apply: bool,
              rep: &mut Report) -> Result<(), String> {
    let Some(uid) = p.get("passage_uid").and_then(|v| v.as_str()) else { return Ok(()) };
    let found: Option<(i64, i64, String)> = tx
        .query_row("SELECT passage_id, file_id, kind FROM passages WHERE passage_uid = ?1", [uid],
                   |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .map_err(|e| e.to_string())?;
    let Some((pid, here_file, here_kind)) = found else { return Ok(()) };
    let kind = str_of(p, "kind");
    let (Some(start), Some(end)) = (num(p, "start_ms"), num(p, "end_ms")) else { return Ok(()) };
    let name = |rep: &mut Report| {
        if !rep.timings_blocked.iter().any(|m| m == md5) {
            rep.timings_blocked.push(md5.to_string());
        }
    };
    if here_file != file_id || here_kind != kind {
        name(rep);
        return Ok(());
    }
    // As the payload has them, and as they are here, compared as SQL values:
    // only a column this library has, and NULL only where NULL means "not
    // analysed" `[SPEC-PL-030]` -- the others are NOT NULL here.
    let present: Vec<String> = tx
        .prepare("SELECT name FROM pragma_table_info('passages')")
        .and_then(|mut q| q.query_map([], |r| r.get(0))?.collect())
        .map_err(|e| e.to_string())?;
    let sent: Vec<(&str, rusqlite::types::Value)> = TIMING
        .iter()
        .filter(|c| present.iter().any(|h| h == *c))
        .filter_map(|&c| {
            let v = p.get(c)?;
            Some((c, match v {
                Value::Null if matches!(c, "lead_in_ms" | "lead_out_ms" | "gain_db") => rusqlite::types::Value::Null,
                Value::Number(n) if n.is_i64() => rusqlite::types::Value::Integer(n.as_i64()?),
                Value::Number(n) => rusqlite::types::Value::Real(n.as_f64()?),
                Value::String(s) => rusqlite::types::Value::Text(s.clone()),
                _ => return None,
            }))
        })
        .collect();
    let cols: Vec<&str> = sent.iter().map(|(c, _)| *c).collect();
    let here: Vec<rusqlite::types::Value> = tx
        .query_row(&format!("SELECT {} FROM passages WHERE passage_id = ?1", cols.join(", ")), [pid],
                   |r| (0..cols.len()).map(|i| r.get(i)).collect())
        .map_err(|e| e.to_string())?;
    let same = |a: &rusqlite::types::Value, b: &rusqlite::types::Value| match (a, b) {
        // A REAL column holding a whole number reads back as one either way.
        (rusqlite::types::Value::Integer(x), rusqlite::types::Value::Real(y))
        | (rusqlite::types::Value::Real(y), rusqlite::types::Value::Integer(x)) => (*x as f64) == *y,
        _ => a == b,
    };
    if sent.iter().zip(&here).all(|((_, s), h)| same(s, h)) {
        return Ok(());
    }
    let taken: bool = tx
        .query_row("SELECT 1 FROM passages WHERE file_id = ?1 AND kind = ?2 AND start_ms = ?3 AND end_ms = ?4 \
                    AND passage_id <> ?5", params![file_id, kind, start, end, pid], |_| Ok(()))
        .optional()
        .map_err(|e| e.to_string())?
        .is_some();
    if taken {
        name(rep);
        return Ok(());
    }
    rep.timings_set += 1;
    if apply {
        let set: Vec<String> = cols.iter().enumerate().map(|(i, c)| format!("{c} = ?{}", i + 2)).collect();
        let mut values: Vec<rusqlite::types::Value> = vec![rusqlite::types::Value::Integer(pid)];
        values.extend(sent.into_iter().map(|(_, v)| v));
        tx.execute(&format!("UPDATE passages SET {} WHERE passage_id = ?1", set.join(", ")),
                   rusqlite::params_from_iter(values))
            .map_err(|e| e.to_string())?;
        rep.rows_written += 1;
    }
    Ok(())
}

/// The passage here a payload passage of a held file speaks for `[SPEC-PL-111]`.
/// By its uid, where the payload sends one and a passage of this file here holds
/// it; otherwise by its exact span `[SPEC-DF-030]`. Where the payload names a uid
/// this file does not hold, only a passage here with no uid of its own is found by
/// span: one with another uid is another passage, though it has the span, and a
/// hold or a credit sent for one is never written on the other. A payload from
/// before uids, or a library without them, finds by span as it always did.
fn passage_here(tx: &rusqlite::Transaction, file_id: i64, p: &Value) -> Result<Option<i64>, String> {
    let sent_uid = p.get("passage_uid").and_then(|v| v.as_str());
    let uids = sent_uid.is_some() && crate::db::has_uids(tx).map_err(|e| e.to_string())?;
    if let (true, Some(uid)) = (uids, sent_uid) {
        let by_uid: Option<i64> = tx
            .query_row("SELECT passage_id FROM passages WHERE passage_uid = ?1 AND file_id = ?2",
                       params![uid, file_id], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())?;
        if by_uid.is_some() {
            return Ok(by_uid);
        }
    }
    let unowned = if uids { " AND passage_uid IS NULL" } else { "" };
    tx.query_row(&format!("SELECT passage_id FROM passages WHERE file_id=?1 AND kind=?2 AND start_ms=?3 \
                           AND end_ms=?4{unowned}"),
                 params![file_id, str_of(p, "kind"), num(p, "start_ms"), num(p, "end_ms")], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())
}

fn set_hold(tx: &rusqlite::Transaction, file_id: i64, p: &Value, hold: &str, hold_col: bool, apply: bool,
            rep: &mut Report) -> Result<(), String> {
    let Some(pid) = passage_here(tx, file_id, p)? else {
        rep.holds_unmatched += 1;
        return Ok(());
    };
    // No column yet (a dry run on an old library): the passage's existence is
    // still worth asking, so an unmatched one is not counted as set.
    let now: Option<String> = if hold_col {
        tx.query_row("SELECT director_hold FROM passages WHERE passage_id = ?1", [pid], |r| r.get(0))
            .map_err(|e| e.to_string())?
    } else {
        None
    };
    if now.as_deref() == Some(hold) {
        return Ok(());
    }
    rep.holds_set += 1;
    if apply {
        tx.execute("UPDATE passages SET director_hold = ?2 WHERE passage_id = ?1", params![pid, hold])
            .map_err(|e| e.to_string())?;
        rep.rows_written += 1;
    }
    Ok(())
}

/// One payload passage's recordings on a passage this library already has
/// `[SPEC-PL-108]`, found as a hold is, by [`passage_here`]. The payload's replace
/// this library's: which recording a passage is was decided on Vipunen, which
/// sends it, as a hold and a file's release are. A passage the payload gives no
/// `recordings` for says nothing and changes nothing; one not found here
/// is counted against its file, never guessed at; a dry run only counts. The
/// recordings themselves are already written, by the caller, before this runs.
fn set_credits(tx: &rusqlite::Transaction, file_id: i64, md5: &str, p: &Value, apply: bool,
               rep: &mut Report) -> Result<(), String> {
    let Some(credits) = p.get("recordings").and_then(|v| v.as_array()) else { return Ok(()) };
    let Some(pid) = passage_here(tx, file_id, p)? else {
        if !rep.passage_credits_unmatched.iter().any(|m| m == md5) {
            rep.passage_credits_unmatched.push(md5.to_string());
        }
        return Ok(());
    };
    let mut want: Vec<(String, f64, String)> = credits
        .iter()
        .map(|c| (str_of(c, "mbid"), c.get("weight").and_then(|v| v.as_f64()).unwrap_or(1.0), str_of(c, "source")))
        .collect();
    let mut have: Vec<(String, f64, String)> = tx
        .prepare("SELECT mbid, COALESCE(weight, 1.0), COALESCE(source, '') FROM passage_recordings WHERE passage_id=?1")
        .and_then(|mut q| q.query_map(params![pid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .map_err(|e| e.to_string())?;
    want.sort_by(|a, b| a.0.cmp(&b.0));
    have.sort_by(|a, b| a.0.cmp(&b.0));
    if want == have {
        return Ok(());
    }
    rep.passage_credits_set += 1;
    if apply {
        tx.execute("DELETE FROM passage_recordings WHERE passage_id=?1", params![pid]).map_err(|e| e.to_string())?;
        for (mbid, weight, source) in &want {
            tx.execute("INSERT INTO passage_recordings (passage_id,mbid,weight,source) VALUES (?1,?2,?3,?4)",
                       params![pid, mbid, weight, source])
                .map_err(|e| e.to_string())?;
            rep.rows_written += 1;
        }
    }
    Ok(())
}

fn upsert_recording(tx: &rusqlite::Transaction, r: &Value, rep: &mut Report) -> Result<(), String> {
    let mbid = str_of(r, "mbid");
    let exists: bool = tx
        .query_row("SELECT 1 FROM recordings WHERE mbid = ?1", params![mbid], |_| Ok(()))
        .is_ok();
    if !exists {
        tx.execute(
            "INSERT INTO recordings (mbid,title,length_ms,source) VALUES (?1,?2,?3,?4)",
            params![mbid, str_of(r, "title"), num(r, "length_ms"), str_of(r, "source")],
        )
        .map_err(|e| e.to_string())?;
        rep.rows_written += 1;
    }
    let empty = Vec::new();
    for f in r.get("flavor").and_then(|v| v.as_array()).unwrap_or(&empty) {
        let (ch, cl) = (str_of(f, "characteristic"), str_of(f, "class"));
        // Provenance outranks recency, and `manual` outranks everything
        // `[SPEC-DF-070]`. A user's correction is never silently overwritten,
        // so an arriving value that would replace one is simply not applied.
        let local: Option<(String, f64, Option<f64>)> = tx
            .query_row(
                "SELECT source, value, accuracy FROM flavor WHERE subject_kind='recording' AND subject_id=?1 \
                 AND characteristic=?2 AND class=?3",
                params![mbid, ch, cl],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok();
        let value = f.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let accuracy = f.get("accuracy").and_then(|v| v.as_f64());
        if let Some((src, v, acc)) = local {
            if src == "manual" {
                rep.kept_local += 1;
                continue;
            }
            // The same value from the same source is not written again. A send
            // of what changed about music a speaker holds carries every flavor
            // of every recording it names: 260,181 rows rewritten to lempi02w
            // on 2026-10-02 for a send of cover art -- three minutes of a Pi
            // Zero 2W's SD card, for nothing.
            if src == str_of(f, "source") && v == value && acc == accuracy {
                continue;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO flavor (subject_kind,subject_id,characteristic,class,value,source,accuracy)\
             VALUES ('recording',?1,?2,?3,?4,?5,?6)",
            params![mbid, ch, cl, value, str_of(f, "source"), accuracy],
        )
        .map_err(|e| e.to_string())?;
        rep.rows_written += 1;
    }
    if let Some(w) = r.get("lyrics").filter(|w| !w.is_null()) {
        upsert_lyrics(tx, &mbid, w, rep)?;
    }
    // Who it is by `[SPEC-PL-054]`. Every payload has carried this, and until
    // 2026-10-01 nothing read it: 49 files sent to three speakers that evening
    // arrived with no artist, and Cyndi Lauper -- eight albums -- was absent
    // from Browse by Artist on all of them. Added where absent, never
    // overwritten or removed: a credit already here is this library's own.
    for a in r.get("artists").and_then(|v| v.as_array()).unwrap_or(&empty) {
        let artist = str_of(a, "mbid");
        if artist.is_empty() {
            continue;
        }
        let known = tx
            .query_row("SELECT 1 FROM artists WHERE mbid = ?1", params![artist], |_| Ok(()))
            .is_ok();
        let sort_name = a.get("sort_name").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
        if !known {
            // A credit to an artist nothing here can name would list as no
            // one; the sender's own row was missing too.
            let Some(name) = a.get("name").and_then(|v| v.as_str()) else { continue };
            tx.execute("INSERT INTO artists (mbid,name,sort_name,source) VALUES (?1,?2,?3,?4)",
                       params![artist, name, sort_name, str_of(a, "source")])
                .map_err(|e| e.to_string())?;
            rep.rows_written += 1;
        } else if let Some(sort_name) = sort_name {
            // What Browse sorts by `[REQ-VIS-182]`: filled where this library
            // has none -- the artists sent before Vipunen had one, Cyndi
            // Lauper's among them -- and never replaced.
            let n = tx
                .execute("UPDATE artists SET sort_name = ?2 WHERE mbid = ?1 AND (sort_name IS NULL OR sort_name = '')",
                         params![artist, sort_name])
                .map_err(|e| e.to_string())?;
            rep.rows_written += n;
            rep.sort_names += n;
        }
        let credited = tx
            .query_row("SELECT 1 FROM recording_artists WHERE mbid = ?1 AND artist_mbid = ?2",
                       params![mbid, artist], |_| Ok(()))
            .is_ok();
        if !credited {
            tx.execute("INSERT INTO recording_artists (mbid,artist_mbid,weight,source) VALUES (?1,?2,?3,?4)",
                       params![mbid, artist, a.get("weight").and_then(|v| v.as_f64()).unwrap_or(1.0),
                               str_of(a, "source")])
                .map_err(|e| e.to_string())?;
            rep.rows_written += 1;
            rep.credits += 1;
        }
    }
    Ok(())
}

/// A recording's words `[SPEC-LYR-025]`, into this database -- which on a
/// phone is private storage `[REQ-AND-202]`.
///
/// The flavor rule, ranked the same way `[SPEC-DF-070]`: a `manual` text is
/// never replaced, and otherwise the more recently fetched text wins -- so a
/// resend of the same bundle changes nothing, and a corrected source reaches
/// the phone on the next one.
fn upsert_lyrics(tx: &rusqlite::Transaction, mbid: &str, w: &Value, rep: &mut Report) -> Result<(), String> {
    let (text, source, fetched) = (str_of(w, "text"), str_of(w, "source"), str_of(w, "fetched_at"));
    let local: Option<(String, String)> = tx
        .query_row("SELECT source, fetched_at FROM lyrics WHERE mbid = ?1", params![mbid], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .ok();
    match local {
        Some((src, _)) if src == "manual" => {
            rep.kept_local += 1;
            return Ok(());
        }
        // ISO-8601 in one zone compares as text; an older or equal arrival is
        // not news.
        Some((_, at)) if at >= fetched => return Ok(()),
        _ => {}
    }
    tx.execute(
        "INSERT INTO lyrics (mbid, text, source, fetched_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(mbid) DO UPDATE SET text = excluded.text, \
         source = excluded.source, fetched_at = excluded.fetched_at",
        params![mbid, text, source, fetched],
    )
    .map_err(|e| e.to_string())?;
    rep.rows_written += 1;
    Ok(())
}

fn now_iso() -> String {
    // The library stores ISO-8601 without a zone, as every other writer does.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = secs / 86_400;
    let (y, m, d) = civil_from_days(days as i64);
    let t = secs % 86_400;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", t / 3600, (t % 3600) / 60, t % 60)
}

/// Howard Hinnant's civil-from-days. Here rather than as a dependency: one
/// timestamp does not justify a date crate on a 512 MB appliance `[REQ-HW-140]`.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

// --------------------------------------------------------- staged import ---

/// What became of a bundle brought to a phone `[REQ-AND-230]`.
#[derive(Debug, Default, PartialEq)]
pub struct StagedReport {
    /// Non-empty means the payload was refused whole, and nothing was placed
    /// or written.
    pub refused: Vec<String>,
    /// Placed under the music folder, verified and written to the library.
    pub imported: usize,
    /// Held already, by `audio_md5`, with the same bytes: not copied again.
    pub already: usize,
    /// Held already, and Vipunen has rewritten the file since, so the phone's
    /// copy was replaced where it lies `[REQ-AND-250]`.
    pub replaced: usize,
    /// A rewritten file whose replacement the system refused, with why.
    pub not_replaced: Vec<String>,
    /// The same refusals, as what a host needs to ask the system's leave and
    /// write the replacement itself `[SPEC-PL-098]`.
    pub refused_replacements: Vec<RefusedReplacement>,
    /// Files the phone had found for itself and held as tags-only, now made
    /// whole where they lie with what Vipunen sent `[REQ-AND-260]`.
    pub upgraded: usize,
    /// Found files the bundle named by bytes they no longer hold: changed
    /// since the scan, and left as they are.
    pub changed_since_scan: Vec<String>,
    /// A byte-identical file was already where it belongs, and was bound
    /// rather than copied beside itself `[REQ-AND-240]`.
    pub reused: usize,
    /// Arrived, and its bytes are not the ones Vipunen sent. Never placed.
    pub corrupt: Vec<String>,
    /// Described by the payload, but not in the bundle.
    pub missing: Vec<String>,
    /// No byte hash in the payload, and nothing here can check it otherwise.
    pub unverifiable: Vec<String>,
    /// A different file already has this name in the music folder. It is left
    /// alone, and the arriving one is not placed.
    pub conflicts: Vec<String>,
    /// A `bundle_path` that would land outside the music folder.
    pub unsafe_paths: Vec<String>,
    pub rows_written: usize,
    /// Files held under a retired key, re-keyed to its successor
    /// `[SPEC-PL-097]`.
    pub rekeyed: usize,
    /// Releases, and their cover images, stored `[SPEC-PL-105]`.
    pub releases: usize,
    pub covers: usize,
    /// Cover files absent or not matching their byte hash: not stored.
    pub bad_covers: Vec<String>,
    /// Each release, and each cover, once across every part: a release whose
    /// recordings fall in several parts is carried by each of them.
    pub distinct_releases: std::collections::HashSet<String>,
    pub distinct_covers: std::collections::HashSet<String>,
    /// Passages already here given the recordings Vipunen now credits
    /// `[SPEC-PL-108]`.
    pub passage_credits_set: usize,
    /// Held files with a credited passage whose span is not here, by
    /// `audio_md5`: not corrected, and not to be taken as delivered `[SPEC-PL-109]`.
    pub passage_credits_unmatched: Vec<String>,
    /// Files with a passage without a uid after the import, by `audio_md5`
    /// `[IMPL-UID-061]`.
    pub passages_without_uid: Vec<String>,
    /// Passages already here given the uid they lacked `[IMPL-UID-061]`.
    pub uids_filled: usize,
    /// Passages already here, found by their uid, given the hub's timing
    /// `[SPEC-PL-111]`.
    pub timings_set: usize,
    /// Held files whose passage's timing could not be taken, by `audio_md5`
    /// `[SPEC-PL-111]`.
    pub timings_blocked: Vec<String>,
}

/// A replacement the system refused: the phone's copy, the staged file that
/// should replace it, and that file's byte hash `[SPEC-PL-098]`.
#[derive(Debug, Clone, PartialEq)]
pub struct RefusedReplacement {
    pub held: String,
    pub staged: String,
    pub sha256: String,
}

/// What [`import_releases`] did.
#[derive(Debug, Default, PartialEq)]
pub struct ReleasesReport {
    pub releases: usize,
    pub tracks: usize,
    /// Cover images stored, front and back counted apart.
    pub covers: usize,
    /// Cover files named by the payload that were absent or did not match
    /// their byte hash: not stored.
    pub bad_covers: Vec<String>,
    /// Cover files written beside their audio `[REQ-AND-205]`, by
    /// [`place_covers`] -- which the caller runs once, after every part.
    pub covers_placed: usize,
    /// Cover files the system would not let be written there, with why.
    pub covers_not_placed: Vec<String>,
    /// The releases this payload carried.
    pub seen: std::collections::HashSet<String>,
    /// The covers stored, as `<release>/<side>`.
    pub stored_covers: std::collections::HashSet<String>,
}

/// Columns a catalogue made before they existed lacks: added, as
/// `ensure_sha256_column` adds its own. A phone's catalogue has `releases`
/// with four of these ten columns and `release_recordings` without `chosen`,
/// which the player's cover lookup orders by.
fn ensure_release_columns(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS releases (mbid TEXT PRIMARY KEY, title TEXT NOT NULL, release_date TEXT, \
             source TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS release_recordings (release_mbid TEXT NOT NULL, mbid TEXT NOT NULL, \
             position INTEGER, source TEXT NOT NULL, PRIMARY KEY (release_mbid, mbid)) WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS cover_art (release_mbid TEXT PRIMARY KEY, front BLOB, back BLOB, \
             source TEXT NOT NULL, fetched_at TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS file_art (audio_md5 TEXT PRIMARY KEY, front BLOB, back BLOB, \
             source TEXT NOT NULL, fetched_at TEXT NOT NULL);",
    )
    .map_err(|e| e.to_string())?;
    for (table, cols) in [
        ("releases", &["release_group TEXT", "status TEXT", "primary_type TEXT", "secondary_types TEXT",
                       "country TEXT", "track_count INTEGER", "artist_credit TEXT"][..]),
        ("release_recordings", &["track_length_ms INTEGER", "chosen INTEGER DEFAULT 0", "disc INTEGER"][..]),
    ] {
        let have: std::collections::HashSet<String> = db
            .prepare(&format!("PRAGMA table_info({table})"))
            .map_err(|e| e.to_string())?
            .query_map([], |r| r.get::<_, String>(1))
            .map_err(|e| e.to_string())?
            .filter_map(Result::ok)
            .collect();
        for col in cols {
            let name = col.split(' ').next().unwrap_or_default();
            if !have.contains(name) {
                db.execute(&format!("ALTER TABLE {table} ADD COLUMN {col}"), []).map_err(|e| e.to_string())?;
            }
        }
    }
    // The player's own index, as `player_store` makes it once `chosen` exists
    // -- made here too, because this is where a phone's catalogue first gets
    // that column. Without it every lookup of a recording's release scans the
    // table: measured on the Moto G's catalogue, the cover placement's query
    // took 17.6 s on the desktop and 0.05 s with it, and a 19-part import ran
    // 23 minutes.
    db.execute(
        "CREATE INDEX IF NOT EXISTS idx_release_recordings_chosen \
           ON release_recordings(mbid, chosen DESC, release_mbid)",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// The file names a player -- this one, and others -- takes for a folder's
/// cover, front and back, case-insensitively. Here rather than in the player's
/// `tags`, which reads them, so that what an import writes and what the player
/// looks for are one list `[REQ-AND-205]`.
pub const SIBLING_FRONT: [&str; 8] = [
    "folder.jpg", "cover.jpg", "front.jpg", "album.jpg",
    "folder.png", "cover.png", "front.png", "albumart.jpg",
];
pub const SIBLING_BACK: [&str; 4] = ["back.jpg", "back.png", "backcover.jpg", "folder-back.jpg"];

/// `[REQ-AND-205]`, on a host that may: each stored cover also written beside its audio, as
/// `cover.jpg` and `back.jpg` (or `.png`), so other players find it too --
/// covers describe the shared music, unlike lyrics and the databases.
///
/// **Only where the folder is that release's alone**: every catalogued file in
/// it has the release as its chosen one. A folder holds exactly one cover, so
/// a folder of several albums, or with a file whose release is unknown, would
/// give some of its songs the wrong picture -- the rule `covers.rs` already
/// follows for MPD. A folder that has a cover file of either side's kind keeps
/// it: this does not overwrite a file it did not write. A write the system
/// refuses is reported per folder and fails nothing; the cover is in the
/// catalogue either way.
pub fn place_covers(db: &Connection, releases: &std::collections::HashSet<String>, rep: &mut ReleasesReport)
    -> Result<(), String> {
    if releases.is_empty() {
        return Ok(());
    }
    // Every catalogued file's folder, with the chosen releases of its
    // recordings -- empty for a file with none.
    let mut folders: HashMap<PathBuf, Vec<std::collections::HashSet<String>>> = HashMap::new();
    {
        // A file whose own release is known has that one alone
        // `[SPEC-SC-125]`: a compilation rip's recordings are each chosen on
        // their own albums, which read as a folder of several releases.
        let own = if crate::db::has_table(db, "file_releases") {
            "(SELECT fr.release_mbid FROM file_releases fr WHERE fr.audio_md5 = f.audio_md5)"
        } else {
            "NULL"
        };
        let mut q = db
            .prepare(&format!(
                "SELECT f.path, COALESCE({own}, (SELECT group_concat(rr.release_mbid, char(31)) FROM passages p \
                   JOIN passage_recordings pr ON pr.passage_id = p.passage_id \
                   JOIN release_recordings rr ON rr.mbid = pr.mbid AND rr.chosen = 1 \
                  WHERE p.file_id = f.file_id)) FROM files f",
            ))
            .map_err(|e| e.to_string())?;
        let rows = q
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
            .map_err(|e| e.to_string())?;
        for row in rows.flatten() {
            let (path, rels) = row;
            let Some(dir) = Path::new(&path).parent() else { continue };
            let set = rels.map(|s| s.split('\u{1f}').map(str::to_string).collect()).unwrap_or_default();
            folders.entry(dir.to_path_buf()).or_default().push(set);
        }
    }
    for (dir, files) in &folders {
        // The one release every file in the folder shares, if there is one.
        let mut shared: Option<std::collections::HashSet<String>> = None;
        for f in files {
            shared = Some(match shared {
                None => f.clone(),
                Some(s) => s.intersection(f).cloned().collect(),
            });
        }
        let shared = shared.unwrap_or_default();
        let Some(release) = shared.iter().find(|r| releases.contains(*r)) else { continue };
        if shared.len() != 1 || !dir.is_dir() {
            continue;
        }
        let (front, back): (Option<Vec<u8>>, Option<Vec<u8>>) = db
            .query_row("SELECT front, back FROM cover_art WHERE release_mbid = ?1", params![release], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()
            .map_err(|e| e.to_string())?
            .unwrap_or((None, None));
        let present = |names: &[&str]| {
            std::fs::read_dir(dir).ok().is_some_and(|it| {
                it.flatten().any(|e| names.iter().any(|n| e.file_name().to_string_lossy().eq_ignore_ascii_case(n)))
            })
        };
        for (bytes, names, stem) in [(front, &SIBLING_FRONT[..], "cover"), (back, &SIBLING_BACK[..], "back")] {
            let Some(bytes) = bytes else { continue };
            if present(names) {
                continue;
            }
            let ext = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) { "png" } else { "jpg" };
            let dest = dir.join(format!("{stem}.{ext}"));
            let part = part_name(&dest);
            let written = std::fs::write(&part, &bytes).and_then(|_| std::fs::rename(&part, &dest));
            match written {
                Ok(()) => rep.covers_placed += 1,
                Err(e) => {
                    let _ = std::fs::remove_file(&part);
                    rep.covers_not_placed.push(format!("{}: {e}", dest.display()));
                }
            }
        }
    }
    Ok(())
}

/// `[SPEC-PL-105]`: the releases a payload carries, their tracks, and their
/// covers, into the catalogue, so the player's third cover source -- the
/// archive, keyed by release -- works on a receiver too. On a phone it is the
/// only one a bundle can add: Android keeps pictures out of `Music/`, so a
/// cover cannot travel as a file beside the audio.
///
/// A file with no release carries a cover of its own, stored in `file_art` by
/// its signature `[SPEC-COV-040]`.
///
/// A cover file is read from `bundle_root` (the staged bundle), and stored
/// only if its bytes match the hash the payload gives. A track is linked only
/// to a recording the catalogue holds. Idempotent: a second import of the same
/// payload changes nothing.
pub fn import_releases(db: &mut Connection, doc: &Value, bundle_root: &Path) -> Result<ReleasesReport, String> {
    let mut rep = ReleasesReport::default();
    let list = doc.get("releases").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or(&[]);
    let own: Vec<&Value> = doc
        .get("encodings")
        .and_then(|v| v.as_array())
        .map(|l| l.iter().filter(|e| e.get("cover").is_some_and(Value::is_object)).collect())
        .unwrap_or_default();
    if list.is_empty() && own.is_empty() {
        return Ok(rep);
    }
    ensure_release_columns(db)?;
    let tx = db.transaction().map_err(|e| e.to_string())?;
    let opt = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
    let int = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_i64());
    for r in list {
        let mbid = str_of(r, "mbid");
        tx.execute(
            "INSERT INTO releases (mbid,title,release_date,source,release_group,status,primary_type,secondary_types,\
             country,track_count,artist_credit) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11) \
             ON CONFLICT(mbid) DO UPDATE SET \
             title=excluded.title, release_date=excluded.release_date, source=excluded.source, \
             release_group=excluded.release_group, status=excluded.status, primary_type=excluded.primary_type, \
             secondary_types=excluded.secondary_types, country=excluded.country, track_count=excluded.track_count, \
             artist_credit=COALESCE(excluded.artist_credit, releases.artist_credit)",
            params![mbid, str_of(r, "title"), opt(r, "release_date"), str_of(r, "source"), opt(r, "release_group"),
                    opt(r, "status"), opt(r, "primary_type"), opt(r, "secondary_types"), opt(r, "country"),
                    int(r, "track_count"), opt(r, "artist_credit")],
        )
        .map_err(|e| format!("release {mbid}: {e}"))?;
        rep.releases += 1;
        for t in r.get("tracks").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or(&[]) {
            let rec = str_of(t, "recording");
            let held = tx
                .query_row("SELECT 1 FROM recordings WHERE mbid = ?1", params![rec], |_| Ok(()))
                .optional()
                .map_err(|e| e.to_string())?
                .is_some();
            if !held {
                continue;
            }
            let chosen = int(t, "chosen").unwrap_or(0);
            if chosen == 1 {
                // One chosen release per recording, as Vipunen keeps it
                // `[SPEC-CDI-098]`: a CD add moves `chosen` off a compilation
                // onto the disc, and without this the speaker would keep both,
                // and name the album by whichever sorted first.
                tx.execute("UPDATE release_recordings SET chosen = 0 WHERE mbid = ?1 AND release_mbid <> ?2",
                           params![rec, mbid])
                    .map_err(|e| format!("release {mbid} track {rec}: {e}"))?;
            }
            tx.execute(
                "INSERT INTO release_recordings (release_mbid,mbid,position,source,track_length_ms,chosen,disc) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(release_mbid,mbid) DO UPDATE SET \
                 position=excluded.position, source=excluded.source, track_length_ms=excluded.track_length_ms, \
                 chosen=excluded.chosen, disc=excluded.disc",
                params![mbid, rec, int(t, "position"), str_of(t, "source"), int(t, "track_length_ms"),
                        chosen, int(t, "disc")],
            )
            .map_err(|e| format!("release {mbid} track {rec}: {e}"))?;
            rep.tracks += 1;
        }
        let Some(cover) = r.get("cover").filter(|c| c.is_object()) else { continue };
        let sides = read_cover(cover, bundle_root, &mbid, &mut rep);
        if sides.iter().any(Option::is_some) {
            let [front, back] = sides;
            // Written only when it changes something: a send rewrote every
            // cover it named, 1,156 on 2026-10-02, a few hundred of them new.
            tx.execute(
                "INSERT INTO cover_art (release_mbid,front,back,source,fetched_at) VALUES (?1,?2,?3,?4,?5) \
                 ON CONFLICT(release_mbid) DO UPDATE SET front=COALESCE(excluded.front, cover_art.front), \
                 back=COALESCE(excluded.back, cover_art.back), source=excluded.source, fetched_at=excluded.fetched_at \
                 WHERE cover_art.front IS NOT COALESCE(excluded.front, cover_art.front) \
                    OR cover_art.back IS NOT COALESCE(excluded.back, cover_art.back) OR cover_art.source IS NOT excluded.source",
                params![mbid, front, back, str_of(cover, "source"), str_of(cover, "fetched_at")],
            )
            .map_err(|e| format!("cover of {mbid}: {e}"))?;
        }
    }
    for e in own {
        let md5 = str_of(e, "audio_md5");
        let cover = &e["cover"];
        let [front, back] = read_cover(cover, bundle_root, &format!("file:{md5}"), &mut rep);
        if front.is_some() || back.is_some() {
            tx.execute(
                "INSERT INTO file_art (audio_md5,front,back,source,fetched_at) VALUES (?1,?2,?3,?4,?5) \
                 ON CONFLICT(audio_md5) DO UPDATE SET front=COALESCE(excluded.front, file_art.front), \
                 back=COALESCE(excluded.back, file_art.back), source=excluded.source, fetched_at=excluded.fetched_at \
                 WHERE file_art.front IS NOT COALESCE(excluded.front, file_art.front) \
                    OR file_art.back IS NOT COALESCE(excluded.back, file_art.back) OR file_art.source IS NOT excluded.source",
                params![md5, front, back, str_of(cover, "source"), str_of(cover, "fetched_at")],
            )
            .map_err(|e| format!("cover of file {md5}: {e}"))?;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    rep.seen = list.iter().map(|r| str_of(r, "mbid")).collect();
    Ok(rep)
}

/// A payload `cover`'s front and back, each read from the staged bundle and
/// kept only if its bytes match the hash given `[SPEC-PL-105]`. `key` names it
/// in `stored_covers`: a release's MBID, or `file:<audio_md5>`.
fn read_cover(cover: &Value, bundle_root: &Path, key: &str, rep: &mut ReleasesReport) -> [Option<Vec<u8>>; 2] {
    let mut sides: [Option<Vec<u8>>; 2] = [None, None];
    for (i, side) in ["front", "back"].iter().enumerate() {
        let Some(c) = cover.get(*side) else { continue };
        let (file, want) = (str_of(c, "file"), str_of(c, "sha256"));
        let bytes = safe_rel(&file)
            .filter(|rel| rel.starts_with("covers"))
            .and_then(|rel| std::fs::read(bundle_root.join(rel)).ok());
        match bytes {
            Some(b) if sha256_bytes(&b) == want => {
                sides[i] = Some(b);
                rep.covers += 1;
                rep.stored_covers.insert(format!("{key}/{side}"));
            }
            _ => rep.bad_covers.push(file),
        }
    }
    sides
}

/// The SHA-256 of some bytes, lower-case hex, as [`sha256_file`] gives a file's.
fn sha256_bytes(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// Whether the `files` row aliased `f` is tags-only: a file a phone found for
/// itself, with one whole-file passage named from its own tags
/// `[REQ-AND-260]`. Marked by that passage, not by the key: found files were
/// keyed `sha256:<bytes>` until the phone could compute a signature, and by
/// their signature since `[SPEC-SC-041]`.
pub const TAGS_ONLY_SQL: &str =
    "EXISTS (SELECT 1 FROM passages p WHERE p.file_id = f.file_id AND p.boundary_src = 'found:tags')";

/// Whether the file at `path` is the size and age a scan recorded: then what
/// the scan established about its bytes still holds, and reading them again
/// proves nothing new -- on the Moto G, 5,639 files and fourteen minutes of SD.
fn unchanged_since(path: &str, size: i64, mtime: f64) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    let now = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(-1.0);
    meta.len() as i64 == size && (now - mtime).abs() < 0.001
}

/// A bundle path as components under a root, or `None` if it could leave it
/// -- absolute, a drive, or any `..`. A bundle comes from outside the app.
fn safe_rel(rel: &str) -> Option<PathBuf> {
    use std::path::Component;
    let p = Path::new(rel);
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(s) => out.push(s),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// The payload files a staged bundle carries, in order: `payload.json`, or
/// `payload-001.json`, `payload-002.json`, ... when it was written in parts
/// `[SPEC-PL-095]`.
fn payload_parts(staging: &Path) -> Result<Vec<PathBuf>, String> {
    let single = staging.join("payload.json");
    if single.is_file() {
        return Ok(vec![single]);
    }
    let mut parts: Vec<PathBuf> = std::fs::read_dir(staging)
        .map_err(|e| format!("cannot read {}: {e}", staging.display()))?
        .filter_map(|d| d.ok().map(|d| d.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(is_part_name))
        .collect();
    parts.sort();
    if parts.is_empty() {
        return Err(format!("no payload.json in the bundle ({})", staging.display()));
    }
    Ok(parts)
}

/// `payload-<digits>.json`.
pub fn is_part_name(n: &str) -> bool {
    n.strip_prefix("payload-")
        .and_then(|r| r.strip_suffix(".json"))
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

fn read_payload(path: &Path) -> Result<(String, Value), String> {
    let body = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let doc = serde_json::from_str(&body).map_err(|e| format!("{} is not JSON: {e}", path.display()))?;
    Ok((body, doc))
}

/// Import a bundle unpacked into `staging` -- its `payload.json`, and its audio
/// under `audio/` -- into the library, placing its audio under `music_root`
/// `[REQ-AND-210]`.
///
/// **Verified before it is placed**, not after. Every staged file is checked
/// against the byte hash Vipunen carried `[REQ-AND-230]` while it is still in
/// private staging, so a file that arrived damaged never reaches shared
/// storage, where other apps would find it. Only then is it copied into the
/// music folder, and [`import`] binds it there, checking it again.
///
/// **Never duplicates** `[REQ-AND-240]`. An encoding the library holds already
/// is not copied, and a byte-identical file already at its destination is
/// bound rather than copied beside itself. A *different* file at the
/// destination is left alone and reported: this does not overwrite a file it
/// did not write.
///
/// The caller removes `staging` afterwards; this reads it and writes nothing
/// there.
///
/// `md5_hasher` is the host's identity hasher `[REQ-AND-270]`, or `None`:
/// then every file needs the byte hash.
pub fn import_staged(
    db: &mut Connection,
    staging: &Path,
    music_root: &Path,
    md5_hasher: Option<Md5Hasher>,
) -> Result<StagedReport, String> {
    let parts = payload_parts(staging)?;
    // Acceptance is per bundle and all-or-nothing `[SPEC-PL-070]`: every part
    // is checked before any is written -- one at a time, so a large bundle
    // is never all in memory at once.
    let mut total = StagedReport::default();
    let many = parts.len() > 1;
    for part in &parts {
        let (_, doc) = read_payload(part)?;
        let name = part.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        for r in unacceptable(&doc) {
            total.refused.push(if many { format!("{name}: {r}") } else { r });
        }
    }
    if !total.refused.is_empty() {
        return Ok(total);
    }
    for part in &parts {
        let (body, doc) = read_payload(part)?;
        let r = import_one_payload(db, staging, music_root, md5_hasher, &doc, &body)?;
        total.imported += r.imported;
        total.already += r.already;
        total.replaced += r.replaced;
        total.upgraded += r.upgraded;
        total.rekeyed += r.rekeyed;
        total.distinct_releases.extend(r.distinct_releases);
        total.distinct_covers.extend(r.distinct_covers);
        total.bad_covers.extend(r.bad_covers);
        total.reused += r.reused;
        total.rows_written += r.rows_written;
        total.not_replaced.extend(r.not_replaced);
        total.refused_replacements.extend(r.refused_replacements);
        total.corrupt.extend(r.corrupt);
        total.missing.extend(r.missing);
        total.unverifiable.extend(r.unverifiable);
        total.conflicts.extend(r.conflicts);
        total.unsafe_paths.extend(r.unsafe_paths);
        total.changed_since_scan.extend(r.changed_since_scan);
        total.passage_credits_set += r.passage_credits_set;
        for m in r.passage_credits_unmatched {
            if !total.passage_credits_unmatched.contains(&m) {
                total.passage_credits_unmatched.push(m);
            }
        }
        total.passages_without_uid.extend(r.passages_without_uid);
        total.uids_filled += r.uids_filled;
        total.timings_set += r.timings_set;
        for m in r.timings_blocked {
            if !total.timings_blocked.contains(&m) {
                total.timings_blocked.push(m);
            }
        }
    }
    // Counted once each: measured on the Moto G, a 19-part bundle reported
    // 7,813 albums and 9,125 pictures for 1,381 releases and 857 covers.
    total.releases = total.distinct_releases.len();
    total.covers = total.distinct_covers.len();
    // No covers beside the audio: this is the phone's import, and Android
    // refuses every picture in `Music/` -- 133 of 133 on the Moto G,
    // 2026-09-27. There the archive is where covers live `[REQ-AND-205]`. A
    // host that may write beside its audio places them itself, with
    // [`place_covers`], as `import_bundle` does.
    Ok(total)
}

fn import_one_payload(
    db: &mut Connection,
    staging: &Path,
    music_root: &Path,
    md5_hasher: Option<Md5Hasher>,
    doc: &Value,
    body: &str,
) -> Result<StagedReport, String> {
    let mut rep = StagedReport::default();
    let empty = Vec::new();
    crate::db::ensure_sha256_column(db);
    // Before any key is looked up: a file held under a retired key must be
    // found under its new one `[SPEC-PL-097]`.
    rep.rekeyed = apply_aliases(db, doc)?;
    let mut upgrades: Vec<(i64, String, PathBuf)> = Vec::new();
    let mut trusted: HashMap<String, String> = HashMap::new();
    for e in doc.get("encodings").and_then(|v| v.as_array()).unwrap_or(&empty) {
        let md5 = str_of(e, "audio_md5");
        let rel = str_of(e, "bundle_path");
        let held: Option<(i64, String, i64, f64, Option<String>, bool)> = db
            .query_row(
                &format!(
                    "SELECT file_id, path, size_bytes, mtime, sha256, {TAGS_ONLY_SQL} FROM files f WHERE audio_md5 = ?1"
                ),
                params![md5],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .ok();
        if let Some((file_id, held_path, size, mtime, own_sha, tags_only)) = held {
            if !tags_only {
                replace_if_rewritten(db, e, &md5, &rel, staging, Path::new(&held_path), &mut rep)?;
                continue;
            }
            // `[REQ-AND-260]`, by audio: the phone found this audio in its own
            // storage -- perhaps in bytes of its own, re-tagged -- and holds it
            // tags-only under its signature. The bundle makes that file whole
            // where it lies. Trusted if unchanged since the scan identified
            // it; otherwise identified again, and left alone if it is no
            // longer this audio.
            let own = match own_sha {
                Some(h) if unchanged_since(&held_path, size, mtime) => Some(h),
                _ => match md5_hasher.map(|h| (h.hash)(Path::new(&held_path))) {
                    Some(Ok(found)) if found == md5 => sha256_file(Path::new(&held_path)).ok(),
                    _ => None,
                },
            };
            match own {
                Some(h) => {
                    trusted.insert(md5.clone(), h);
                    upgrades.push((file_id, md5.clone(), PathBuf::from(held_path)));
                }
                None => rep.changed_since_scan.push(held_path),
            }
            continue;
        }
        // `[REQ-AND-260]`: the phone found these very bytes in its own storage
        // and holds them as tags-only. The bundle makes that file whole where
        // it lies -- its tags-only rows give way to Vipunen's, bound to the
        // same path -- rather than copying it beside itself `[REQ-AND-240]`.
        if let Some(want) = e.get("sha256").and_then(|v| v.as_str()) {
            let found: Option<(i64, String, i64, f64)> = db
                .query_row(
                    &format!(
                        "SELECT file_id, path, size_bytes, mtime FROM files f \
                         WHERE sha256 = ?1 AND {TAGS_ONLY_SQL}"
                    ),
                    params![want],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .ok();
            if let Some((file_id, found_path, size, mtime)) = found {
                if let Ok(meta) = std::fs::metadata(&found_path) {
                    // The scan hashed these bytes. If the file is the same
                    // size and age as then, hashing it again proves nothing
                    // new -- on the Moto G that is 5,639 files and fourteen
                    // minutes of SD reads. Otherwise it is checked.
                    let now = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs_f64())
                        .unwrap_or(-1.0);
                    if meta.len() as i64 == size && (now - mtime).abs() < 0.001 {
                        trusted.insert(md5.clone(), want.to_string());
                    } else if sha256_file(Path::new(&found_path)).ok().as_deref() != Some(want) {
                        // Changed since the scan, and no longer these bytes:
                        // left exactly as it is, tags-only rows and all. It
                        // is checked here, before anything is removed.
                        rep.changed_since_scan.push(found_path);
                        continue;
                    }
                    upgrades.push((file_id, md5.clone(), PathBuf::from(found_path)));
                    continue;
                }
            }
        }
        let Some(rel_path) = safe_rel(&rel) else {
            rep.unsafe_paths.push(rel);
            continue;
        };
        let staged = staging.join("audio").join(&rel_path);
        if !staged.is_file() {
            rep.missing.push(rel);
            continue;
        }
        let Some(want) = e.get("sha256").and_then(|v| v.as_str()) else {
            if md5_hasher.is_none() {
                rep.unverifiable.push(rel);
                continue;
            }
            // A host with a hasher: `import` checks audio_md5 once placed.
            place(&staged, &music_root.join(&rel_path), None, &rel, &mut rep)?;
            continue;
        };
        match sha256_file(&staged) {
            Ok(h) if h == want => {}
            _ => {
                rep.corrupt.push(rel);
                continue;
            }
        }
        place(&staged, &music_root.join(&rel_path), Some(want), &rel, &mut rep)?;
    }

    // Everything placed is now where `import` looks for it. It verifies each
    // again and writes the rows; an encoding that was not placed is simply
    // not there, and lands as awaiting its audio, which writes nothing.
    // The tags-only rows of each found file go first, in one transaction, so
    // its full rows can take the same path. Its plays keep their times but
    // no longer name a passage that exists; a tags-only passage has no
    // recording, so they were never part of any recording's history.
    let mut bind = HashMap::new();
    if !upgrades.is_empty() {
        let tx = db.transaction().map_err(|e| e.to_string())?;
        for (file_id, md5, path) in &upgrades {
            for sql in [
                "DELETE FROM passage_recordings WHERE passage_id IN (SELECT passage_id FROM passages WHERE file_id = ?1)",
                "DELETE FROM passages WHERE file_id = ?1",
                "DELETE FROM file_tags WHERE file_id = ?1",
                "DELETE FROM files WHERE file_id = ?1",
            ] {
                // `file_tags` may be absent from an older catalogue.
                let _ = tx.execute(sql, params![file_id]);
            }
            bind.insert(md5.clone(), path.clone());
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    let mut r = import_bound(db, doc, body, music_root, true, md5_hasher, &bind, &trusted)?;
    // After the encodings, so each track finds the recording it links to.
    let rel = import_releases(db, doc, staging)?;
    rep.releases = rel.releases;
    rep.covers = rel.covers;
    rep.bad_covers = rel.bad_covers;
    rep.distinct_releases = rel.seen;
    rep.distinct_covers = rel.stored_covers;
    rep.upgraded = upgrades.len().min(r.count(|o| *o == Landed::Imported));
    rep.rows_written = r.rows_written;
    rep.passage_credits_set = r.passage_credits_set;
    rep.passage_credits_unmatched = std::mem::take(&mut r.passage_credits_unmatched);
    rep.passages_without_uid = std::mem::take(&mut r.passages_without_uid);
    rep.uids_filled = r.uids_filled;
    rep.timings_set = r.timings_set;
    rep.timings_blocked = std::mem::take(&mut r.timings_blocked);
    rep.imported = r.count(|o| *o == Landed::Imported);
    rep.reused = rep.reused.min(rep.imported);
    rep.imported = rep.imported.saturating_sub(rep.reused + rep.upgraded);
    Ok(rep)
}

/// `[REQ-AND-250]`: the phone holds this encoding -- the same audio -- and the
/// bundle brings it again. If its bytes differ, Vipunen has rewritten the
/// file (its tags, most often), and the phone's copy is replaced where it
/// lies rather than kept beside the new one. Only with a staged file that
/// verifies against the payload's hash; otherwise it is simply held already.
/// A replacement Android refuses -- a file the app did not write -- is
/// reported for that file, and fails nothing else.
fn replace_if_rewritten(
    db: &Connection,
    e: &Value,
    md5: &str,
    rel: &str,
    staging: &Path,
    held: &Path,
    rep: &mut StagedReport,
) -> Result<(), String> {
    let staged = safe_rel(rel).map(|r| staging.join("audio").join(r));
    let (Some(want), Some(staged)) = (e.get("sha256").and_then(|v| v.as_str()), staged) else {
        rep.already += 1;
        return Ok(());
    };
    // A held file that is not where the catalogue says is relink's to find
    // `[SPEC-RLK-090]`, not this import's to write in its absence.
    if !staged.is_file() || !held.is_file() {
        rep.already += 1;
        return Ok(());
    }
    if sha256_file(held).ok().as_deref() == Some(want) {
        // Already these bytes -- perhaps written since by the host, with the
        // system's leave `[SPEC-PL-098]`. The catalogue follows the file.
        record_bytes(db, md5, want, held)?;
        rep.already += 1;
        return Ok(());
    }
    if sha256_file(&staged).ok().as_deref() != Some(want) {
        rep.corrupt.push(rel.to_string());
        return Ok(());
    }
    let part = part_name(held);
    let replaced = std::fs::copy(&staged, &part)
        .and_then(|_| std::fs::rename(&part, held))
        .map_err(|err| err.to_string());
    if let Err(why) = replaced {
        let _ = std::fs::remove_file(&part);
        rep.not_replaced.push(format!("{rel}: {why}"));
        rep.refused_replacements.push(RefusedReplacement {
            held: held.to_string_lossy().into_owned(),
            staged: staged.to_string_lossy().into_owned(),
            sha256: want.to_string(),
        });
        return Ok(());
    }
    let meta = std::fs::metadata(held).map_err(|e| format!("cannot stat {}: {e}", held.display()))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    db.execute(
        "UPDATE files SET sha256 = ?1, size_bytes = ?2, mtime = ?3, last_seen = ?4 WHERE audio_md5 = ?5",
        params![want, meta.len() as i64, mtime, now_iso(), md5],
    )
    .map_err(|e| e.to_string())?;
    rep.replaced += 1;
    Ok(())
}

/// The catalogue's record of a file's bytes, made to agree with the file at
/// `held`, whose bytes are `sha256`. Nothing is written when it agrees already.
fn record_bytes(db: &Connection, md5: &str, sha256: &str, held: &Path) -> Result<(), String> {
    let recorded: Option<String> = db
        .query_row("SELECT sha256 FROM files WHERE audio_md5 = ?1", params![md5], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?
        .flatten();
    if recorded.as_deref() == Some(sha256) {
        return Ok(());
    }
    let meta = std::fs::metadata(held).map_err(|e| format!("cannot stat {}: {e}", held.display()))?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    db.execute(
        "UPDATE files SET sha256 = ?1, size_bytes = ?2, mtime = ?3, last_seen = ?4 WHERE audio_md5 = ?5",
        params![sha256, meta.len() as i64, mtime, now_iso(), md5],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Where a file is written before it is renamed into place. It keeps the
/// audio extension: Android's shared storage lets an app create only files
/// whose names say what they are in `Music/`, and refused `x.lempi-part`
/// with EPERM on the Moto G, 2026-09-26.
fn part_name(dest: &Path) -> PathBuf {
    match dest.extension() {
        Some(ext) => dest.with_extension(format!("lempi-part.{}", ext.to_string_lossy())),
        None => dest.with_extension("lempi-part"),
    }
}

/// Copy one verified file into the music folder, unless the same bytes are
/// there already `[REQ-AND-240]` or different ones are (a conflict).
fn place(staged: &Path, dest: &Path, sha256: Option<&str>, rel: &str, rep: &mut StagedReport) -> Result<(), String> {
    if dest.exists() {
        match (sha256, sha256_file(dest)) {
            (Some(want), Ok(have)) if have == want => rep.reused += 1,
            _ => rep.conflicts.push(rel.to_string()),
        }
        return Ok(());
    }
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    // Written beside itself and renamed, so a copy cut short is never found
    // under the real name.
    let part = part_name(dest);
    std::fs::copy(staged, &part).map_err(|e| format!("cannot write {}: {e}", part.display()))?;
    std::fs::rename(&part, dest).map_err(|e| format!("cannot place {}: {e}", dest.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn accepts_unknown_fields_and_a_newer_version() {
        // `[SPEC-PL-065]`: acceptance must not consult the version number.
        let d = doc(r#"{"payload_version":99,"whatever":{"x":1},"encodings":[
            {"audio_md5":"a","bundle_path":"a.mp3","format":"mp3","duration_ms":10,
             "loudness_lufs":-9.3,
             "passages":[{"kind":"radio","start_ms":0,"end_ms":10,"boundary_src":"x",
                          "segue_frames":[1,2],
                          "recordings":[{"mbid":"m","weight":1.0,"source":"s"}]}]}],
            "recordings":[{"mbid":"m","title":"t","source":"s"}]}"#);
        assert!(unacceptable(&d).is_empty());
    }

    #[test]
    fn rejects_a_missing_required_field() {
        let d = doc(r#"{"payload_version":1,"encodings":[
            {"audio_md5":"a","bundle_path":"a.mp3","format":"mp3","duration_ms":10,
             "passages":[{"kind":"radio","start_ms":0,"end_ms":10,
                          "recordings":[{"mbid":"m","weight":1.0,"source":"s"}]}]}],
            "recordings":[{"mbid":"m","title":"t","source":"s"}]}"#);
        assert!(unacceptable(&d).iter().any(|s| s.contains("boundary_src")));
    }

    #[test]
    fn rejects_a_duration_that_is_present_but_unusable() {
        // Presence passed the required-field check, then `unwrap_or(0)` wrote a
        // zero length into the column the play/skip judgement reads
        // `[SPEC-MPD-092]`. Each of these must be refused, not defaulted.
        for bad in [r#""284250""#, "12.5", "0", "-1"] {
            let d = doc(&format!(
                r#"{{"payload_version":1,"encodings":[
                {{"audio_md5":"a","bundle_path":"a.mp3","format":"mp3","duration_ms":{bad},
                 "passages":[{{"kind":"radio","start_ms":0,"end_ms":10,"boundary_src":"x",
                              "recordings":[{{"mbid":"m","weight":1.0,"source":"s"}}]}}]}}],
                "recordings":[{{"mbid":"m","title":"t","source":"s"}}]}}"#
            ));
            assert!(
                unacceptable(&d).iter().any(|s| s.contains("duration_ms")),
                "duration_ms {bad} should be rejected"
            );
        }
    }

    #[test]
    fn rejects_a_payload_disagreeing_with_itself() {
        let d = doc(r#"{"payload_version":1,"encodings":[
            {"audio_md5":"a","bundle_path":"a.mp3","format":"mp3","duration_ms":10,
             "passages":[{"kind":"radio","start_ms":0,"end_ms":10,"boundary_src":"x",
                          "recordings":[{"mbid":"m","weight":1.0,"source":"s"}]}]}],
            "recordings":[{"mbid":"m","title":"one","source":"s"},
                          {"mbid":"m","title":"two","source":"s"}]}"#);
        assert!(unacceptable(&d).iter().any(|s| s.contains("two entries")));
    }

    #[test]
    fn rejects_an_unconstructable_span() {
        let d = doc(r#"{"payload_version":1,"encodings":[
            {"audio_md5":"a","bundle_path":"a.mp3","format":"mp3","duration_ms":10,
             "passages":[{"kind":"radio","start_ms":10,"end_ms":10,"boundary_src":"x",
                          "recordings":[]}]}],"recordings":[]}"#);
        assert!(unacceptable(&d).iter().any(|s| s.contains("end_ms")));
    }

    // `[SPEC-SUI-226]` fade travelling through the bundle payload: present
    // values are carried, and a sender too old to have carried them at all
    // (fade predates this payload version) falls back to `passages`' own
    // schema default rather than a NOT NULL violation.
    #[test]
    fn fade_present_is_carried() {
        let p = doc(r#"{"fade_in_ms":5,"fade_out_ms":2000,
                         "fade_in_curve":"linear","fade_out_curve":"cosine"}"#);
        assert_eq!(fade_ms(&p, "fade_in_ms"), 5);
        assert_eq!(fade_ms(&p, "fade_out_ms"), 2000);
        assert_eq!(fade_curve(&p, "fade_in_curve"), "linear");
        assert_eq!(fade_curve(&p, "fade_out_curve"), "cosine");
    }

    #[test]
    fn fade_absent_falls_back_to_the_schema_default() {
        let p = doc(r#"{"kind":"radio","start_ms":0,"end_ms":10,"boundary_src":"x"}"#);
        assert_eq!(fade_ms(&p, "fade_in_ms"), 20);
        assert_eq!(fade_ms(&p, "fade_out_ms"), 20);
        assert_eq!(fade_curve(&p, "fade_in_curve"), "exponential");
        assert_eq!(fade_curve(&p, "fade_out_curve"), "exponential");
    }

    /// The minimum of SPEC008 `import()` actually touches -- files, passages,
    /// passage_recordings, recordings, flavor -- built fresh rather than
    /// reused from `db::test_support`, which is scoped to `library.rs`'s own
    /// review-queue fixtures and carries tables (`id_checks`, `artists`,
    /// `listener_play_history`) this file has no reason to depend on.
    fn empty_library() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE files (file_id INTEGER PRIMARY KEY, audio_md5 TEXT NOT NULL UNIQUE,
                 path TEXT NOT NULL, size_bytes INTEGER NOT NULL, mtime REAL NOT NULL,
                 format TEXT NOT NULL, duration_ms INTEGER NOT NULL,
                 first_seen TEXT NOT NULL, last_seen TEXT NOT NULL);
             CREATE TABLE file_tags (file_id INTEGER PRIMARY KEY REFERENCES files(file_id),
                 title TEXT, artist TEXT, album TEXT, track_no INTEGER, disc_no INTEGER,
                 has_art INTEGER NOT NULL DEFAULT 0, scanned_at INTEGER NOT NULL);
             CREATE TABLE recordings (mbid TEXT PRIMARY KEY, title TEXT NOT NULL,
                 length_ms INTEGER, source TEXT NOT NULL);
             CREATE TABLE passages (passage_id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL,
                 kind TEXT NOT NULL, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL,
                 lead_in_ms INTEGER, lead_out_ms INTEGER, gain_db REAL,
                 boundary_src TEXT NOT NULL, fade_in_ms INTEGER NOT NULL DEFAULT 20,
                 fade_out_ms INTEGER NOT NULL DEFAULT 20,
                 fade_in_curve TEXT NOT NULL DEFAULT 'exponential',
                 fade_out_curve TEXT NOT NULL DEFAULT 'exponential');
             CREATE UNIQUE INDEX passages_span ON passages(file_id, kind, start_ms, end_ms);
             CREATE TABLE passage_recordings (passage_id INTEGER NOT NULL, mbid TEXT NOT NULL,
                 weight REAL NOT NULL DEFAULT 1.0, source TEXT NOT NULL,
                 PRIMARY KEY (passage_id, mbid));
             CREATE TABLE flavor (subject_kind TEXT NOT NULL, subject_id TEXT NOT NULL,
                 characteristic TEXT NOT NULL, class TEXT NOT NULL, value REAL NOT NULL,
                 source TEXT NOT NULL, accuracy REAL,
                 PRIMARY KEY (subject_kind, subject_id, characteristic, class));",
        )
        .unwrap();
        c
    }

    fn one_encoding_bundle(md5: &str, mbid: &str, flavor_value: f64, flavor_source: &str) -> Value {
        doc(&format!(
            r#"{{"payload_version":1,"encodings":[
                {{"audio_md5":"{md5}","bundle_path":"a.wav","format":"wav","duration_ms":1000,
                 "passages":[{{"kind":"radio","start_ms":0,"end_ms":1000,"boundary_src":"x",
                              "recordings":[{{"mbid":"{mbid}","weight":1.0,"source":"s"}}]}}]}}],
                "recordings":[{{"mbid":"{mbid}","title":"t","source":"s",
                    "flavor":[{{"characteristic":"mood_happy","class":"happy",
                                "value":{flavor_value},"source":"{flavor_source}"}}]}}]}}"#
        ))
    }

    /// The identity hasher these tests stand in for the host's. This crate
    /// cannot reach a demuxer `[GDE-AND-045]`, and what is under test here is
    /// that an import verifies with, and records, whatever it is given -- so
    /// the bytes' own hash, cut to `audio_md5`'s length, is enough.
    const TEST_HASHER: Md5Hasher = crate::relink::Hasher {
        hash: |p| sha256_file(p).map(|h| h[..32].to_string()),
        generator: "test@1",
    };

    /// A small audio file for the tests above to import.
    fn write_tiny_wav(path: &std::path::Path) {
        let (sample_rate, num_samples, bits_per_sample, num_channels): (u32, u32, u16, u16) =
            (8000, 100, 16, 1);
        let byte_rate = sample_rate * num_channels as u32 * (bits_per_sample as u32 / 8);
        let block_align = num_channels * (bits_per_sample / 8);
        let data_size = num_samples * block_align as u32;
        let mut buf = Vec::new();
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_size).to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&num_channels.to_le_bytes());
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&byte_rate.to_le_bytes());
        buf.extend_from_slice(&block_align.to_le_bytes());
        buf.extend_from_slice(&bits_per_sample.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_size.to_le_bytes());
        for i in 0..num_samples {
            buf.extend_from_slice(&(((i % 100) as i16) * 100).to_le_bytes());
        }
        std::fs::write(path, &buf).unwrap();
    }

    /// `[SPEC-MESH-080]` The gap `[SPEC-SUI-180]` named, made concrete: a
    /// second bundle arriving for an *already-held* encoding must still let
    /// improved recording-scope data (flavor, here) land -- today's `held`
    /// check `continue`s past the whole encoding, including its credits'
    /// flavor, the moment the file itself is no longer new. A resend of the
    /// *identical* bundle must change nothing (this test's last step covers
    /// that side); this is mainly the other direction: a *different*, newer
    /// bundle for audio already on disk.
    #[test]
    fn a_later_bundle_still_updates_flavor_for_an_already_held_file() {
        let mut c = empty_library();
        let audio_dir = std::env::temp_dir().join(format!("lempi-bundle-test-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);
        // `import()` verifies the payload's claimed audio_md5 against the
        // real file `[SPEC-DF-070]` -- hash it rather than asserting against a
        // value that would only ever agree with itself.
        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();

        let first = one_encoding_bundle(&md5, "m1", 0.5, "computed:x@1");
        let rep1 = import(&mut c, &first, "body1", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert!(rep1.refused.is_empty(), "{:?}", rep1.refused);
        assert_eq!(rep1.outcomes, vec![(md5.clone(), Landed::Imported)]);
        let v1: f64 = c
            .query_row(
                "SELECT value FROM flavor WHERE subject_id='m1' AND characteristic='mood_happy'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v1, 0.5);

        // Same encoding, a later Vipunen run with an improved (still
        // non-manual) flavor value for the same recording.
        let second = one_encoding_bundle(&md5, "m1", 0.9, "computed:x@2");
        let rep2 = import(&mut c, &second, "body2", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert!(rep2.refused.is_empty(), "{:?}", rep2.refused);
        assert_eq!(rep2.outcomes, vec![(md5, Landed::Already)],
            "the file itself is unchanged -- Already is correct");

        let v2: f64 = c
            .query_row(
                "SELECT value FROM flavor WHERE subject_id='m1' AND characteristic='mood_happy'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v2, 0.9, "an already-held encoding must not gate updates to its recording's data");

        // The same again changes nothing, and so writes nothing.
        let rep3 = import(&mut c, &second, "body3", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep3.rows_written, 0, "an unchanged value is not rewritten");

        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// `[IMPL-UID-052]` A bundle's passage arrives with the hub's own uid, stored as
    /// sent; one that is not its birth key's refuses the import, writing nothing; and a
    /// catalogue whose passages carry no uid imports as it always did.
    #[test]
    fn a_bundles_passage_uid_is_stored_as_sent_and_a_wrong_one_refused() {
        let audio_dir = std::env::temp_dir().join(format!("lempi-bundle-uid-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);
        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();
        // Born on the hub at 0-1200, since edited to 0-1000: the sent uid is the birth's.
        let uid = crate::db::passage_uid(&md5, "radio", 0, 1200, 0).unwrap();
        let with_uid = |uid: &str| {
            let mut d = one_encoding_bundle(&md5, "m1", 0.5, "computed:x@1");
            let p = &mut d["encodings"][0]["passages"][0];
            p["passage_uid"] = Value::String(uid.into());
            p["birth"] = serde_json::json!({"audio_md5": md5, "kind": "radio", "start_ms": 0, "end_ms": 1200, "salt": 0});
            d
        };
        let uid_columns = "ALTER TABLE passages ADD COLUMN passage_uid TEXT; ALTER TABLE passages ADD COLUMN birth_md5 TEXT;
                           ALTER TABLE passages ADD COLUMN birth_kind TEXT; ALTER TABLE passages ADD COLUMN birth_start_ms INTEGER;
                           ALTER TABLE passages ADD COLUMN birth_end_ms INTEGER; ALTER TABLE passages ADD COLUMN birth_salt INTEGER;";

        let mut c = empty_library();
        c.execute_batch(uid_columns).unwrap();
        let rep = import(&mut c, &with_uid(&uid), "u1", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.outcomes, vec![(md5.clone(), Landed::Imported)]);
        let got: (String, i64, i64) = c.query_row("SELECT passage_uid, birth_end_ms, end_ms FROM passages", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
        assert_eq!(got, (uid.clone(), 1200, 1000), "the hub's uid and birth key, not one made from the span here");

        let mut c = empty_library();
        c.execute_batch(uid_columns).unwrap();
        let wrong = crate::db::passage_uid(&md5, "radio", 0, 1000, 0).unwrap();
        assert!(import(&mut c, &with_uid(&wrong), "u2", &audio_dir, true, Some(TEST_HASHER)).is_err(),
                "a uid that is not its birth key's is refused");
        let files: i64 = c.query_row("SELECT count(*) FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(files, 0, "and nothing of the import was written");

        let mut c = empty_library();
        let rep = import(&mut c, &with_uid(&uid), "u3", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.outcomes, vec![(md5, Landed::Imported)], "a catalogue with no uids imports as before");
        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// `[IMPL-UID-061]`: a bundle from before passage uids lands its passage without
    /// one and names the file. A current bundle of the file, sent again, gives it the
    /// hub's uid and birth key -- found by the span the hub holds now, or else the one
    /// it was born at -- and a dry run says it would, writing nothing. A span that is
    /// neither leaves it, still named; a uid not its birth key's is refused; and a
    /// current bundle names nothing.
    #[test]
    fn a_passage_without_its_uid_is_named_and_a_current_resend_fills_it() {
        let audio_dir = std::env::temp_dir().join(format!("lempi-bundle-no-uid-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);
        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();
        let old = one_encoding_bundle(&md5, "m1", 0.5, "computed:x@1");
        // The hub's passage now at `span`, born at `born`, as a current bundle sends it.
        let current = |span: (i64, i64), born: (i64, i64)| {
            let mut d = old.clone();
            let p = &mut d["encodings"][0]["passages"][0];
            p["start_ms"] = span.0.into();
            p["end_ms"] = span.1.into();
            p["passage_uid"] = Value::String(crate::db::passage_uid(&md5, "radio", born.0, born.1, 0).unwrap());
            p["birth"] = serde_json::json!({"audio_md5": md5, "kind": "radio", "start_ms": born.0, "end_ms": born.1, "salt": 0});
            d
        };
        let uid_columns = "ALTER TABLE passages ADD COLUMN passage_uid TEXT; ALTER TABLE passages ADD COLUMN birth_md5 TEXT;
                           ALTER TABLE passages ADD COLUMN birth_kind TEXT; ALTER TABLE passages ADD COLUMN birth_start_ms INTEGER;
                           ALTER TABLE passages ADD COLUMN birth_end_ms INTEGER; ALTER TABLE passages ADD COLUMN birth_salt INTEGER;";
        let held = |c: &Connection| -> (Option<String>, Option<i64>) {
            c.query_row("SELECT passage_uid, birth_end_ms FROM passages", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
        };
        let landed_old = || {
            let mut c = empty_library();
            c.execute_batch(uid_columns).unwrap();
            let rep = import(&mut c, &old, "u-old", &audio_dir, true, Some(TEST_HASHER)).unwrap();
            assert_eq!(rep.outcomes, vec![(md5.clone(), Landed::Imported)]);
            assert_eq!(rep.passages_without_uid, vec![md5.clone()], "an old bundle's file is named");
            assert_eq!(held(&c), (None, None), "and its passage holds no uid");
            c
        };
        let uid_at = |a, b| crate::db::passage_uid(&md5, "radio", a, b, 0).unwrap();

        // At the span the hub holds now.
        let mut c = landed_old();
        let rep = import(&mut c, &current((0, 1000), (0, 1000)), "u1", &audio_dir, false, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.uids_filled, rep.passages_without_uid.len()), (1, 0), "a dry run says it would fill it");
        assert_eq!(held(&c), (None, None), "and writes nothing");
        let rep = import(&mut c, &current((0, 1000), (0, 1000)), "u2", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.outcomes, vec![(md5.clone(), Landed::Already)]);
        assert_eq!((rep.uids_filled, rep.passages_without_uid.len()), (1, 0), "filled, and no longer named");
        assert_eq!(held(&c), (Some(uid_at(0, 1000)), Some(1000)), "the hub's uid and birth key");
        let rep = import(&mut c, &current((0, 1000), (0, 1000)), "u3", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.uids_filled, 0, "a second resend has nothing to fill");

        // The hub has since moved the passage: it is found at the span it was born at.
        let mut c = landed_old();
        let rep = import(&mut c, &current((0, 900), (0, 1000)), "u4", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.uids_filled, 1, "found at its birth span");
        assert_eq!(held(&c).0, Some(uid_at(0, 1000)));

        // Neither span is this one: left as it is, and still named.
        let mut c = landed_old();
        let rep = import(&mut c, &current((0, 900), (0, 950)), "u5", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.uids_filled, rep.passages_without_uid.clone()), (0, vec![md5.clone()]), "not guessed at, still named");
        assert_eq!(held(&c), (None, None));

        // A uid that is not its birth key's is refused, writing nothing.
        let mut c = landed_old();
        let mut wrong = current((0, 1000), (0, 1000));
        wrong["encodings"][0]["passages"][0]["passage_uid"] = Value::String(uid_at(0, 999));
        assert!(import(&mut c, &wrong, "u6", &audio_dir, true, Some(TEST_HASHER)).is_err(), "refused");
        assert_eq!(held(&c), (None, None), "and nothing written");

        // A current bundle on a library without the file names nothing.
        let mut c = empty_library();
        c.execute_batch(uid_columns).unwrap();
        let rep = import(&mut c, &current((0, 1000), (0, 1000)), "u7", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert!(rep.passages_without_uid.is_empty() && rep.uids_filled == 0, "a current bundle names nothing");
        assert_eq!(held(&c).0, Some(uid_at(0, 1000)));
        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// `[SPEC-PL-111]`: a boundary moved on the hub reaches a file already held. The
    /// passage here is found by its uid, not its span, and takes the hub's timing,
    /// so its credit -- matched by span after it -- lands too, where before it was
    /// named unmatched `[SPEC-PL-109]`. A dry run only counts; a resend changes
    /// nothing; a column the payload does not carry is left as it is here; and a
    /// span another passage here already has is left alone, the file named. As the
    /// Pixel 7a held 439 passages at their ends from before 2026-11-06.
    #[test]
    fn a_held_passage_found_by_its_uid_takes_the_hubs_timing() {
        let audio_dir = std::env::temp_dir().join(format!("lempi-bundle-timing-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);
        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();
        let uid = crate::db::passage_uid(&md5, "radio", 0, 1000, 0).unwrap();
        // The hub's passage, born at 0-1000, now at `end`, crediting `mbid`.
        let sent = |end: i64, mbid: &str| {
            let mut d = one_encoding_bundle(&md5, mbid, 0.5, "computed:x@1");
            let p = &mut d["encodings"][0]["passages"][0];
            p["end_ms"] = end.into();
            p["lead_out_ms"] = 40.into();
            p["boundary_src"] = "manual".into();
            p["passage_uid"] = Value::String(uid.clone());
            p["birth"] = serde_json::json!({"audio_md5": md5, "kind": "radio", "start_ms": 0, "end_ms": 1000, "salt": 0});
            d
        };
        let uid_columns = "ALTER TABLE passages ADD COLUMN passage_uid TEXT; ALTER TABLE passages ADD COLUMN birth_md5 TEXT;
                           ALTER TABLE passages ADD COLUMN birth_kind TEXT; ALTER TABLE passages ADD COLUMN birth_start_ms INTEGER;
                           ALTER TABLE passages ADD COLUMN birth_end_ms INTEGER; ALTER TABLE passages ADD COLUMN birth_salt INTEGER;";
        type Timing = (i64, i64, Option<i64>, String, i64);
        let timing = |c: &Connection| -> Timing {
            c.query_row("SELECT start_ms, end_ms, lead_out_ms, boundary_src, fade_in_ms FROM passages WHERE passage_uid = ?1",
                        [&uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).unwrap()
        };
        let credit = |c: &Connection| -> Vec<String> {
            c.prepare("SELECT r.mbid FROM passage_recordings r JOIN passages p USING (passage_id) WHERE p.passage_uid = ?1")
                .unwrap().query_map([&uid], |r| r.get(0)).unwrap().filter_map(Result::ok).collect()
        };
        // Held as the hub had it at its birth, with a fade of this library's own.
        let held = || {
            let mut c = empty_library();
            c.execute_batch(uid_columns).unwrap();
            let rep = import(&mut c, &sent(1000, "m1"), "u0", &audio_dir, true, Some(TEST_HASHER)).unwrap();
            assert_eq!(rep.outcomes, vec![(md5.clone(), Landed::Imported)]);
            c.execute("UPDATE passages SET fade_in_ms = 35, lead_out_ms = NULL, boundary_src = 'x'", []).unwrap();
            c
        };

        let mut c = held();
        let rep = import(&mut c, &sent(900, "m2"), "u1", &audio_dir, false, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.timings_set, 1, "a dry run says it would move it");
        assert_eq!(timing(&c), (0, 1000, None, "x".into(), 35), "and writes nothing");

        let rep = import(&mut c, &sent(900, "m2"), "u2", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.outcomes, vec![(md5.clone(), Landed::Already)]);
        assert_eq!((rep.timings_set, rep.timings_blocked.len()), (1, 0));
        assert_eq!(timing(&c), (0, 900, Some(40), "manual".into(), 35),
                   "the hub's span and what is measured on it; a fade the payload does not carry stays");
        assert_eq!((credit(&c), rep.passage_credits_unmatched.len()), (vec!["m2".to_string()], 0),
                   "its credit, found at the span it now has, lands too");
        let rep = import(&mut c, &sent(900, "m2"), "u3", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.timings_set, 0, "a resend has nothing to move");

        // Another passage here already has the span the hub moved this one to.
        let mut c = held();
        c.execute("INSERT INTO passages (file_id, kind, start_ms, end_ms, boundary_src, passage_uid) \
                   VALUES (1, 'radio', 0, 900, 'x', 'u-other')", []).unwrap();
        let rep = import(&mut c, &sent(900, "m2"), "u4", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.timings_set, rep.timings_blocked.clone()), (0, vec![md5.clone()]), "left alone, and named");
        assert_eq!(timing(&c).1, 1000);
        assert_eq!(credit(&c), ["m2"], "its credit still reaches it, found by its uid");
        let other: i64 = c.query_row("SELECT count(*) FROM passage_recordings r JOIN passages p USING (passage_id) \
                                      WHERE p.passage_uid = 'u-other'", [], |r| r.get(0)).unwrap();
        assert_eq!(other, 0, "and nothing sent for it is written on the passage that has the span");

        // The file here holds no passage of the payload's uid, and one with a uid of
        // its own -- the phone's own cut -- has the span: another passage. Neither
        // its credit nor its hold is the payload's, and the file is named unmatched.
        let mut c = held();
        c.execute("UPDATE passages SET passage_uid = 'u-phone'", []).unwrap();
        let mut d = sent(1000, "m2");
        d["encodings"][0]["passages"][0]["hold"] = "damaged rip".into();
        let rep = import(&mut c, &d, "u5", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        let mine: (Vec<String>, Option<String>) = (
            c.prepare("SELECT mbid FROM passage_recordings").unwrap().query_map([], |r| r.get(0)).unwrap()
                .filter_map(Result::ok).collect(),
            c.query_row("SELECT director_hold FROM passages", [], |r| r.get(0)).unwrap(),
        );
        assert_eq!(mine, (vec!["m1".to_string()], None), "the passage with another uid keeps its own");
        assert_eq!((rep.passage_credits_unmatched, rep.holds_unmatched), (vec![md5.clone()], 1),
                   "and the file is named, so the update is not taken as delivered");
        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// `[IMPL-UID-084]`: a bundle over unlike numbering. The node already numbers other
    /// music 1 and 2, the hub's numbers for this passage among them; a bundle carries no
    /// number at all, so the passage lands under one of the node's own, with the hub's
    /// uid, and its credit on that one. What the node held under 1 and 2 is untouched.
    #[test]
    fn a_bundle_lands_under_the_nodes_own_number_by_its_uid() {
        let audio_dir = std::env::temp_dir().join(format!("lempi-bundle-unlike-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);
        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();
        let uid = crate::db::passage_uid(&md5, "radio", 0, 1000, 0).unwrap();
        let mut d = one_encoding_bundle(&md5, "m1", 0.5, "computed:x@1");
        let p = &mut d["encodings"][0]["passages"][0];
        p["passage_uid"] = Value::String(uid.clone());
        p["birth"] = serde_json::json!({"audio_md5": md5, "kind": "radio", "start_ms": 0, "end_ms": 1000, "salt": 0});
        let text = d.to_string();
        assert!(!text.contains("passage_id") && !text.contains("file_id"), "a bundle carries no number: {text}");

        let mut c = empty_library();
        c.execute_batch(
            "ALTER TABLE passages ADD COLUMN passage_uid TEXT; ALTER TABLE passages ADD COLUMN birth_md5 TEXT;
             ALTER TABLE passages ADD COLUMN birth_kind TEXT; ALTER TABLE passages ADD COLUMN birth_start_ms INTEGER;
             ALTER TABLE passages ADD COLUMN birth_end_ms INTEGER; ALTER TABLE passages ADD COLUMN birth_salt INTEGER;
             INSERT INTO files VALUES (1, 'other', '/o.mp3', 1, 1.0, 'mp3', 9000, 't', 't');
             INSERT INTO passages (passage_id, file_id, kind, start_ms, end_ms, boundary_src, passage_uid)
                 VALUES (1, 1, 'radio', 0, 4000, 'x', 'u-other-1'), (2, 1, 'radio', 4000, 9000, 'x', 'u-other-2');
             INSERT INTO passage_recordings VALUES (1, 'other-rec', 1.0, 's');",
        )
        .unwrap();
        let before: Vec<(i64, String, i64)> = c.prepare("SELECT passage_id, passage_uid, end_ms FROM passages ORDER BY 1").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().filter_map(Result::ok).collect();
        import(&mut c, &d, "u1", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        let here: i64 = c.query_row("SELECT passage_id FROM passages WHERE passage_uid = ?1", [&uid], |r| r.get(0)).unwrap();
        assert!(here > 2, "under a number of the node's own: {here}");
        let credit: Vec<String> = c.prepare("SELECT mbid FROM passage_recordings WHERE passage_id = ?1").unwrap()
            .query_map([here], |r| r.get(0)).unwrap().filter_map(Result::ok).collect();
        assert_eq!(credit, ["m1"], "its credit on that number");
        let after: Vec<(i64, String, i64)> = c.prepare("SELECT passage_id, passage_uid, end_ms FROM passages WHERE passage_id <= 2 ORDER BY 1").unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().filter_map(Result::ok).collect();
        assert_eq!(after, before, "and the node's own passages 1 and 2 are as they were");
        let theirs: Vec<String> = c.prepare("SELECT mbid FROM passage_recordings WHERE passage_id = 1").unwrap()
            .query_map([], |r| r.get(0)).unwrap().filter_map(Result::ok).collect();
        assert_eq!(theirs, ["other-rec"], "with their own credits");
        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// `[SPEC-HOLD-080]` A hold travels: onto a passage arriving with it, and
    /// onto one already here, matched by exact span. `empty_library()` has no
    /// `director_hold` -- every speaker's library as of 2026-10-01.
    #[test]
    fn a_hold_reaches_a_new_passage_and_one_already_here() {
        let mut c = empty_library();
        let audio_dir = std::env::temp_dir().join(format!("lempi-bundle-hold-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);
        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();
        let with_hold = |hold: &str, end_ms: i64| {
            let mut d = one_encoding_bundle(&md5, "m1", 0.5, "computed:x@1");
            let p = &mut d["encodings"][0]["passages"][0];
            p["hold"] = Value::String(hold.into());
            p["end_ms"] = Value::from(end_ms);
            d
        };
        let hold_now = |c: &Connection| -> Option<String> {
            c.query_row("SELECT director_hold FROM passages", [], |r| r.get(0)).unwrap()
        };

        let rep = import(&mut c, &with_hold("rip damaged", 1000), "b1", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.outcomes, vec![(md5.clone(), Landed::Imported)]);
        assert_eq!(hold_now(&c).as_deref(), Some("rip damaged"), "arrives with its passage");

        // A person's release, sent later, reaches the passage already here.
        let rep = import(&mut c, &with_hold("", 1000), "b2", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.outcomes, vec![(md5.clone(), Landed::Already)]);
        assert_eq!((rep.holds_set, rep.holds_unmatched), (1, 0));
        assert_eq!(hold_now(&c).as_deref(), Some(""));

        // The same again changes nothing, and says so.
        let rep = import(&mut c, &with_hold("", 1000), "b3", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.holds_set, 0);

        // A dry run counts and writes nothing.
        let rep = import(&mut c, &with_hold("held again", 1000), "b4", &audio_dir, false, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.holds_set, 1);
        assert_eq!(hold_now(&c).as_deref(), Some(""));

        // A span this library has no passage of is left alone, not guessed at.
        let rep = import(&mut c, &with_hold("held", 999), "b5", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.holds_set, rep.holds_unmatched), (0, 1));
        assert_eq!(hold_now(&c).as_deref(), Some(""));

        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// `[SPEC-PL-108]` A re-identified passage reaches a file already here: its
    /// recordings follow the sender's, matched by exact span, as a hold does.
    /// The case of 2026-10-14 -- a second disc catalogued as its first disc's
    /// songs, re-linked on Vipunen -- whose correction a resend could not carry.
    #[test]
    fn a_held_files_credits_follow_the_sender() {
        let mut c = empty_library();
        let audio_dir = std::env::temp_dir().join(format!("lempi-bundle-reid-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);
        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();
        let credited = |c: &Connection| -> Vec<String> {
            let mut s = c.prepare("SELECT mbid FROM passage_recordings ORDER BY mbid").unwrap();
            s.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
        };
        let as_m2 = |end_ms: i64| {
            let mut d = one_encoding_bundle(&md5, "m2", 0.5, "computed:x@1");
            d["encodings"][0]["passages"][0]["end_ms"] = Value::from(end_ms);
            d
        };

        let rep = import(&mut c, &one_encoding_bundle(&md5, "m1", 0.5, "computed:x@1"), "b1", &audio_dir, true,
                         Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.outcomes, vec![(md5.clone(), Landed::Imported)]);
        assert_eq!(credited(&c), vec!["m1"]);

        // A dry run counts, and writes nothing.
        let rep = import(&mut c, &as_m2(1000), "b2", &audio_dir, false, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.passage_credits_set, credited(&c)), (1, vec!["m1".to_string()]));

        // The correction lands on the passage already here, and only once.
        let rep = import(&mut c, &as_m2(1000), "b3", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.outcomes, vec![(md5.clone(), Landed::Already)]);
        assert_eq!((rep.passage_credits_set, credited(&c)), (1, vec!["m2".to_string()]), "the wrong credit is gone");
        let title: String = c.query_row("SELECT title FROM recordings WHERE mbid='m2'", [], |r| r.get(0)).unwrap();
        assert_eq!(title, "t", "and the recording it names is here");
        let rep = import(&mut c, &as_m2(1000), "b4", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.passage_credits_set, 0, "the same again changes nothing");

        // A boundary moved where the bundle was made: left alone, and the file named.
        let rep = import(&mut c, &as_m2(999), "b5", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.passage_credits_set, rep.passage_credits_unmatched.clone()), (0, vec![md5.clone()]));
        assert_eq!(credited(&c), vec!["m2"]);

        // A passage the payload gives no recordings for says nothing.
        let mut silent = as_m2(1000);
        silent["encodings"][0]["passages"][0].as_object_mut().unwrap().remove("recordings");
        let rep = import(&mut c, &silent, "b6", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.passage_credits_set, credited(&c)), (0, vec!["m2".to_string()]));

        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// `[SPEC-SC-125]` A file's release arrives with it, reaches a file already
    /// here, and is written only when it changes.
    #[test]
    fn a_files_release_arrives_and_follows_a_change() {
        let mut c = empty_library();
        let audio_dir = std::env::temp_dir().join(format!("lempi-bundle-filerel-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);
        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();
        let with = |rel: &str| {
            let mut d = one_encoding_bundle(&md5, "m1", 0.5, "computed:x@1");
            d["encodings"][0]["release"] = doc(&format!(r#"{{"mbid":"{rel}","source":"cd:import"}}"#));
            d
        };
        let now = |c: &Connection| -> String {
            c.query_row("SELECT release_mbid FROM file_releases", [], |r| r.get(0)).unwrap()
        };
        let rep = import(&mut c, &with("twelve"), "b1", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.file_releases, now(&c)), (1, "twelve".into()), "arrives with its file");
        let rep = import(&mut c, &with("twelve"), "b2", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.file_releases, 0, "the same again writes nothing");
        let rep = import(&mut c, &with("essential"), "b3", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.file_releases, now(&c)), (1, "essential".into()), "a correction reaches a file already here");
        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// `[SPEC-AGN-062]` A file the CD import marked arrives marked, so the
    /// speaker trims it as the hub does; one sent without the mark is
    /// decoded as it always was, and a later send carrying it reaches a file
    /// already here.
    #[test]
    fn a_gapless_file_arrives_gapless_and_an_unmarked_one_does_not() {
        let mut c = empty_library();
        let audio_dir = std::env::temp_dir().join(format!("lempi-bundle-gapless-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);
        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();
        let gapless = |c: &Connection| -> Option<i64> {
            c.query_row("SELECT gapless FROM files", [], |r| r.get(0)).unwrap()
        };
        let plain = one_encoding_bundle(&md5, "m1", 0.5, "computed:x@1");
        import(&mut c, &plain, "b1", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(gapless(&c), None, "unmarked: decoded as always");
        let mut marked = plain.clone();
        marked["encodings"][0]["gapless"] = Value::Bool(true);
        let rep = import(&mut c, &marked, "b2", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.outcomes, vec![(md5.clone(), Landed::Already)]);
        assert_eq!(gapless(&c), Some(1), "the mark reaches a file already here");
        import(&mut c, &plain, "b3", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(gapless(&c), Some(1), "and a send without it says nothing, so leaves it");
        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// `[SPEC-PL-054]` A recording's artists land: the artist and the credit,
    /// each where absent -- on a new file, and on one already here, which is
    /// how the 49 files sent artist-less on 2026-10-01 are repaired.
    #[test]
    fn a_recordings_artists_are_credited_and_a_local_credit_is_kept() {
        let mut c = empty_library();
        let audio_dir = std::env::temp_dir().join(format!("lempi-bundle-credit-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);
        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();
        let mut d = one_encoding_bundle(&md5, "m1", 0.5, "computed:x@1");
        d["recordings"][0]["artists"] = doc(
            r#"[{"mbid":"a1","name":"Cyndi Lauper","sort_name":"Lauper, Cyndi","weight":1.0,"source":"musicbrainz"},
                {"mbid":"a2","name":null,"sort_name":null,"weight":1.0,"source":"musicbrainz"}]"#);
        let credits = |c: &Connection| -> Vec<(String, f64)> {
            let mut s = c.prepare("SELECT artist_mbid, weight FROM recording_artists WHERE mbid='m1' ORDER BY 1").unwrap();
            s.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
        };

        let rep = import(&mut c, &d, "b1", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.credits, 1);
        assert_eq!(credits(&c), vec![("a1".to_string(), 1.0)], "an artist no one can name is not credited");
        let name: String = c.query_row("SELECT name FROM artists WHERE mbid='a1'", [], |r| r.get(0)).unwrap();
        assert_eq!(name, "Cyndi Lauper");

        // Already here, its credit gone (as on the speakers): a resend restores it.
        c.execute("DELETE FROM recording_artists", []).unwrap();
        let rep = import(&mut c, &d, "b2", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!(rep.outcomes, vec![(md5.clone(), Landed::Already)]);
        assert_eq!((rep.credits, credits(&c)), (1, vec![("a1".to_string(), 1.0)]));

        // A credit this library has is its own: not overwritten.
        c.execute("UPDATE recording_artists SET weight=0.5", []).unwrap();
        let rep = import(&mut c, &d, "b3", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.credits, credits(&c)), (0, vec![("a1".to_string(), 0.5)]));

        // `[REQ-VIS-182]` A sort name this artist lacks is filled; one it has
        // is kept.
        let sort = |c: &Connection| -> Option<String> {
            c.query_row("SELECT sort_name FROM artists WHERE mbid='a1'", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(sort(&c).as_deref(), Some("Lauper, Cyndi"), "arrives with a new artist");
        c.execute("UPDATE artists SET sort_name=NULL", []).unwrap();
        let rep = import(&mut c, &d, "b4", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.sort_names, sort(&c).as_deref()), (1, Some("Lauper, Cyndi")));
        c.execute("UPDATE artists SET sort_name='Mine'", []).unwrap();
        let rep = import(&mut c, &d, "b5", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert_eq!((rep.sort_names, sort(&c).as_deref()), (0, Some("Mine")));

        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// A dry run on a library from before holds adds no column, and still
    /// counts what an `--apply` would set.
    #[test]
    fn a_dry_run_on_a_library_without_holds_counts_without_adding_the_column() {
        let mut c = empty_library();
        c.execute_batch("INSERT INTO files VALUES (1,'m5','/a.wav',1,0,'wav',1000,'x','x');
                         INSERT INTO passages (file_id,kind,start_ms,end_ms,boundary_src) VALUES (1,'radio',0,1000,'x');")
            .unwrap();
        let mut d = one_encoding_bundle("m5", "m1", 0.5, "computed:x@1");
        d["encodings"][0]["passages"][0]["hold"] = Value::String("rip damaged".into());
        let rep = import(&mut c, &d, "b", std::path::Path::new("/nowhere"), false, None).unwrap();
        assert_eq!((rep.holds_set, rep.holds_unmatched), (1, 0));
        let col: bool = c
            .prepare("SELECT 1 FROM pragma_table_info('passages') WHERE name='director_hold'")
            .unwrap()
            .exists([])
            .unwrap();
        assert!(!col, "a dry run writes nothing, a column included");
    }

    /// `[SPEC-RLK-150]` precondition 3: an imported row records *what hashed
    /// it*, and a row written before the column existed stays `NULL`.
    ///
    /// `empty_library()` builds `files` without `md5_generator`, which is
    /// exactly the library this migration exists for -- so this also proves
    /// the `ALTER TABLE` runs and that the pre-existing row beside it is not
    /// back-annotated.
    #[test]
    fn an_imported_file_records_which_hasher_produced_its_audio_md5() {
        let mut c = empty_library();
        let audio_dir =
            std::env::temp_dir().join(format!("lempi-bundle-gen-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);

        // A row that predates the column, written directly rather than through
        // `import` -- the 5,705 incumbent values, in miniature.
        c.execute(
            "INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,\
             first_seen,last_seen) VALUES (99,'older','/gone.mp3',1,1.0,'mp3',1000,'t','t')",
            [],
        )
        .unwrap();

        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();
        let doc = one_encoding_bundle(&md5, "m1", 0.5, "computed:x@1");
        let rep = import(&mut c, &doc, "body", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        assert!(rep.refused.is_empty(), "{:?}", rep.refused);

        let stored: Option<String> = c
            .query_row("SELECT md5_generator FROM files WHERE audio_md5 = ?1", params![md5], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(stored.as_deref(), Some(TEST_HASHER.generator),
            "the importer must record the hasher it actually used");

        let older: Option<String> = c
            .query_row("SELECT md5_generator FROM files WHERE audio_md5 = 'older'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(older, None,
            "a row written before the column must stay NULL -- no back-annotation");

        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// The other side of the same gap: a `manual` flavor value must survive
    /// a later bundle's computed one, exactly as it already does on a fresh
    /// import (`upsert_recording`'s own check) -- proven here for the
    /// already-held-encoding path specifically, since that is the path the
    /// fix above adds a second call site to.
    #[test]
    fn a_manual_flavor_value_survives_a_later_computed_bundle_even_when_the_file_is_already_held() {
        let mut c = empty_library();
        let audio_dir = std::env::temp_dir().join(format!("lempi-bundle-test2-{}", std::process::id()));
        std::fs::create_dir_all(&audio_dir).unwrap();
        let audio_path = audio_dir.join("a.wav");
        write_tiny_wav(&audio_path);
        let md5 = (TEST_HASHER.hash)(&audio_path).unwrap();

        let first = one_encoding_bundle(&md5, "m2", 0.5, "computed:x@1");
        import(&mut c, &first, "body1", &audio_dir, true, Some(TEST_HASHER)).unwrap();
        // A listener corrects it locally, same as `upsert_recording`'s own
        // fresh-import test would exercise on the first pass.
        c.execute(
            "UPDATE flavor SET value=1.0, source='manual' \
             WHERE subject_id='m2' AND characteristic='mood_happy'",
            [],
        )
        .unwrap();

        let second = one_encoding_bundle(&md5, "m2", 0.1, "computed:x@2");
        import(&mut c, &second, "body2", &audio_dir, true, Some(TEST_HASHER)).unwrap();

        let (v, src): (f64, String) = c
            .query_row(
                "SELECT value, source FROM flavor WHERE subject_id='m2' AND characteristic='mood_happy'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((v, src.as_str()), (1.0, "manual"), "manual outranks a later computed value here too");

        std::fs::remove_dir_all(&audio_dir).ok();
    }

    /// `[SPEC-PL-032]` The cross-language conformance fixture: Vipunen's
    /// `tools/test_payload.py` checks the same file with `compatible()`, and
    /// this checks it with `unacceptable()` -- one file, both implementations,
    /// per `fixtures/payload/README.md`'s own stated purpose.
    #[test]
    fn the_fade_fields_fixture_is_accepted_by_the_rust_side_too() {
        // Three levels, not two: this file is `player/core/src/`, and the
        // fixture Vipunen checks the same way is at the repository root.
        let text = include_str!("../../../fixtures/payload/09-fade-fields.json");
        let d: Value = serde_json::from_str(text).unwrap();
        assert_eq!(unacceptable(&d), Vec::<String>::new());
        let p = &d["encodings"][0]["passages"][0];
        assert_eq!(fade_ms(p, "fade_in_ms"), 15);
        assert_eq!(fade_ms(p, "fade_out_ms"), 1200);
        assert_eq!(fade_curve(p, "fade_in_curve"), "linear");
        assert_eq!(fade_curve(p, "fade_out_curve"), "cosine");
    }

    /// `fixtures/payload/`, relative to this crate.
    fn fixture_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/payload")
    }

    /// The README's "Expected outcomes" table, read as the one statement of
    /// what each committed fixture must do: `(file, accept)` for every row
    /// that names a `.json` file. Rows 05--07 are built at test time and name
    /// none. `tools/test_payload.py` reads the same table the same way, so a
    /// verdict is written once and both implementations are held to it.
    fn fixture_verdicts() -> Vec<(String, bool)> {
        let readme = include_str!("../../../fixtures/payload/README.md");
        let mut out = Vec::new();
        for line in readme.lines() {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            if cells.len() < 4 {
                continue;
            }
            let file = cells[2].trim_matches('`');
            if !(file.ends_with(".json") && cells[2].starts_with('`')) {
                continue;
            }
            let accept = if cells[3].starts_with("**Accept") {
                true
            } else if cells[3].starts_with("**Reject") {
                false
            } else {
                panic!("README row for {file} states neither **Accept nor **Reject: {line}");
            };
            out.push((file.to_string(), accept));
        }
        out
    }

    /// Every committed fixture against its stated verdict, and every fixture
    /// with one: a file added without a row, or a row whose file is gone,
    /// fails here rather than going unrun. Until 2026-12-10 this side read
    /// only `09`, and `02`, `03`, `04` and `08` were run by neither side.
    #[test]
    fn every_committed_fixture_meets_its_readme_verdict() {
        let verdicts = fixture_verdicts();
        assert!(verdicts.len() >= 6, "read {} verdicts from the README; the table parse is broken", verdicts.len());
        let mut on_disk: Vec<String> = std::fs::read_dir(fixture_dir())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".json"))
            .collect();
        on_disk.sort();
        let mut named: Vec<String> = verdicts.iter().map(|(f, _)| f.clone()).collect();
        named.sort();
        assert_eq!(on_disk, named, "fixtures on disk and README rows must name the same files");
        for (file, accept) in verdicts {
            let text = std::fs::read_to_string(fixture_dir().join(&file)).unwrap();
            let d: Value = serde_json::from_str(&text).unwrap();
            let why = unacceptable(&d);
            assert_eq!(why.is_empty(), accept, "{file}: expected accept={accept}, got {why:?}");
        }
    }

    /// Fixture `08`'s second half, which acceptance cannot show: the one
    /// value it changes is **not applied** where the receiver holds it as
    /// `manual` `[SPEC-DF-070]`. The files are held already, so no audio is
    /// needed -- `[SPEC-MESH-080]`'s path for recording-scope data.
    #[test]
    fn fixture_08_does_not_overwrite_a_manual_value() {
        let read = |f: &str| -> Value {
            serde_json::from_str(&std::fs::read_to_string(fixture_dir().join(f)).unwrap()).unwrap()
        };
        let (base, changed) = (read("01-valid-four-tracks.json"), read("08-would-overwrite-manual.json"));
        // The value 08 changes, found by comparison rather than restated here.
        let mut diff = Vec::new();
        for (r0, r8) in base["recordings"].as_array().unwrap().iter().zip(changed["recordings"].as_array().unwrap()) {
            for (f0, f8) in r0["flavor"].as_array().unwrap().iter().zip(r8["flavor"].as_array().unwrap()) {
                if f0["value"] != f8["value"] {
                    diff.push((str_of(r0, "mbid"), str_of(f0, "characteristic"), str_of(f0, "class"),
                               f0["value"].as_f64().unwrap()));
                }
            }
        }
        assert_eq!(diff.len(), 1, "08 is documented as one changed value: {diff:?}");
        let (mbid, ch, class, kept) = diff.remove(0);

        let mut c = empty_library();
        for (i, e) in base["encodings"].as_array().unwrap().iter().enumerate() {
            c.execute(
                "INSERT INTO files (file_id, audio_md5, path, size_bytes, mtime, format, duration_ms,
                                    first_seen, last_seen) VALUES (?1, ?2, 'held', 1, 0, 'flac', 1000, 'x', 'x')",
                params![i as i64 + 1, str_of(e, "audio_md5")],
            )
            .unwrap();
        }
        let dir = std::env::temp_dir();
        import(&mut c, &base, "01", &dir, true, None).unwrap();
        c.execute(
            "UPDATE flavor SET source='manual' WHERE subject_id=?1 AND characteristic=?2 AND class=?3",
            params![mbid, ch, class],
        )
        .unwrap();
        let rep = import(&mut c, &changed, "08", &dir, true, None).unwrap();
        assert!(rep.refused.is_empty(), "08 is accepted: {:?}", rep.refused);
        let (v, src): (f64, String) = c
            .query_row(
                "SELECT value, source FROM flavor WHERE subject_id=?1 AND characteristic=?2 AND class=?3",
                params![mbid, ch, class],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((v, src.as_str()), (kept, "manual"), "a manual value must survive fixture 08");
    }

    /// `one_encoding_bundle` with a byte hash on its encoding `[SPEC-PL-087]`.
    fn with_sha256(mut d: Value, sha256: &str) -> Value {
        d["encodings"][0]["sha256"] = Value::String(sha256.into());
        d
    }

    /// A fresh directory holding the tiny WAV, and the hash of its bytes.
    fn one_file(tag: &str) -> (PathBuf, String) {
        let dir = std::env::temp_dir().join(format!("lempi-bundle-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        write_tiny_wav(&dir.join("a.wav"));
        let sha = sha256_file(&dir.join("a.wav")).unwrap();
        (dir, sha)
    }

    /// FIPS 180-2's own example, so the hex form is proven and not merely
    /// self-consistent: a hasher agreeing with itself would pass every other
    /// test here.
    #[test]
    fn the_byte_hash_is_standard_sha256() {
        let dir = std::env::temp_dir().join(format!("lempi-sha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("abc"), b"abc").unwrap();
        assert_eq!(sha256_file(&dir.join("abc")).unwrap(),
                   "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The phone's case `[REQ-AND-230]`: no hasher, so the byte hash is the
    /// check, and a matching file lands with `audio_md5` as sent and no
    /// hasher claimed for it.
    #[test]
    fn without_a_hasher_a_matching_byte_hash_is_enough() {
        let mut c = empty_library();
        let (dir, sha) = one_file("phone");
        let doc = with_sha256(one_encoding_bundle("sent-md5", "m1", 0.5, "computed:x@1"), &sha);
        let rep = import(&mut c, &doc, "body", &dir, true, None).unwrap();
        assert_eq!(rep.outcomes, vec![("sent-md5".to_string(), Landed::Imported)]);
        let gen: Option<String> = c
            .query_row("SELECT md5_generator FROM files WHERE audio_md5='sent-md5'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(gen, None, "nothing here hashed audio_md5, so no hasher may be recorded");
        // Kept, so a phone can recognise the file by its bytes again
        // `[REQ-AND-260]` -- in a column the import added to a table that
        // predated it.
        let stored: Option<String> = c
            .query_row("SELECT sha256 FROM files WHERE audio_md5='sent-md5'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stored.as_deref(), Some(sha.as_str()));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Bytes that disagree are corrupt on every host, hasher or not -- and
    /// nothing is written for them.
    #[test]
    fn a_byte_hash_that_disagrees_is_corrupt() {
        let mut c = empty_library();
        let (dir, sha) = one_file("wrong");
        let wrong = format!("{}0", &sha[..63]);
        let wrong = if wrong == sha { format!("{}1", &sha[..63]) } else { wrong };
        let doc = with_sha256(one_encoding_bundle("sent-md5", "m1", 0.5, "computed:x@1"), &wrong);
        let rep = import(&mut c, &doc, "body", &dir, true, None).unwrap();
        assert_eq!(rep.outcomes, vec![("sent-md5".to_string(), Landed::Corrupt {
            expected: format!("sha256 {wrong}"),
            found: format!("sha256 {sha}"),
        })]);
        let n: i64 = c.query_row("SELECT count(*) FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Neither hash available: reported, not written, and not called corrupt
    /// -- nothing disagreed; nothing could be asked.
    #[test]
    fn a_file_nothing_here_can_check_is_not_trusted() {
        let mut c = empty_library();
        let (dir, _) = one_file("neither");
        let doc = one_encoding_bundle("sent-md5", "m1", 0.5, "computed:x@1");
        let rep = import(&mut c, &doc, "body", &dir, true, None).unwrap();
        assert!(matches!(rep.outcomes.as_slice(), [(_, Landed::Unverifiable { .. })]),
                "{:?}", rep.outcomes);
        let n: i64 = c.query_row("SELECT count(*) FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Where there is a hasher, both are asked: matching bytes do not excuse an
    /// `audio_md5` the file does not have.
    #[test]
    fn with_a_hasher_audio_md5_is_still_checked_after_the_bytes() {
        let mut c = empty_library();
        let (dir, sha) = one_file("both");
        let doc = with_sha256(one_encoding_bundle("not-its-md5", "m1", 0.5, "computed:x@1"), &sha);
        let rep = import(&mut c, &doc, "body", &dir, true, Some(TEST_HASHER)).unwrap();
        assert!(matches!(rep.outcomes.as_slice(), [(_, Landed::Corrupt { .. })]),
                "{:?}", rep.outcomes);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `[SPEC-PL-097]`, `[SPEC-RLK-155]`: a file held under a retired key is
    /// re-keyed wherever that key keys a row, its passages untouched; a key
    /// held in both forms is left alone; a key not held is ignored; the pair
    /// is recorded; and a second import finds nothing left to do. A dry run
    /// writes nothing.
    #[test]
    fn a_retired_key_is_rewritten_wherever_it_keys_a_row() {
        let library = || {
            let c = empty_library();
            c.execute_batch(
                "CREATE TABLE lowlevel_cache (audio_md5 TEXT NOT NULL, start_ms INTEGER NOT NULL,
                     end_ms INTEGER NOT NULL, data TEXT, PRIMARY KEY (audio_md5, start_ms, end_ms));
                 INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen)
                     VALUES (7,'old-key','/m/a.mp3',1,1.0,'mp3',1000,'t','t'),
                            (8,'both-old','/m/b.mp3',1,1.0,'mp3',1000,'t','t'),
                            (9,'both-new','/m/c.mp3',1,1.0,'mp3',1000,'t','t');
                 INSERT INTO passages (file_id,kind,start_ms,end_ms,boundary_src) VALUES (7,'radio',0,1000,'x');
                 INSERT INTO lowlevel_cache VALUES ('old-key',0,1000,'d');",
            )
            .unwrap();
            c
        };
        let mut doc = one_encoding_bundle("other-md5", "m1", 0.5, "computed:x@1");
        doc["aliases"] = serde_json::json!([
            {"old": "old-key", "new": "new-key", "generator": "symphonia@0.5.5"},
            {"old": "both-old", "new": "both-new", "generator": "symphonia@0.5.5"},
            {"old": "not-held", "new": "whatever", "generator": "symphonia@0.5.5"},
        ]);
        let dir = std::env::temp_dir().join(format!("lempi-aliases-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let mut dry = library();
        assert_eq!(import(&mut dry, &doc, "body", &dir, false, None).unwrap().rekeyed, 0);
        let k: String = dry.query_row("SELECT audio_md5 FROM files WHERE file_id = 7", [], |r| r.get(0)).unwrap();
        assert_eq!(k, "old-key", "a dry run writes nothing");

        let mut c = library();
        assert_eq!(import(&mut c, &doc, "body", &dir, true, None).unwrap().rekeyed, 1);
        let keys: Vec<(i64, String)> = c
            .prepare("SELECT file_id, audio_md5 FROM files ORDER BY file_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        assert_eq!(keys, vec![(7, "new-key".into()), (8, "both-old".into()), (9, "both-new".into())]);
        let cache: Vec<String> = c
            .prepare("SELECT audio_md5 FROM lowlevel_cache")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        assert_eq!(cache, vec!["new-key".to_string()], "the cache follows its file");
        let p: i64 = c.query_row("SELECT count(*) FROM passages WHERE file_id = 7", [], |r| r.get(0)).unwrap();
        assert_eq!(p, 1, "rows keyed by file id are not touched");
        let recorded: Vec<(String, String, String)> = c
            .prepare("SELECT old_md5, new_md5, generator FROM audio_md5_aliases")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        assert_eq!(recorded, vec![("old-key".into(), "new-key".into(), "symphonia@0.5.5".into())]);
        assert_eq!(import(&mut c, &doc, "body", &dir, true, None).unwrap().rekeyed, 0, "idempotent");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `one_encoding_bundle` with words on its recording `[SPEC-LYR-025]`.
    fn with_lyrics(mut d: Value, text: &str, source: &str, at: &str) -> Value {
        d["recordings"][0]["lyrics"] =
            serde_json::json!({"text": text, "source": source, "fetched_at": at});
        d
    }

    fn words(c: &Connection, mbid: &str) -> Option<(String, String)> {
        c.query_row("SELECT text, source FROM lyrics WHERE mbid = ?1", params![mbid], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .ok()
    }

    /// Lyrics reach the receiver's own database `[REQ-AND-202]`; a newer
    /// fetch replaces them, an older or equal one does not, and a `manual`
    /// text is never replaced `[SPEC-DF-070]`.
    #[test]
    fn lyrics_arrive_with_their_recording_and_rank_by_provenance_then_recency() {
        let mut c = empty_library();
        let (dir, sha) = one_file("lyrics");
        let base = || with_sha256(one_encoding_bundle("md5-l", "m1", 0.5, "computed:x@1"), &sha);

        let first = with_lyrics(base(), "old words", "mulibplay", "2026-09-01T00:00:00+00:00");
        import(&mut c, &first, "b", &dir, true, None).unwrap();
        assert_eq!(words(&c, "m1"), Some(("old words".into(), "mulibplay".into())));

        let stale = with_lyrics(base(), "stale", "mulibplay", "2026-08-01T00:00:00+00:00");
        import(&mut c, &stale, "b", &dir, true, None).unwrap();
        assert_eq!(words(&c, "m1").unwrap().0, "old words", "an older fetch is not news");

        let newer = with_lyrics(base(), "new words", "mulibplay", "2026-09-20T00:00:00+00:00");
        import(&mut c, &newer, "b", &dir, true, None).unwrap();
        assert_eq!(words(&c, "m1").unwrap().0, "new words", "a corrected source must arrive");

        c.execute("UPDATE lyrics SET source = 'manual' WHERE mbid = 'm1'", []).unwrap();
        let later = with_lyrics(base(), "overwrite?", "mulibplay", "2026-09-24T00:00:00+00:00");
        let rep = import(&mut c, &later, "b", &dir, true, None).unwrap();
        assert_eq!(words(&c, "m1"), Some(("new words".into(), "manual".into())));
        assert_eq!(rep.kept_local, 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn partial_lyrics_are_refused() {
        let mut d = with_lyrics(one_encoding_bundle("a", "m1", 0.5, "s"), "w", "s", "t");
        d["recordings"][0]["lyrics"].as_object_mut().unwrap().remove("fetched_at");
        assert_eq!(unacceptable(&d), vec!["m1: missing lyrics.fetched_at"]);
    }

    /// Present and unusable is refused whole, like a bad duration.
    #[test]
    fn a_malformed_byte_hash_is_refused() {
        for bad in ["\"abc\"", "12", &format!("\"{}\"", "A".repeat(64))] {
            let d = doc(&format!(
                r#"{{"encodings":[
                {{"audio_md5":"a","bundle_path":"a.mp3","format":"mp3","duration_ms":10,"sha256":{bad},
                 "passages":[{{"kind":"radio","start_ms":0,"end_ms":10,"boundary_src":"x"}}]}}]}}"#
            ));
            assert_eq!(unacceptable(&d), vec!["a: encoding.sha256 is not 64 lower-case hex digits"],
                       "{bad}");
        }
    }

    // ---------------------------------------------------- staged import ---

    /// A bundle staged as the phone unpacks one: `payload.json`, and each
    /// file's bytes under `audio/`. Each entry is (audio_md5, bundle_path,
    /// the bytes staged, the sha256 the payload claims -- None for none).
    struct Staged {
        root: PathBuf,
        staging: PathBuf,
        music: PathBuf,
    }

    /// One staged entry: (audio_md5, bundle_path, the bytes staged, the
    /// sha256 the payload claims).
    type Entry<'a> = (&'a str, &'a str, Option<&'a [u8]>, Option<String>);

    fn stage(name: &str, entries: &[Entry]) -> Staged {
        let root = std::env::temp_dir().join(format!("lempi-staged-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (staging, music) = (root.join("staging"), root.join("Music"));
        std::fs::create_dir_all(staging.join("audio")).unwrap();
        std::fs::create_dir_all(&music).unwrap();
        let mut encs = Vec::new();
        for (i, (md5, rel, bytes, sha)) in entries.iter().enumerate() {
            if let Some(b) = bytes {
                let p = staging.join("audio").join(rel);
                if let Some(d) = p.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                std::fs::write(&p, b).unwrap();
            }
            let sha = sha.as_ref().map(|h| format!(r#","sha256":"{h}""#)).unwrap_or_default();
            encs.push(format!(
                r#"{{"audio_md5":"{md5}","bundle_path":"{rel}","format":"wav","duration_ms":1000{sha},
                 "passages":[{{"kind":"radio","start_ms":0,"end_ms":1000,"boundary_src":"x",
                              "recordings":[{{"mbid":"m{i}","weight":1.0,"source":"s"}}]}}]}}"#
            ));
        }
        let recs: Vec<String> =
            (0..entries.len()).map(|i| format!(r#"{{"mbid":"m{i}","title":"t{i}","source":"s"}}"#)).collect();
        std::fs::write(
            staging.join("payload.json"),
            format!(r#"{{"payload_version":1,"encodings":[{}],"recordings":[{}]}}"#, encs.join(","), recs.join(",")),
        )
        .unwrap();
        Staged { root, staging, music }
    }

    fn sha_of(b: &[u8]) -> String {
        use sha2::Digest;
        sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
    }

    /// `[REQ-AND-230]`: a verified file is placed in the music folder and
    /// bound there; a damaged one never reaches it.
    #[test]
    fn staged_import_places_what_verifies_and_nothing_else() {
        let good: &[u8] = b"the bytes as sent";
        let s = stage("verify", &[
            ("md5good", "A/good.wav", Some(good), Some(sha_of(good))),
            ("md5bad", "A/bad.wav", Some(b"damaged in transit"), Some(sha_of(b"the bytes as sent, originally"))),
            ("md5gone", "A/gone.wav", None, Some(sha_of(b"never arrived"))),
            ("md5nohash", "A/nohash.wav", Some(b"unhashed"), None),
        ]);
        let mut c = empty_library();
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert!(r.refused.is_empty(), "{:?}", r.refused);
        assert_eq!(r.imported, 1, "{r:?}");
        assert_eq!(r.corrupt, vec!["A/bad.wav"]);
        assert_eq!(r.missing, vec!["A/gone.wav"]);
        assert_eq!(r.unverifiable, vec!["A/nohash.wav"]);
        assert!(s.music.join("A/good.wav").is_file(), "the verified file is placed");
        assert!(!s.music.join("A/bad.wav").exists(), "a damaged file never reaches shared storage");
        assert!(!s.music.join("A/nohash.wav").exists(), "nor does one that cannot be checked");
        let path: String = c.query_row("SELECT path FROM files WHERE audio_md5='md5good'", [], |r| r.get(0)).unwrap();
        assert_eq!(PathBuf::from(path), s.music.join("A/good.wav"), "and it is bound where it was placed");
        let rows: i64 = c.query_row("SELECT count(*) FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 1, "nothing else was written");
        std::fs::remove_dir_all(&s.root).ok();
    }

    /// `[REQ-AND-240]`: what the library holds is not copied; a byte-identical
    /// file already in place is bound; a different file there is left alone.
    #[test]
    fn staged_import_never_duplicates_or_overwrites() {
        let a: &[u8] = b"already catalogued";
        let b: &[u8] = b"already on the phone";
        let d: &[u8] = b"arriving";
        let s = stage("dup", &[
            ("md5held", "held.wav", Some(a), Some(sha_of(a))),
            ("md5same", "same.wav", Some(b), Some(sha_of(b))),
            ("md5clash", "clash.wav", Some(d), Some(sha_of(d))),
        ]);
        let mut c = empty_library();
        c.execute(
            "INSERT INTO files (audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen) \
             VALUES ('md5held','/elsewhere/held.wav',1,1.0,'wav',1000,'t','t')",
            [],
        )
        .unwrap();
        std::fs::write(s.music.join("same.wav"), b).unwrap();
        std::fs::write(s.music.join("clash.wav"), b"a file the app did not write").unwrap();
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert_eq!(r.already, 1, "{r:?}");
        assert!(!s.music.join("held.wav").exists(), "a held encoding is not copied again");
        assert_eq!(r.reused, 1, "{r:?}");
        assert_eq!(r.imported, 0, "{r:?}");
        let bound: i64 =
            c.query_row("SELECT count(*) FROM files WHERE audio_md5='md5same'", [], |r| r.get(0)).unwrap();
        assert_eq!(bound, 1, "the identical file already there is bound, not copied beside itself");
        assert_eq!(r.conflicts, vec!["clash.wav"]);
        assert_eq!(
            std::fs::read(s.music.join("clash.wav")).unwrap(),
            b"a file the app did not write",
            "a different file is never overwritten"
        );
        let clash: i64 =
            c.query_row("SELECT count(*) FROM files WHERE audio_md5='md5clash'", [], |r| r.get(0)).unwrap();
        assert_eq!(clash, 0);
        std::fs::remove_dir_all(&s.root).ok();
    }

    /// A bundle comes from outside the app: a path may not leave the music
    /// folder, and a refused payload places nothing.
    #[test]
    fn staged_import_keeps_to_the_music_folder_and_refuses_whole() {
        let x: &[u8] = b"escape";
        let s = stage("unsafe", &[("md5esc", "../outside.wav", Some(x), Some(sha_of(x)))]);
        let mut c = empty_library();
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert_eq!(r.unsafe_paths, vec!["../outside.wav"]);
        assert!(!s.root.join("outside.wav").exists(), "nothing written outside the music folder");

        std::fs::write(
            s.staging.join("payload.json"),
            r#"{"payload_version":1,"encodings":[
            {"audio_md5":"a","bundle_path":"a.wav","format":"wav","duration_ms":1000,
             "passages":[{"kind":"radio","start_ms":0,"end_ms":1000,
                          "recordings":[{"mbid":"m","weight":1.0,"source":"s"}]}]}],
            "recordings":[{"mbid":"m","title":"t","source":"s"}]}"#,
        )
        .unwrap();
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert!(r.refused.iter().any(|x| x.contains("boundary_src")), "{r:?}");
        assert_eq!(std::fs::read_dir(&s.music).unwrap().count(), 0, "a refused payload places nothing");
        std::fs::remove_dir_all(&s.root).ok();
    }

    /// `[REQ-AND-250]`: the same audio with rewritten bytes replaces the
    /// phone's copy where it lies; the same bytes are only held already; a
    /// damaged rewrite leaves the phone's copy alone.
    #[test]
    fn staged_import_replaces_a_rewritten_file_in_place() {
        let old: &[u8] = b"audio, with the tags as first sent";
        let new: &[u8] = b"audio, with the tags Vipunen wrote back";
        let s = stage("rewrite", &[
            ("md5re", "re.wav", Some(new), Some(sha_of(new))),
            ("md5same", "same.wav", Some(old), Some(sha_of(old))),
            ("md5dmg", "dmg.wav", Some(b"damaged rewrite"), Some(sha_of(new))),
        ]);
        let mut c = empty_library();
        for (md5, name) in [("md5re", "re.wav"), ("md5same", "same.wav"), ("md5dmg", "dmg.wav")] {
            let held = s.music.join("held").join(name);
            std::fs::create_dir_all(held.parent().unwrap()).unwrap();
            std::fs::write(&held, old).unwrap();
            c.execute(
                "INSERT INTO files (audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen) \
                 VALUES (?1,?2,1,1.0,'wav',1000,'t','t')",
                params![md5, held.to_string_lossy()],
            )
            .unwrap();
        }
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert_eq!(r.replaced, 1, "{r:?}");
        assert_eq!(r.already, 1, "{r:?}");
        assert_eq!(r.corrupt, vec!["dmg.wav"], "{r:?}");
        assert!(r.not_replaced.is_empty(), "{r:?}");
        assert_eq!(std::fs::read(s.music.join("held/re.wav")).unwrap(), new, "replaced where it lies");
        assert!(!s.music.join("re.wav").exists(), "and not kept beside the new copy");
        assert_eq!(std::fs::read(s.music.join("held/same.wav")).unwrap(), old, "the same bytes are left alone");
        assert_eq!(std::fs::read(s.music.join("held/dmg.wav")).unwrap(), old, "a damaged rewrite replaces nothing");
        let (sha, size): (String, i64) = c
            .query_row("SELECT sha256, size_bytes FROM files WHERE audio_md5='md5re'", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!((sha, size), (sha_of(new), new.len() as i64), "the catalogue records the new bytes");
        let leftovers: Vec<_> = std::fs::read_dir(s.music.join("held"))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("lempi-part"))
            .collect();
        assert!(leftovers.is_empty(), "no temporary file is left behind");
        std::fs::remove_dir_all(&s.root).ok();
    }

    /// `[REQ-AND-260]`: a file the phone found for itself, held as tags-only,
    /// is made whole where it lies when a bundle names its bytes -- not
    /// copied into the music folder beside itself.
    #[test]
    fn staged_import_makes_a_found_file_whole_where_it_lies() {
        let bytes: &[u8] = b"a song the phone found in Downloads";
        let s = stage("upgrade", &[("realmd5", "Artist/song.wav", Some(bytes), Some(sha_of(bytes)))]);
        let found = s.root.join("Download").join("song.wav");
        std::fs::create_dir_all(found.parent().unwrap()).unwrap();
        std::fs::write(&found, bytes).unwrap();
        let mut c = empty_library();
        crate::db::ensure_sha256_column(&c);
        c.execute(
            "INSERT INTO files (audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen,sha256) \
             VALUES (?1,?2,1,1.0,'wav',1000,'t','t',?3)",
            params![format!("sha256:{}", sha_of(bytes)), found.to_string_lossy(), sha_of(bytes)],
        )
        .unwrap();
        c.execute(
            "INSERT INTO passages (file_id,kind,start_ms,end_ms,boundary_src) VALUES (1,'radio',0,1000,'found:tags')",
            [],
        )
        .unwrap();
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert_eq!(r.upgraded, 1, "{r:?}");
        assert_eq!(r.imported, 0, "{r:?}");
        assert!(!s.music.join("Artist/song.wav").exists(), "not copied beside itself");
        let (md5, path): (String, String) =
            c.query_row("SELECT audio_md5, path FROM files", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(md5, "realmd5", "it takes Vipunen's identity");
        assert_eq!(PathBuf::from(path), found, "bound where it was found");
        let srcs: Vec<String> = c
            .prepare("SELECT boundary_src FROM passages")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        assert_eq!(srcs, vec!["x"], "the tags-only passage gives way to Vipunen's");
        let credited: i64 = c.query_row("SELECT count(*) FROM passage_recordings", [], |r| r.get(0)).unwrap();
        assert_eq!(credited, 1, "and it now has a recording");
        std::fs::remove_dir_all(&s.root).ok();
    }

    /// `[SPEC-PL-095]`: a payload in parts is imported part by part; one
    /// unacceptable part refuses the whole bundle, before anything is written.
    #[test]
    fn staged_import_takes_a_payload_in_parts_and_refuses_it_whole() {
        let a: &[u8] = b"first part's song";
        let b: &[u8] = b"second part's song";
        let s = stage("parts", &[("md5a", "a.wav", Some(a), Some(sha_of(a)))]);
        let one = std::fs::read_to_string(s.staging.join("payload.json")).unwrap();
        std::fs::remove_file(s.staging.join("payload.json")).unwrap();
        std::fs::write(s.staging.join("payload-001.json"), &one).unwrap();
        std::fs::write(s.staging.join("audio/b.wav"), b).unwrap();
        let two = one.replace("md5a", "md5b").replace("a.wav", "b.wav").replace(&sha_of(a), &sha_of(b));
        std::fs::write(s.staging.join("payload-002.json"), &two).unwrap();

        // A broken second part: nothing from the first may land either.
        let broken = two.replace(r#""boundary_src":"x","#, "");
        std::fs::write(s.staging.join("payload-002.json"), &broken).unwrap();
        let mut c = empty_library();
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert!(r.refused.iter().any(|x| x.starts_with("payload-002.json: ")), "{r:?}");
        let n: i64 = c.query_row("SELECT count(*) FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0, "refused whole: the good first part wrote nothing");
        assert!(!s.music.join("a.wav").exists());

        std::fs::write(s.staging.join("payload-002.json"), &two).unwrap();
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert!(r.refused.is_empty(), "{r:?}");
        assert_eq!(r.imported, 2, "both parts land: {r:?}");
        std::fs::remove_dir_all(&s.root).ok();
    }

    /// A phone file found by its signature -- the same audio in bytes of its
    /// own, a re-tagged copy -- sets up its tags-only row as the scan would.
    fn found_by_audio(c: &Connection, path: &Path, md5: &str, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
        let meta = std::fs::metadata(path).unwrap();
        let mtime = meta.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        crate::db::ensure_sha256_column(c);
        c.execute(
            "INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen,sha256) \
             VALUES (1,?1,?2,?3,?4,'mp3',1000,'t','t',?5)",
            params![md5, path.to_string_lossy(), meta.len() as i64, mtime, sha_of(bytes)],
        )
        .unwrap();
        c.execute("INSERT INTO passages (file_id,kind,start_ms,end_ms,boundary_src) VALUES (1,'radio',0,1000,'found:tags')", [])
            .unwrap();
    }

    /// `[REQ-AND-260]` by audio: the bundle names the phone's tags-only file
    /// by its signature although the bytes differ. It is made whole where it
    /// lies, and keeps the byte hash of the bytes it has, not the sender's.
    #[test]
    fn a_re_tagged_copy_found_by_signature_is_made_whole_where_it_lies() {
        let vipunen: &[u8] = b"vipunen's copy, its own tags";
        let phone: &[u8] = b"the phone's copy, re-tagged, same audio";
        let s = stage("by-audio", &[("the-signature", "song.mp3", None, Some(sha_of(vipunen)))]);
        let found = s.root.join("Found").join("song.mp3");
        let mut c = empty_library();
        found_by_audio(&c, &found, "the-signature", phone);
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert_eq!(r.upgraded, 1, "{r:?}");
        let (path, sha): (String, String) = c
            .query_row("SELECT path, sha256 FROM files WHERE audio_md5 = 'the-signature'", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(path, found.to_string_lossy(), "bound where it lies, not copied");
        assert_eq!(sha, sha_of(phone), "the byte hash of the bytes it has");
        let src: Vec<String> = c
            .prepare("SELECT boundary_src FROM passages")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        assert_eq!(src, vec!["x".to_string()], "Vipunen's passage, and no tags-only one");
        std::fs::remove_dir_all(&s.root).ok();
    }

    /// The same, where the file changed after the scan identified it: asked
    /// again, and left alone when it is no longer that audio.
    #[test]
    fn a_found_file_that_is_no_longer_its_audio_is_left_alone() {
        let s = stage("no-longer", &[("the-signature", "song.mp3", None, Some(sha_of(b"vipunen")))]);
        let found = s.root.join("Found").join("song.mp3");
        let mut c = empty_library();
        found_by_audio(&c, &found, "the-signature", b"what the scan saw");
        std::fs::write(&found, b"edited since, into something else entirely").unwrap();
        let r = import_staged(&mut c, &s.staging, &s.music, Some(TEST_HASHER)).unwrap();
        assert_eq!((r.upgraded, r.changed_since_scan.len()), (0, 1), "{r:?}");
        let tags_only: i64 = c
            .query_row("SELECT count(*) FROM passages WHERE boundary_src = 'found:tags'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(tags_only, 1, "its tags-only entry is left as it was");
        std::fs::remove_dir_all(&s.root).ok();
    }

    /// A release carried by two parts -- its recordings fall in both -- is
    /// one album and one picture, not two of each.
    #[test]
    fn a_release_in_two_parts_is_counted_once() {
        let (one, two): (&[u8], &[u8]) = (b"first file", b"second file");
        let s = stage("two-parts", &[("md5-1", "a.mp3", Some(one), Some(sha_of(one))),
                                     ("md5-2", "b.mp3", Some(two), Some(sha_of(two)))]);
        let front: Vec<u8> = [&[0xFF, 0xD8, 0xFF][..], &[b'x'; 600][..]].concat();
        std::fs::create_dir_all(s.staging.join("covers")).unwrap();
        std::fs::write(s.staging.join("covers").join("r1-front.jpg"), &front).unwrap();
        let whole: Value = serde_json::from_str(&std::fs::read_to_string(s.staging.join("payload.json")).unwrap()).unwrap();
        std::fs::remove_file(s.staging.join("payload.json")).unwrap();
        for n in 0..2 {
            let rec = format!("m{n}");
            let mut doc = serde_json::json!({"payload_version": 1,
                "encodings": [whole["encodings"][n].clone()], "recordings": [whole["recordings"][n].clone()],
                "releases": [{"mbid": "r1", "title": "One", "source": "mb",
                    "tracks": [{"recording": rec, "position": n + 1, "chosen": 1, "source": "mb"}],
                    "cover": {"source": "caa", "fetched_at": "t",
                              "front": {"file": "covers/r1-front.jpg", "sha256": sha_of(&front)}}}]});
            // [REQ-VIS-183]: the first part names the release's credit; the
            // second, as an older Vipunen's would, does not.
            if n == 0 {
                doc["releases"][0]["artist_credit"] = "Various Artists".into();
            }
            std::fs::write(s.staging.join(format!("payload-00{}.json", n + 1)), doc.to_string()).unwrap();
        }
        let mut c = empty_library();
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert_eq!((r.imported, r.releases, r.covers), (2, 1, 1), "{r:?}");
        let tracks: i64 = c.query_row("SELECT count(*) FROM release_recordings", [], |r| r.get(0)).unwrap();
        assert_eq!(tracks, 2, "both parts' tracks, on the one release");
        let credit: Option<String> = c.query_row("SELECT artist_credit FROM releases", [], |r| r.get(0)).unwrap();
        assert_eq!(credit.as_deref(), Some("Various Artists"), "a part without the credit does not erase it");
        std::fs::remove_dir_all(&s.root).ok();
    }


    /// `[SPEC-COV-040]`: a file with no release brings a cover of its own,
    /// stored by its signature; one whose bytes do not match is refused.
    #[test]
    fn a_file_with_no_release_brings_its_own_cover() {
        let root = std::env::temp_dir().join(format!("lempi-file-art-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("covers")).unwrap();
        let front: Vec<u8> = [&[0xFF, 0xD8, 0xFF][..], &[b'o'; 600][..]].concat();
        std::fs::write(root.join("covers").join("file-m1-front.jpg"), &front).unwrap();
        std::fs::write(root.join("covers").join("file-m2-front.jpg"), b"not what was hashed").unwrap();
        let cover = |md5: &str, sha: String| serde_json::json!({"source": "found:embedded", "fetched_at": "t",
            "front": {"file": format!("covers/file-{md5}-front.jpg"), "sha256": sha}});
        let doc = serde_json::json!({"encodings": [
            {"audio_md5": "m1", "cover": cover("m1", sha_of(&front))},
            {"audio_md5": "m2", "cover": cover("m2", sha_of(&front))},
            {"audio_md5": "m3"}]});
        let mut c = empty_library();
        let r = import_releases(&mut c, &doc, &root).unwrap();
        assert_eq!((r.releases, r.covers), (0, 1), "{r:?}");
        assert_eq!(r.bad_covers, vec!["covers/file-m2-front.jpg".to_string()]);
        assert!(r.stored_covers.contains("file:m1/front"), "{:?}", r.stored_covers);
        let (stored, source): (Vec<u8>, String) = c
            .query_row("SELECT front, source FROM file_art WHERE audio_md5='m1'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((stored, source.as_str()), (front, "found:embedded"));
        let n: i64 = c.query_row("SELECT count(*) FROM file_art", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "neither the mismatched cover nor the file without one");
        import_releases(&mut c, &doc, &root).unwrap();
        let n: i64 = c.query_row("SELECT count(*) FROM file_art", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "a second import changes nothing");
        std::fs::remove_dir_all(&root).ok();
    }

    /// `[REQ-AND-205]`: a cover is written beside the audio only where the
    /// folder is that release's alone, and never over a cover already there.
    #[test]
    fn a_cover_goes_only_into_a_folder_that_is_its_release_alone() {
        let root = std::env::temp_dir().join(format!("lempi-cover-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (alone, mixed, covered) = (root.join("alone"), root.join("mixed"), root.join("covered"));
        for d in [&alone, &mixed, &covered] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(covered.join("Folder.jpg"), b"someone else's picture").unwrap();
        let mut c = empty_library();
        c.execute_batch(
            "CREATE TABLE releases (mbid TEXT PRIMARY KEY, title TEXT NOT NULL, release_date TEXT, source TEXT NOT NULL);
             CREATE TABLE release_recordings (release_mbid TEXT NOT NULL, mbid TEXT NOT NULL, position INTEGER,
                 source TEXT NOT NULL, chosen INTEGER DEFAULT 0, PRIMARY KEY (release_mbid, mbid)) WITHOUT ROWID;",
        )
        .unwrap();
        // alone: two files, both r1. mixed: one r1, one r9. covered: r1, with a cover already.
        let files = [(1, alone.join("a.mp3"), "m1"), (2, alone.join("b.mp3"), "m2"),
                     (3, mixed.join("c.mp3"), "m1"), (4, mixed.join("d.mp3"), "m9"),
                     (5, covered.join("e.mp3"), "m1")];
        for (id, path, rec) in &files {
            c.execute(
                "INSERT INTO files (file_id,audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen) \
                 VALUES (?1,?2,?3,1,1.0,'mp3',1000,'t','t')",
                params![id, format!("md5-{id}"), path.to_string_lossy()],
            )
            .unwrap();
            c.execute("INSERT INTO passages (passage_id,file_id,kind,start_ms,end_ms,boundary_src) VALUES (?1,?1,'radio',0,1000,'x')",
                      params![id]).unwrap();
            c.execute("INSERT OR IGNORE INTO recordings (mbid,title,source) VALUES (?1,'t','s')", params![rec]).unwrap();
            c.execute("INSERT INTO passage_recordings (passage_id,mbid,source) VALUES (?1,?2,'s')", params![id, rec]).unwrap();
        }
        c.execute_batch(
            "INSERT INTO releases VALUES ('r9','Nine',NULL,'mb');
             INSERT INTO release_recordings VALUES ('r9','m9',1,'mb',1);",
        )
        .unwrap();
        let front: Vec<u8> = [&[0xFF, 0xD8, 0xFF][..], &[b'f'; 600][..]].concat();
        std::fs::create_dir_all(root.join("covers")).unwrap();
        std::fs::write(root.join("covers").join("r1-front.jpg"), &front).unwrap();
        let doc = serde_json::json!({"releases": [{
            "mbid": "r1", "title": "One", "source": "mb",
            "tracks": [{"recording": "m1", "position": 1, "chosen": 1, "source": "mb"},
                       {"recording": "m2", "position": 2, "chosen": 1, "source": "mb"}],
            "cover": {"source": "caa", "fetched_at": "t",
                      "front": {"file": "covers/r1-front.jpg", "sha256": sha_of(&front)}}}]});
        let mut r = import_releases(&mut c, &doc, &root).unwrap();
        let seen = std::mem::take(&mut r.seen);
        place_covers(&c, &seen, &mut r).unwrap();
        assert_eq!((r.covers, r.covers_placed), (1, 1), "{r:?}");
        assert_eq!(std::fs::read(alone.join("cover.jpg")).unwrap(), front, "the folder that is r1's alone");
        assert!(!mixed.join("cover.jpg").exists(), "two releases share this folder");
        assert!(!covered.join("cover.jpg").exists(), "a cover is here already");
        assert_eq!(std::fs::read(covered.join("Folder.jpg")).unwrap(), b"someone else's picture");
        let mut again = import_releases(&mut c, &doc, &root).unwrap();
        let seen = std::mem::take(&mut again.seen);
        place_covers(&c, &seen, &mut again).unwrap();
        assert_eq!(again.covers_placed, 0, "the cover it wrote is now the folder's own: {again:?}");
        std::fs::remove_dir_all(&root).ok();
    }

    /// `[SPEC-PL-098]`: a phone copy the host has since written with the
    /// system's leave holds Vipunen's bytes while its row still records the
    /// old ones. The import finds it held, and the row follows the file.
    #[test]
    fn a_copy_already_rewritten_brings_its_row_up_to_date() {
        let new: &[u8] = b"vipunen's rewritten file";
        let s = stage("follows", &[("md5-1", "a.mp3", Some(new), Some(sha_of(new)))]);
        let held = s.music.join("a.mp3");
        std::fs::write(&held, new).unwrap();
        let mut c = empty_library();
        crate::db::ensure_sha256_column(&c);
        c.execute(
            "INSERT INTO files (audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen,sha256) \
             VALUES ('md5-1',?1,3,1.0,'mp3',1000,'t','t',?2)",
            params![held.to_string_lossy(), sha_of(b"old")],
        )
        .unwrap();
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert_eq!((r.already, r.replaced, r.refused_replacements.len()), (1, 0, 0), "{r:?}");
        let (sha, size): (String, i64) = c
            .query_row("SELECT sha256, size_bytes FROM files WHERE audio_md5='md5-1'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!((sha, size), (sha_of(new), new.len() as i64));
        std::fs::remove_dir_all(&s.root).ok();
    }

    /// `[SPEC-PL-105]`: releases and their covers land in the catalogue from
    /// a staged bundle -- into a phone's older release tables, whose missing
    /// columns are added. A cover whose bytes do not match is refused; a track
    /// links only a recording the catalogue holds; a second import changes
    /// nothing.
    #[test]
    fn releases_and_verified_covers_land_in_the_catalogue() {
        let audio: &[u8] = b"some audio";
        let s = stage("covers", &[("md5-1", "a.mp3", Some(audio), Some(sha_of(audio)))]);
        let front: Vec<u8> = [&[0xFF, 0xD8, 0xFF][..], &[b'j'; 600][..]].concat();
        std::fs::create_dir_all(s.staging.join("covers")).unwrap();
        std::fs::write(s.staging.join("covers").join("r1-front.jpg"), &front).unwrap();
        std::fs::write(s.staging.join("covers").join("r2-front.jpg"), b"tampered in transit").unwrap();
        let path = s.staging.join("payload.json");
        let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        doc["releases"] = serde_json::json!([
            {"mbid": "r1", "title": "One", "source": "mb", "status": "Official",
             "tracks": [{"recording": "m0", "position": 4, "disc": 1, "chosen": 1, "source": "mb"},
                        {"recording": "not-held", "position": 5, "disc": 1, "chosen": 1, "source": "mb"}],
             "cover": {"source": "caa", "fetched_at": "t",
                       "front": {"file": "covers/r1-front.jpg", "sha256": sha_of(&front)}}},
            {"mbid": "r2", "title": "Two", "source": "mb", "tracks": [],
             "cover": {"source": "caa", "fetched_at": "t",
                       "front": {"file": "covers/r2-front.jpg", "sha256": sha_of(b"the real picture")}}},
        ]);
        std::fs::write(&path, doc.to_string()).unwrap();
        let mut c = empty_library();
        // The phone's shape: four columns, and no `chosen`.
        c.execute_batch(
            "CREATE TABLE releases (mbid TEXT PRIMARY KEY, title TEXT NOT NULL, release_date TEXT, source TEXT NOT NULL);
             CREATE TABLE release_recordings (release_mbid TEXT NOT NULL, mbid TEXT NOT NULL, position INTEGER,
                 source TEXT NOT NULL, PRIMARY KEY (release_mbid, mbid)) WITHOUT ROWID;",
        )
        .unwrap();
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert_eq!((r.imported, r.releases, r.covers), (1, 2, 1), "{r:?}");
        assert_eq!(r.bad_covers, vec!["covers/r2-front.jpg".to_string()]);
        let status: String = c.query_row("SELECT status FROM releases WHERE mbid='r1'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "Official", "a column the old table lacked, added and filled");
        let tracks: Vec<(String, i64)> = c
            .prepare("SELECT mbid, chosen FROM release_recordings")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        assert_eq!(tracks, vec![("m0".to_string(), 1)], "linked only to a recording held");
        let stored: Vec<u8> = c.query_row("SELECT front FROM cover_art WHERE release_mbid='r1'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, front);
        let r2: i64 = c.query_row("SELECT count(*) FROM cover_art WHERE release_mbid='r2'", [], |r| r.get(0)).unwrap();
        assert_eq!(r2, 0, "a cover that does not match is not stored");
        // `[REQ-AND-205]`: the phone's import keeps covers in the archive only.
        assert!(!s.music.join("cover.jpg").exists(), "nothing written beside the audio");
        // Counted by trigger: the same cover again is not rewritten.
        c.execute_batch("CREATE TABLE rewrites (n INTEGER);
                         CREATE TRIGGER cover_rewritten AFTER UPDATE ON cover_art BEGIN INSERT INTO rewrites VALUES (1); END;")
            .unwrap();
        let again = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert_eq!(again.imported, 0, "{again:?}");
        let rewrites: i64 = c.query_row("SELECT count(*) FROM rewrites", [], |r| r.get(0)).unwrap();
        assert_eq!(rewrites, 0, "an unchanged cover is not written again");
        let n: i64 = c.query_row("SELECT count(*) FROM release_recordings", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "idempotent");
        std::fs::remove_dir_all(&s.root).ok();
    }

    /// `[SPEC-CDI-098]` An arriving chosen release is the recording's one
    /// chosen release: a compilation chosen before is chosen no longer.
    #[test]
    fn an_arriving_chosen_release_replaces_the_one_chosen_before() {
        let mut c = empty_library();
        c.execute_batch(
            "INSERT INTO recordings VALUES ('m0','t',NULL,'mb');
             CREATE TABLE releases (mbid TEXT PRIMARY KEY, title TEXT NOT NULL, release_date TEXT, source TEXT NOT NULL);
             CREATE TABLE release_recordings (release_mbid TEXT NOT NULL, mbid TEXT NOT NULL, position INTEGER,
                 source TEXT NOT NULL, track_length_ms INTEGER, chosen INTEGER DEFAULT 0, disc INTEGER,
                 PRIMARY KEY (release_mbid, mbid)) WITHOUT ROWID;
             INSERT INTO releases VALUES ('hits','Greatest Hits','2010','mb');
             INSERT INTO release_recordings VALUES ('hits','m0',7,'mb',NULL,1,1);",
        )
        .unwrap();
        let d = doc(r#"{"releases":[{"mbid":"disc","title":"The Album","source":"mb",
                        "tracks":[{"recording":"m0","position":2,"disc":1,"chosen":1,"source":"cd:import"}]}]}"#);
        import_releases(&mut c, &d, std::path::Path::new("/nowhere")).unwrap();
        let chosen: Vec<(String, i64)> = c
            .prepare("SELECT release_mbid, chosen FROM release_recordings ORDER BY 1")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        assert_eq!(chosen, vec![("disc".to_string(), 1), ("hits".to_string(), 0)]);
    }

    /// A found file changed since its scan is checked again, and a found
    /// file that no longer holds the bytes the payload names is not made
    /// whole with them.
    #[test]
    fn a_found_file_changed_since_its_scan_is_checked_again() {
        let claimed: &[u8] = b"the bytes the scan saw";
        let s = stage("changed", &[("realmd5", "song.wav", None, Some(sha_of(claimed)))]);
        let found = s.root.join("Found").join("song.wav");
        std::fs::create_dir_all(found.parent().unwrap()).unwrap();
        std::fs::write(&found, b"edited since, and a different length").unwrap();
        let mut c = empty_library();
        crate::db::ensure_sha256_column(&c);
        c.execute(
            "INSERT INTO files (audio_md5,path,size_bytes,mtime,format,duration_ms,first_seen,last_seen,sha256) \
             VALUES (?1,?2,?3,1.0,'wav',1000,'t','t',?4)",
            params![format!("sha256:{}", sha_of(claimed)), found.to_string_lossy(), claimed.len() as i64, sha_of(claimed)],
        )
        .unwrap();
        // As the scan makes it: tags-only is marked by this passage.
        c.execute("INSERT INTO passages (file_id,kind,start_ms,end_ms,boundary_src) VALUES (1,'radio',0,1000,'found:tags')", [])
            .unwrap();
        let r = import_staged(&mut c, &s.staging, &s.music, None).unwrap();
        assert_eq!(r.upgraded, 0, "{r:?}");
        let real: i64 = c.query_row("SELECT count(*) FROM files WHERE audio_md5='realmd5'", [], |r| r.get(0)).unwrap();
        assert_eq!(real, 0, "a file whose bytes changed is not given Vipunen's identity");
        assert_eq!(r.changed_since_scan.len(), 1, "{r:?}");
        let kept: i64 = c
            .query_row("SELECT count(*) FROM files WHERE audio_md5 LIKE 'sha256:%'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, 1, "and its tags-only entry is left as it was");
        std::fs::remove_dir_all(&s.root).ok();
    }
}
