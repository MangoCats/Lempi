//! The phone's way into the player `[REQ-AND-410]`: a generated interface for
//! everything the app asks of it, and one hand-written JNI entry.
//!
//! * `init` -- JNI, from `io.github.mangocats.lempi.Lempi`, once per process
//!   and before anything else. Hands the Android context to `ndk_context`,
//!   where cpal's AAudio backend reads it back `[GDE-HST-330]`: the phone plays
//!   through the player's own engine, not a platform one `[REQ-AND-110]`. It sends the
//!   player's log lines to a file, since Android discards a native library's
//!   stderr. It is the one entry UniFFI cannot make: it takes the context.
//! * `start`, `command`, `set_volume`, `state`, `stop` -- UniFFI exports,
//!   generated for Kotlin by the workspace's `uniffi-bindgen`. A player with
//!   its web server on loopback behind the launch key `[REQ-AND-160]`,
//!   writing nothing beside the audio `[REQ-AND-200]`.
//!
//! **Refused, not crashed.** `start` before `init` is refused with a named
//! error rather than failing inside the audio stack `[REQ-AND-410]`, and a
//! panic is caught at the boundary and returned as an error: unwinding into
//! the JVM is undefined behaviour, not an error the app could show.
#![cfg(target_os = "android")]
#![deny(clippy::print_stdout, clippy::print_stderr)]

use std::ffi::{c_void, CStr, CString};
use std::os::fd::AsRawFd;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use jni_sys::{jclass, jobject, jstring, JNIEnv, JavaVM};
use lempi_player::engine::Command;
use lempi_player::host::{Config, Player};

/// Set once `init` has handed over the context. `ndk_context` asserts on a
/// second initialisation, so this is also what makes `init` safe to repeat.
static CONTEXT: OnceLock<()> = OnceLock::new();
static PLAYER: Mutex<Option<Player>> = Mutex::new(None);

/// A Java string as Rust's, or `None` for a null.
unsafe fn text(env: *mut JNIEnv, s: jstring) -> Option<String> {
    if s.is_null() {
        return None;
    }
    let chars = ((**env).v1_2.GetStringUTFChars)(env, s, std::ptr::null_mut());
    if chars.is_null() {
        return None;
    }
    let out = CStr::from_ptr(chars).to_string_lossy().into_owned();
    ((**env).v1_2.ReleaseStringUTFChars)(env, s, chars);
    Some(out)
}

/// `None` as Java's `null` -- success -- and an error as its message.
unsafe fn outcome(env: *mut JNIEnv, r: Result<(), String>) -> jstring {
    match r {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => {
            let c = CString::new(e.replace('\0', " ")).unwrap_or_default();
            ((**env).v1_2.NewStringUTF)(env, c.as_ptr())
        }
    }
}

/// Run `f`, turning a panic into an error message.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|p| {
        let why = p
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no message".into());
        Err(format!("panicked: {why}"))
    })
}

/// `static native String init(Context context, String logPath)`
#[no_mangle]
pub unsafe extern "system" fn Java_io_github_mangocats_lempi_Lempi_init(
    env: *mut JNIEnv,
    _class: jclass,
    context: jobject,
    log_path: jstring,
) -> jstring {
    let log = text(env, log_path);
    let r = guarded(|| {
        if let Some(path) = log {
            let f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(|e| format!("cannot open the log at {path}: {e}"))?;
            // The file is kept open by fd 2 after `f` drops.
            if libc::dup2(f.as_raw_fd(), 2) < 0 {
                return Err(format!("cannot send stderr to {path}"));
            }
        }
        lempi_player::logging::install("lempi-android");
        if CONTEXT.get().is_none() {
            let mut vm: *mut JavaVM = std::ptr::null_mut();
            if ((**env).v1_2.GetJavaVM)(env, &mut vm) != 0 || vm.is_null() {
                return Err("GetJavaVM failed".into());
            }
            // Global, so it outlives this call: cpal reads it on its own
            // threads, whenever it enumerates or opens a device.
            let global = ((**env).v1_2.NewGlobalRef)(env, context);
            if global.is_null() {
                return Err("NewGlobalRef on the context failed".into());
            }
            ndk_context::initialize_android_context(vm as *mut c_void, global as *mut c_void);
            let _ = CONTEXT.set(());
        }
        tracing::info!("lempi-android: context handed over; logging to this file");
        Ok(())
    });
    outcome(env, r)
}

uniffi::setup_scaffolding!();

/// Why a call was refused. Flat: Kotlin sees the variant and its message.
#[derive(Debug, uniffi::Error)]
#[uniffi(flat_error)]
pub enum LempiError {
    /// `init` has not handed over the Android context yet.
    NotInitialised,
    /// The player said no, or is not in the state the call needs.
    Refused(String),
}

impl std::fmt::Display for LempiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LempiError::NotInitialised => {
                f.write_str("init was not called: the player needs the Android context before start")
            }
            LempiError::Refused(why) => f.write_str(why),
        }
    }
}

impl From<String> for LempiError {
    fn from(why: String) -> Self {
        LempiError::Refused(why)
    }
}

/// What is playing, for the notification and anything native the app shows.
/// A fixed record rather than the engine's own state: the interface should
/// not change each time the engine learns something new.
#[derive(uniffi::Record)]
pub struct NowPlaying {
    pub playing: bool,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub position_ms: u64,
    /// 0.0 to 1.0.
    pub volume: f32,
    pub queue_len: u32,
    /// Whether Rew can be pressed now; the media session offers Previous
    /// only while it can `[SPEC-REW-080]`.
    pub rewind_available: bool,
}

/// The transport, as the notification and a headset ask for it.
#[derive(uniffi::Enum)]
pub enum Transport {
    Play,
    Pause,
    Skip,
    /// The media session's Previous `[SPEC-REW-080]`.
    Rewind,
}

fn with_player<T>(f: impl FnOnce(&Player) -> T) -> Result<T, LempiError> {
    let slot = PLAYER.lock().map_err(|_| LempiError::Refused("the player lock is poisoned".into()))?;
    match slot.as_ref() {
        Some(p) => Ok(f(p)),
        None => Err(LempiError::Refused("not started".into())),
    }
}

/// The port the app serves its skin on: the player's own default, asked for
/// rather than written out again in Kotlin `[GDE-CLI-100]`.
#[uniffi::export]
pub fn default_port() -> u16 {
    lempi_player::cli::DEFAULT_PORT.parse().expect("the default port is a number")
}

/// Start the player, its web server on loopback `port` behind `key`.
#[uniffi::export]
pub fn start(listener: String, library: String, port: u16, key: String) -> Result<(), LempiError> {
    if CONTEXT.get().is_none() {
        tracing::error!("start refused: init was not called");
        return Err(LempiError::NotInitialised);
    }
    let r = guarded(|| {
        let mut slot = PLAYER.lock().map_err(|_| "the player lock is poisoned".to_string())?;
        if slot.is_some() {
            return Err("already started".into());
        }
        let (listener, library) = (PathBuf::from(listener), PathBuf::from(library));
        // A fresh install has neither file [REQ-AND-201]; said in the log, so
        // a phone that started empty is told from one that lost its files.
        if lempi_player::db::create_pair_if_absent(&listener, &library).map_err(|e| e.to_string())?
            == lempi_player::db::Pair::Created
        {
            tracing::info!("first start: made an empty catalogue and listener from the schema");
        }
        let cfg = Config {
            listener,
            library,
            depth: lempi_player::QUEUE_DEPTH,
            device: None,
            echo_offset_frames: 0,
            echo_fleet_min_frames: 0,
            echo_rate: 44_100,
            follow: None,
            mpd_addr: None,
            mpd_root: None,
            web_port: Some(port),
            also_port_80: false,
            web_loopback_only: true,
            web_secret: Some(key),
            writes_beside_audio: false,
            // A phone shows lyrics and never edits them [REQ-AND-203].
            edits_lyrics: false,
            backup: true,
            tag_scan: false,
            // The phone's scrub is later, and only while charging [GDE-INT-155].
            integrity_check: false,
            paused: false,
        };
        let player = Player::start(cfg).map_err(|e| e.to_string())?;
        *slot = Some(player);
        Ok(())
    });
    if let Err(e) = &r {
        tracing::error!("start refused: {e}");
    }
    r.map_err(LempiError::from)
}

/// Play, pause, skip or rewind.
#[uniffi::export]
pub fn command(what: Transport) -> Result<(), LempiError> {
    with_player(|p| match what {
        Transport::Play => p.command(Command::Play),
        Transport::Pause => p.command(Command::Pause),
        Transport::Skip => p.command(Command::Skip),
        // Not an engine command: the playback thread resolves the history
        // row first, and refuses it there when Rew is disabled.
        Transport::Rewind => p.rewind(),
    })
}

/// Master volume, 0.0 to 1.0; the engine clamps it.
#[uniffi::export]
pub fn set_volume(volume: f32) -> Result<(), LempiError> {
    with_player(|p| p.command(Command::SetVolume(volume)))
}

/// What the engine last published; `None` when the player is not running.
#[uniffi::export]
pub fn state() -> Option<NowPlaying> {
    with_player(|p| {
        let s = p.state();
        NowPlaying {
            playing: s.playing,
            // The queue entry's own precedence -- MusicBrainz, then the file's
            // tags, then the filename -- so the notification names a passage
            // as the skin does `[REQ-VIS-170]`. Found 2026-09-26: reading
            // `mb_title` alone showed a raw filename where the skin said
            // "Dear Mr. President".
            title: s.current.as_ref().map(|c| c.title()),
            artist: s.current.as_ref().and_then(|c| c.artist()),
            position_ms: s.position_ms,
            volume: s.volume,
            queue_len: u32::try_from(s.queue_len).unwrap_or(u32::MAX),
            rewind_available: p.rewind_view().available,
        }
    })
    .ok()
}

/// Persist and stop. Stopping a player that is not running is not an error.
#[uniffi::export]
pub fn stop() -> Result<(), LempiError> {
    guarded(|| {
        let taken = PLAYER.lock().map_err(|_| "the player lock is poisoned".to_string())?.take();
        match taken {
            None => Ok(()),
            Some(p) => {
                p.persist();
                if p.shutdown() {
                    Ok(())
                } else {
                    Err("the engine did not stop within five seconds".into())
                }
            }
        }
    })
    .map_err(LempiError::from)
}

/// A replacement Android refused -- a file the app did not create -- as the
/// app needs it to ask the user's leave and write it `[SPEC-PL-098]`.
#[derive(uniffi::Record)]
pub struct RefusedReplacement {
    /// The phone's copy, where it lies.
    pub held: String,
    /// The staged file, verified, that should replace it.
    pub staged: String,
    /// Its byte hash.
    pub sha256: String,
}

/// What became of a bundle, for the import screen `[REQ-AND-230]`.
#[derive(uniffi::Record)]
pub struct ImportSummary {
    /// Non-empty: the payload was refused whole, and nothing changed.
    pub refused: Vec<String>,
    pub imported: u32,
    pub already: u32,
    /// Held, and rewritten by Vipunen since: replaced in place `[REQ-AND-250]`.
    pub replaced: u32,
    pub not_replaced: Vec<String>,
    /// Files the phone had found for itself, made whole where they lie.
    pub upgraded: u32,
    /// Files held under a retired key, re-keyed to its successor
    /// `[SPEC-PL-097]`.
    pub rekeyed: u32,
    /// Found files named by bytes they no longer hold, left as they are.
    pub changed_since_scan: Vec<String>,
    /// Byte-identical files already on the phone, bound rather than copied.
    pub reused: u32,
    pub corrupt: Vec<String>,
    pub missing: Vec<String>,
    pub unverifiable: Vec<String>,
    pub conflicts: Vec<String>,
    pub unsafe_paths: Vec<String>,
    pub rows_written: u32,
    /// Replacements the system refused, for the app to ask leave for and
    /// write itself `[SPEC-PL-098]`.
    pub refused_replacements: Vec<RefusedReplacement>,
    /// Releases stored, and their cover images `[SPEC-PL-105]`.
    pub releases: u32,
    pub covers: u32,
    /// Cover files absent or not matching their byte hash: not stored.
    pub bad_covers: Vec<String>,
    /// Passages already here given the recordings Vipunen now credits
    /// `[SPEC-PL-108]`.
    pub passage_credits_set: u32,
    /// Files, by `audio_md5`, whose credits could not be corrected -- a credited
    /// passage of no span here. The app names them back to the hub, which then
    /// does not take them as delivered `[SPEC-PL-109]`.
    pub passage_credits_unmatched: Vec<String>,
}

/// Import a bundle the app has unpacked into `staging` -- `payload.json` and
/// `audio/` -- into the library at `library`, placing its audio under
/// `music_root` `[REQ-AND-210]`. Every file is verified against Vipunen's
/// byte hash while still in private staging, before it is placed
/// `[REQ-AND-230]`; nothing is copied twice or over a file the app did not
/// write `[REQ-AND-240]`. The caller removes `staging`, and asks the player to
/// reload.
#[uniffi::export]
pub fn import_bundle(library: String, staging: String, music_root: String) -> Result<ImportSummary, LempiError> {
    let n = |x: usize| u32::try_from(x).unwrap_or(u32::MAX);
    let r = guarded(|| {
        let mut db = rusqlite::Connection::open(&library).map_err(|e| format!("cannot open {library}: {e}"))?;
        // The player holds the same file open; wait for it rather than fail.
        db.busy_timeout(std::time::Duration::from_secs(15)).map_err(|e| e.to_string())?;
        // The phone computes signatures as every host does `[REQ-AND-270]`: a
        // file placed from the bundle is checked by its audio as well as by
        // the byte hash Vipunen sent `[REQ-AND-230]`. A file the phone's own
        // scan already identified is not read again.
        let (staging, music) = (std::path::Path::new(&staging), std::path::Path::new(&music_root));
        lempi_player::bundle::import_staged(&mut db, staging, music, Some(lempi_player::identity::HASHER))
    });
    match &r {
        Ok(s) => tracing::info!(
            "import: {} imported, {} already, {} replaced, {} upgraded, {} re-keyed, {} reused, {} corrupt, \
             {} missing, {} conflicts, {} refused, {} releases, {} covers, {} bad covers, \
             {} passage recordings set, {} file(s) with a credited passage of no span here, \
             {} uid(s) filled, {} file(s) with a passage still without a uid [IMPL-UID-061], \
             {} timing(s) taken by uid, {} file(s) whose timing could not be [SPEC-PL-111]",
            s.imported, s.already, s.replaced, s.upgraded, s.rekeyed, s.reused, s.corrupt.len(), s.missing.len(),
            s.conflicts.len(), s.refused.len(), s.releases, s.covers, s.bad_covers.len(),
            s.passage_credits_set, s.passage_credits_unmatched.len(), s.uids_filled, s.passages_without_uid.len(),
            s.timings_set, s.timings_blocked.len()
        ),
        Err(e) => tracing::error!("import failed: {e}"),
    }
    let s = r.map_err(LempiError::from)?;
    Ok(ImportSummary {
        refused: s.refused,
        imported: n(s.imported),
        already: n(s.already),
        replaced: n(s.replaced),
        not_replaced: s.not_replaced,
        upgraded: n(s.upgraded),
        rekeyed: n(s.rekeyed),
        changed_since_scan: s.changed_since_scan,
        reused: n(s.reused),
        corrupt: s.corrupt,
        missing: s.missing,
        unverifiable: s.unverifiable,
        conflicts: s.conflicts,
        unsafe_paths: s.unsafe_paths,
        rows_written: n(s.rows_written),
        refused_replacements: s
            .refused_replacements
            .into_iter()
            .map(|r| RefusedReplacement { held: r.held, staged: r.staged, sha256: r.sha256 })
            .collect(),
        releases: n(s.releases),
        covers: n(s.covers),
        bad_covers: s.bad_covers,
        passage_credits_set: n(s.passage_credits_set),
        passage_credits_unmatched: s.passage_credits_unmatched,
    })
}

/// What a scan of the phone's own music found `[REQ-AND-260]`.
#[derive(uniffi::Record)]
pub struct FoundSummary {
    pub looked_at: u32,
    /// Catalogued files found moved, and bound where they are now.
    pub rebound: u32,
    /// New tags-only passages.
    pub tags_only: u32,
    /// Second copies of files the catalogue holds in place, left alone.
    pub duplicates: u32,
    pub unreadable: Vec<String>,
    /// Tags-only entries removed: outside a `Music` folder, or a second copy
    /// of a file Vipunen named.
    pub retired: u32,
    /// Catalogued files that had no byte hash, hashed now.
    pub hashed: u32,
    /// Tags-only files re-keyed by their signature `[SPEC-SC-041]`.
    pub identified: u32,
}

/// Look at the audio files at `paths` -- what MediaStore lists -- that the
/// library at `library` does not already hold at that path. See
/// `lempi_player::found`.
#[uniffi::export]
pub fn scan_found(library: String, paths: Vec<String>) -> Result<FoundSummary, LempiError> {
    let n = |x: usize| u32::try_from(x).unwrap_or(u32::MAX);
    let r = guarded(|| {
        let mut db = rusqlite::Connection::open(&library).map_err(|e| format!("cannot open {library}: {e}"))?;
        db.busy_timeout(std::time::Duration::from_secs(15)).map_err(|e| e.to_string())?;
        let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        lempi_player::found::scan(&mut db, &paths)
    });
    match &r {
        Ok(s) => tracing::info!(
            "found: {} looked at, {} rebound, {} tags-only, {} duplicates, {} unreadable, {} retired, {} identified",
            s.looked_at, s.rebound, s.tags_only, s.duplicates, s.unreadable.len(), s.retired, s.identified
        ),
        Err(e) => tracing::error!("scan failed: {e}"),
    }
    let s = r.map_err(LempiError::from)?;
    Ok(FoundSummary {
        looked_at: n(s.looked_at),
        rebound: n(s.rebound),
        tags_only: n(s.tags_only),
        duplicates: n(s.duplicates),
        unreadable: s.unreadable,
        retired: n(s.retired),
        hashed: n(s.hashed),
        identified: n(s.identified),
    })
}

/// A backup ready to leave the phone `[REQ-AND-195]`.
#[derive(uniffi::Record)]
pub struct BackupReady {
    /// The snapshot, in app-private storage, for the app to copy out.
    pub path: String,
    /// Taken just now; false when the newest earlier one that passed was used.
    pub fresh: bool,
    /// When it was taken, in seconds since the epoch.
    pub taken_at: i64,
    pub plays: i64,
    pub preferences: i64,
    pub likes: i64,
    /// Rows in `listener_programs`: programme slots. The field keeps its
    /// older name because the phone app's built native library reads it.
    pub programs: i64,
    /// Its bytes' hash, to check the copy where it lands.
    pub sha256: String,
    pub bytes: u64,
}

/// What [`mesh_snapshot`] wrote `[REQ-AND-330]`.
#[derive(uniffi::Record)]
pub struct MeshSnapshot {
    pub rows: u64,
    /// Rows about a passage, kept on the phone: a passage id is its own.
    pub held_back: u64,
}

/// The phone's shared edits -- preferences, occasion values, flags, and never
/// its plays -- written to `out` for upload to the hub. See
/// `lempi_player::mesh_sync::snapshot`.
#[uniffi::export]
pub fn mesh_snapshot(listener: String, out: String) -> Result<MeshSnapshot, LempiError> {
    let r = guarded(|| lempi_player::mesh_sync::snapshot(std::path::Path::new(&listener), std::path::Path::new(&out)));
    match &r {
        Ok(s) => tracing::info!("mesh snapshot: {} row(s), {} held back", s.rows, s.held_back),
        Err(e) => tracing::error!("mesh snapshot failed: {e}"),
    }
    let s = r.map_err(LempiError::from)?;
    Ok(MeshSnapshot { rows: s.rows as u64, held_back: s.held_back as u64 })
}

/// What [`mesh_apply`] did.
#[derive(uniffi::Record)]
pub struct MeshApplied {
    pub applied: u64,
    pub already: u64,
    /// Changed on the phone since its upload, and kept; it goes up next time.
    pub kept: u64,
}

/// The household's merged edits, from the hub, into the phone's listener.
/// See `lempi_player::mesh_sync::apply`.
#[uniffi::export]
pub fn mesh_apply(listener: String, patch: String) -> Result<MeshApplied, LempiError> {
    let r = guarded(|| lempi_player::mesh_sync::apply(std::path::Path::new(&listener), &patch));
    match &r {
        Ok(a) => tracing::info!("mesh patch: {} applied, {} already, {} kept", a.applied, a.already, a.kept),
        Err(e) => tracing::error!("mesh patch refused: {e}"),
    }
    let a = r.map_err(LempiError::from)?;
    Ok(MeshApplied { applied: a.applied as u64, already: a.already as u64, kept: a.kept as u64 })
}

/// The newest backup of the listener at `listener` that passes SQLite's
/// integrity check -- a fresh one if it can be taken -- for the app to write
/// where the user chose `[REQ-AND-195]`. See `lempi_player::backup::for_export`.
#[uniffi::export]
pub fn prepare_backup(listener: String) -> Result<BackupReady, LempiError> {
    let r = guarded(|| lempi_player::backup::for_export(std::path::Path::new(&listener)).map_err(|e| e.to_string()));
    match &r {
        Ok(e) => tracing::info!(
            "backup for export: {} ({}), {} plays, {} bytes",
            e.path.display(), if e.fresh { "fresh" } else { "earlier" }, e.summary.plays, e.bytes
        ),
        Err(e) => tracing::error!("backup for export failed: {e}"),
    }
    let e = r.map_err(LempiError::from)?;
    Ok(BackupReady {
        path: e.path.to_string_lossy().into_owned(),
        fresh: e.fresh,
        taken_at: e.taken_at,
        plays: e.summary.plays,
        preferences: e.summary.preferences,
        likes: e.summary.likes,
        programs: e.summary.slots,
        sha256: e.sha256,
        bytes: e.bytes,
    })
}

/// A file the phone found for itself and holds tags-only: what an offer to
/// Vipunen describes `[REQ-AND-280]`, `[REQ-AND-288]`.
#[derive(uniffi::Record)]
pub struct FoundFile {
    pub path: String,
    pub sha256: String,
    /// Its signature, where the scan computed one `[REQ-AND-270]`; absent for
    /// a file still keyed by its bytes.
    pub audio_md5: Option<String>,
    pub size: u64,
    pub duration_ms: u64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track_no: Option<i64>,
}

/// The found files the catalogue does not hold -- every tags-only file -- for
/// the app to offer to Vipunen `[REQ-AND-280]`.
#[uniffi::export]
pub fn found_to_send(library: String) -> Result<Vec<FoundFile>, LempiError> {
    let r = guarded(|| {
        let db = rusqlite::Connection::open_with_flags(&library, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| format!("cannot open {library}: {e}"))?;
        let q = format!(
            "SELECT f.path, f.sha256, f.audio_md5, f.size_bytes, f.duration_ms, t.title, t.artist, t.album, t.track_no \
             FROM files f LEFT JOIN file_tags t ON t.file_id = f.file_id \
             WHERE {} AND f.sha256 IS NOT NULL ORDER BY t.artist, t.album, t.track_no, f.path",
            lempi_player::bundle::TAGS_ONLY_SQL
        );
        let mut stmt = db.prepare(&q).map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                let key: String = r.get(2)?;
                Ok(FoundFile {
                    path: r.get(0)?,
                    sha256: r.get(1)?,
                    audio_md5: (!key.starts_with("sha256:")).then_some(key),
                    size: r.get::<_, i64>(3)?.max(0) as u64,
                    duration_ms: r.get::<_, i64>(4)?.max(0) as u64,
                    title: r.get(5)?,
                    artist: r.get(6)?,
                    album: r.get(7)?,
                    track_no: r.get(8)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    });
    r.map_err(LempiError::from)
}

/// A file the hub no longer sends to phones, held here `[SPEC-PHF-060]`.
#[derive(uniffi::Record)]
pub struct WithheldFile {
    pub audio_md5: String,
    pub path: String,
    pub size: u64,
    pub title: Option<String>,
    pub artist: Option<String>,
}

/// Which of `md5s` -- the hub's list of files it no longer sends -- the
/// library at `library` holds, for the Mesh screen to count before a person
/// says yes. Read-only.
#[uniffi::export]
pub fn withheld_files(library: String, md5s: Vec<String>) -> Result<Vec<WithheldFile>, LempiError> {
    let r = guarded(|| {
        let db = rusqlite::Connection::open_with_flags(&library, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| format!("cannot open {library}: {e}"))?;
        lempi_player::phone_files::held(&db, &md5s)
    });
    let held = r.map_err(LempiError::from)?;
    Ok(held
        .into_iter()
        .map(|h| WithheldFile { audio_md5: h.audio_md5, path: h.path, size: h.size_bytes, title: h.title, artist: h.artist })
        .collect())
}

/// What [`forget_removed`] did.
#[derive(uniffi::Record)]
pub struct Forgotten {
    /// Gone from storage and now from the catalogue: what the hub is told.
    pub forgotten: Vec<String>,
    /// Still on the phone, so still catalogued.
    pub still_there: Vec<String>,
    /// Gone with their folder: kept, as a card taken out would be.
    pub folder_gone: Vec<String>,
}

/// After the app has deleted them: the rows of each file in `md5s` that is
/// gone from its folder. The caller asks the player to reload.
#[uniffi::export]
pub fn forget_removed(library: String, md5s: Vec<String>) -> Result<Forgotten, LempiError> {
    let r = guarded(|| {
        let mut db = rusqlite::Connection::open(&library).map_err(|e| format!("cannot open {library}: {e}"))?;
        db.busy_timeout(std::time::Duration::from_secs(15)).map_err(|e| e.to_string())?;
        lempi_player::phone_files::forget_gone(&mut db, &md5s)
    });
    match &r {
        Ok(f) => tracing::info!(
            "phone files: {} forgotten, {} still on the phone, {} with their folder gone",
            f.forgotten.len(), f.still_there.len(), f.folder_gone.len()
        ),
        Err(e) => tracing::error!("phone files: forgetting failed: {e}"),
    }
    let f = r.map_err(LempiError::from)?;
    Ok(Forgotten { forgotten: f.forgotten, still_there: f.still_there, folder_gone: f.folder_gone })
}
